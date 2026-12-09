//! The coordinator: what a task does next, decided from its state alone.
//!
//! [`next_step`] is a pure function of the task and settings: no I/O, no clock, no memory of what
//! ran before. Restarting the app, resuming, or running the same task twice therefore always
//! arrives at the same next step. The driver executes the step, writes its result, and asks again.
//!
//! The pure helpers at the bottom ([`apply_rework`], [`apply_finish_review`]) are the task edits a
//! step makes, kept here so the rules are tested in one place.

use crate::error::Result;
use crate::task::{
    Decision, DecisionNode, DecisionReason, DiscussionSession, ENGINE_REVIEW_ID, Finding,
    FindingKind, FindingNote, FindingStatus, NodeStatus, Phase, PlanningStage, QaVerdict, Said,
    Subtask, SubtaskKind, SubtaskStatus, Task, TurnQuestion, USER,
};
use crate::transitions::{Mover, apply_move};

use super::discussion::TurnKind;
use super::output::{DevAnswerOut, DevSaid, MissedOut, QaOut, RulingStatus, TurnOut};
use super::settings::Settings;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do until the user acts.
    Wait(Waiting),
    /// The run is paused, interrupted or failed; only `resume` continues it.
    Halted,
    /// Create the task's worktree and record its base commit.
    CreateWorktree,
    /// Run an agent.
    Agent(AgentStep),
    /// Approve the plan without asking (plan approval is off).
    AutoApprove,
    /// Move to the next column (the engine's own move).
    Move(Phase),
    RunChecks,
    /// Add a rework subtask from the failures and go back to in_progress.
    Rework(ReworkCause),
    /// No automatic round is left (or the last one closed nothing): wait for the user to decide.
    Decide(DecisionReason),
    /// Move to human review; open findings stay in the ledger.
    FinishReview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentStep {
    /// A turn of the planning discussion.
    Turn,
    /// Fix the plan's Mermaid diagrams the page could not draw.
    FixDiagrams,
    Plan,
    Subtasks,
    Dev(String),
    Qa(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// The planning discussion waits for the user's reply.
    Reply,
    Approval,
    /// Open findings wait for the user's decision in AI review.
    Decision,
    HumanReview,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReworkCause {
    Checks,
    Qa,
}

pub fn next_step(task: &Task, settings: &Settings) -> Step {
    if task.run.as_ref().is_some_and(|r| r.state.is_resumable()) {
        return Step::Halted;
    }
    match task.phase {
        Phase::Planning => {
            if !task.has_worktrees() {
                return Step::CreateWorktree;
            }
            match task.planning.stage {
                // With plan approval, planning starts with the discussion; its first turn needs no
                // reply.
                PlanningStage::NotStarted if task.require_plan_approval => {
                    Step::Agent(AgentStep::Turn)
                }
                PlanningStage::NotStarted | PlanningStage::Decided => Step::Agent(AgentStep::Plan),
                // Plan approval switched off mid-discussion: the plan is written from the
                // decisions so far.
                PlanningStage::Discussing if !task.require_plan_approval => {
                    Step::Agent(AgentStep::Plan)
                }
                PlanningStage::Discussing if task.planning.discussion.pending.is_some() => {
                    Step::Agent(AgentStep::Turn)
                }
                PlanningStage::Discussing => Step::Wait(Waiting::Reply),
                PlanningStage::PlanReady if task.planning.revision.is_some() => {
                    Step::Agent(AgentStep::Plan)
                }
                PlanningStage::PlanReady if !task.planning.diagram_fix.is_empty() => {
                    Step::Agent(AgentStep::FixDiagrams)
                }
                PlanningStage::PlanReady if task.require_plan_approval || task.planning.hold => {
                    Step::Wait(Waiting::Approval)
                }
                PlanningStage::PlanReady => Step::AutoApprove,
                PlanningStage::Approved if task.subtasks.is_empty() => {
                    Step::Agent(AgentStep::Subtasks)
                }
                PlanningStage::Approved => Step::Move(Phase::InProgress),
            }
        }
        Phase::InProgress => match first_pending(task, SubtaskKind::Dev) {
            Some(id) => Step::Agent(AgentStep::Dev(id)),
            None => Step::Move(Phase::AiReview),
        },
        Phase::AiReview => {
            if task.review.decision.is_some() {
                return Step::Wait(Waiting::Decision);
            }
            if !checks_are_current(task) {
                return Step::RunChecks;
            }
            let stop = stop_reason(task, settings);
            // A check that ran out of time is not a failure dev can fix: the user decides (more
            // time in the settings, then try again; or accept).
            if task.checks_timed_out() {
                return Step::Decide(DecisionReason::ChecksTimedOut);
            }
            // Nor is a check that could not run (its program not found or not started), nor one
            // failing exactly as it did before the last rework for it: the environment, most
            // likely, which another round cannot change.
            if task.checks_cannot_run() && !task.review.checks_rerun {
                return Step::Decide(DecisionReason::ChecksCannotRun);
            }
            if task.checks_failed() {
                if task.review.checks_failure.is_some()
                    && task.review.checks_failure == task.checks_fingerprint()
                {
                    return Step::Decide(DecisionReason::ChecksStuck);
                }
                return match stop {
                    None => Step::Rework(ReworkCause::Checks),
                    Some(reason) => Step::Decide(reason),
                };
            }
            if let Some(id) = first_pending(task, SubtaskKind::Qa) {
                return Step::Agent(AgentStep::Qa(id));
            }
            if task.open_fixes().next().is_some() {
                if stuck(task) {
                    return Step::Decide(DecisionReason::Stuck);
                }
                return match stop {
                    None => Step::Rework(ReworkCause::Qa),
                    Some(reason) => Step::Decide(reason),
                };
            }
            Step::FinishReview
        }
        Phase::HumanReview => Step::Wait(Waiting::HumanReview),
        Phase::Done => Step::Wait(Waiting::Done),
    }
}

fn first_pending(task: &Task, kind: SubtaskKind) -> Option<String> {
    task.subtasks_of(kind)
        .find(|s| s.status == SubtaskStatus::Pending)
        .map(|s| s.id.clone())
}

/// Checks are current when every repository that counts has checks run against its last dev
/// checkpoint. Commits, not clock times: a clock that steps back cannot make them look stale
/// forever. A workspace task that changed nothing has nothing to check.
fn checks_are_current(task: &Task) -> bool {
    task.repos_to_check().iter().all(|repo| {
        match (
            task.review.checks.get(*repo),
            task.last_dev_checkpoint(repo),
        ) {
            (Some(checks), Some(commit)) => checks.commit == commit,
            _ => false,
        }
    })
}

/// Why no automatic round is left, if none is: the user granted only this one, or the limit is
/// reached.
fn stop_reason(task: &Task, settings: &Settings) -> Option<DecisionReason> {
    if task.review.granted {
        Some(DecisionReason::Granted)
    } else if task.review.rework_count >= settings.rework_limit() {
        Some(DecisionReason::Limit)
    } else {
        None
    }
}

/// The last rework round closed none of the findings it was sent back with.
/// Only a finding a reviewer explicitly ruled still open this round counts as not fixed: one no
/// reviewer ruled on is no evidence either way.
fn stuck(task: &Task) -> bool {
    let Some(last) = task
        .subtasks_of(SubtaskKind::Dev)
        .filter(|s| s.rework_round.is_some())
        .last()
    else {
        return false;
    };
    let round = task.review_round();
    !last.fixes.is_empty()
        && last.fixes.iter().all(|id| {
            task.finding(id).is_some_and(|f| {
                f.status == FindingStatus::Open
                    && f.history
                        .iter()
                        .any(|n| n.round == round && n.by != USER && n.said == Said::Open)
            })
        })
}

/// The QA subtask that rules on every open finding this round: the engine's review, else (a task
/// from 3.2 has none, and the user may skip it) the last QA subtask that is not skipped. The
/// others rule on what they raised.
pub fn judge(task: &Task) -> Option<&str> {
    let live = |s: &&Subtask| s.status != SubtaskStatus::Skipped;
    task.subtask(ENGINE_REVIEW_ID)
        .filter(live)
        .or_else(|| task.subtasks_of(SubtaskKind::Qa).filter(live).last())
        .map(|s| s.id.as_str())
}

/// The earlier rounds' open findings to fix that QA subtask `sub_id` must rule on: all of them for
/// the [`judge`], else the ones it raised. Notes and findings for the person need no ruling.
pub fn to_rule_on<'a>(task: &'a Task, sub_id: &str) -> Vec<&'a Finding> {
    let round = task.review_round();
    let all = judge(task) == Some(sub_id);
    task.review
        .findings
        .iter()
        .filter(|f| f.status == FindingStatus::Open && f.kind == FindingKind::Fix)
        .filter(|f| f.round < round && (all || f.raised_by == sub_id))
        .collect()
}

/// The findings `out` leaves without a ruling that `sub_id` must give, as an error for a repair
/// turn.
pub fn check_rulings(task: &Task, sub_id: &str, out: &QaOut) -> std::result::Result<(), String> {
    let missing: Vec<&str> = to_rule_on(task, sub_id)
        .into_iter()
        .map(|f| f.id.as_str())
        .filter(|id| !out.rulings.iter().any(|r| r.id == *id))
        .collect();
    // A duplicate the engine could not record would leave its finding unruled. Judged on the
    // ledger as the answer's other rulings leave it, as apply_qa_answer records them.
    let mut after = task.clone();
    let others = QaOut {
        summary: out.summary.clone(),
        findings: Vec::new(),
        rulings: out
            .rulings
            .iter()
            .filter(|r| r.status != RulingStatus::Duplicate)
            .cloned()
            .collect(),
        recommendation: None,
        learnings: Vec::new(),
    };
    let _ = apply_qa_answer(&mut after, sub_id, others);
    let task = &after;
    let round = task.review_round();
    let is_judge = judge(task) == Some(sub_id);
    let unusable: Vec<String> = out
        .rulings
        .iter()
        .filter(|r| r.status == RulingStatus::Duplicate)
        .filter(|r| {
            task.finding(&r.id).is_some_and(|f| {
                f.status != FindingStatus::Accepted
                    && (f.round < round || is_repeat(task, sub_id, is_judge, round, &r.id))
            })
        })
        .filter(|r| {
            let repeat = is_repeat(task, sub_id, is_judge, round, &r.id);
            duplicate_target(task, &r.id, repeat, r.of.as_deref()).is_none()
        })
        .map(|r| format!("{} (of {})", r.id, r.of.as_deref().unwrap_or("nothing")))
        .collect();
    let mut problems = Vec::new();
    if !missing.is_empty() {
        problems.push(format!(
            "rule on {} too, in `rulings` (closed, open, dispute_accepted, or duplicate with `of`)",
            missing.join(", ")
        ));
    }
    if !unusable.is_empty() {
        problems.push(format!(
            "these duplicates cannot be recorded: {}. An earlier finding is a duplicate only of \
             another open finding of the same kind or to fix; when it repeats a settled one, rule it \
             `closed` (or `open` if the problem is still there)",
            unusable.join(", ")
        ));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// A finding as a rework subtask and the QA prompts show it.
pub fn finding_text(f: &Finding) -> String {
    let at = match (&f.file, f.line) {
        (Some(file), Some(line)) => format!(" ({file}:{line})"),
        (Some(file), None) => format!(" ({file})"),
        _ => String::new(),
    };
    format!(
        "### {}: {}{at}\n\n{}\n",
        f.id,
        f.title.trim(),
        f.scenario.trim()
    )
}

/// How the engine runs the checks, so development reproduces them the same way.
const CHECKS_ENVIRONMENT: &str = "The system ran each command above with `sh -c` (`cmd /C` on \
Windows) in the repository's worktree, with `CI=1` and the PATH of the user's login shell; the \
first line of the output says which Node ran when the project pins one. Run the failing command \
the same way. If it passes for you, the difference is the environment, not the code: say so in \
`unverified` instead of changing code that is not at fault.";

/// What a rework round has to fix: the failing checks, or the open findings to fix.
pub fn rework_feedback(task: &Task, cause: ReworkCause) -> String {
    match cause {
        ReworkCause::Checks => {
            let failed: Vec<_> = task
                .repos_to_check()
                .into_iter()
                .filter_map(|r| task.review.checks.get(r).map(|c| (r, c)))
                .filter(|(_, c)| !c.passed)
                .collect();
            match failed.as_slice() {
                [(crate::util::ROOT_REPO, c)] => format!(
                    "The automated checks failed ({}). Fix the cause of each failure:\n\n{}\n\n\
                     {CHECKS_ENVIRONMENT}",
                    c.summary,
                    c.details.as_deref().unwrap_or("")
                ),
                _ => {
                    let mut s = String::from(
                        "The automated checks failed. Fix the cause of each failure:\n",
                    );
                    for (repo, c) in failed {
                        s.push_str(&format!(
                            "\n## In {repo}/ ({})\n\n{}\n",
                            c.summary,
                            c.details.as_deref().unwrap_or("")
                        ));
                    }
                    s.push('\n');
                    s.push_str(CHECKS_ENVIRONMENT);
                    s
                }
            }
        }
        ReworkCause::Qa => {
            let mut s = String::from(
                "Review found these problems. Fix each one, then answer each by its id in \
                 `answers`: `fixed`, or `disputed` with the reason when it is not a problem.\n\n",
            );
            for f in task.open_fixes() {
                s.push_str(&finding_text(f));
                // What reviewers saw of it later, merged into it as repeats: often what the last
                // fix missed.
                for d in task.review.findings.iter().filter(|d| {
                    d.status == FindingStatus::Duplicate
                        && d.duplicate_of.as_deref() == Some(f.id.as_str())
                }) {
                    let place = d
                        .file
                        .as_deref()
                        .map(|file| match d.line {
                            Some(line) => format!(" ({file}:{line})"),
                            None => format!(" ({file})"),
                        })
                        .unwrap_or_default();
                    let scenario = d.scenario.trim();
                    s.push_str(&format!(
                        "\nSeen again in round {} ({}, {}): {}{place}{}\n",
                        d.round,
                        d.raised_by,
                        d.id,
                        d.title.trim(),
                        if scenario.is_empty() {
                            String::new()
                        } else {
                            format!(". {scenario}")
                        }
                    ));
                }
                s.push('\n');
            }
            s.push_str(
                "Fix the cause, not only the case shown, and look for the same mistake elsewhere \
                 in the task's changes.",
            );
            s
        }
    }
}

/// Start an automatic rework round from failing checks or QA. See [`add_rework`].
pub fn apply_rework(task: &mut Task, cause: ReworkCause, settings: &Settings) -> Result<String> {
    let feedback = rework_feedback(task, cause);
    let fixes = match cause {
        ReworkCause::Checks => Vec::new(),
        ReworkCause::Qa => task.open_fixes().map(|f| f.id.clone()).collect(),
    };
    // Remembered, so the same failure after this round stops for the user.
    task.review.checks_failure = match cause {
        ReworkCause::Checks => task.checks_fingerprint(),
        ReworkCause::Qa => None,
    };
    add_rework(task, feedback, fixes, settings)
}

/// A rework the user asked for from review, with what to fix. The request becomes a finding of
/// its own (so review checks it was done), and it starts a fresh budget of automatic rounds.
pub fn apply_user_rework(task: &mut Task, feedback: &str, settings: &Settings) -> Result<String> {
    if !matches!(task.phase, Phase::AiReview | Phase::HumanReview) {
        return Err(crate::error::CoreError::Invalid(
            "rework can be requested from AI review or human review".into(),
        ));
    }
    if task.has_active_run() {
        return Err(crate::error::CoreError::Invalid(
            "pause the task before requesting rework".into(),
        ));
    }
    let feedback = feedback.trim();
    if feedback.is_empty() {
        return Err(crate::error::CoreError::Invalid(
            "say what should be fixed".into(),
        ));
    }
    let id = task.next_finding_id();
    let round = task.review_round();
    task.review.findings.push(Finding {
        id: id.clone(),
        kind: FindingKind::Fix,
        title: feedback
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect(),
        file: None,
        line: None,
        scenario: feedback.to_string(),
        raised_by: USER.into(),
        round,
        status: FindingStatus::Open,
        duplicate_of: None,
        history: Vec::new(),
    });
    task.review.rework_count = 0;
    task.review.granted = false;
    task.review.checks_failure = None;
    task.review.checks_rerun = false;
    task.review.decision = None;
    add_rework(
        task,
        format!(
            "The reviewer asked for these changes ({id}). Make them, then answer {id} in \
             `answers`:\n\n{feedback}"
        ),
        vec![id],
        settings,
    )
}

/// Add a rework dev subtask carrying `feedback` (and the ids of the findings it fixes), reset the
/// QA that ran (or that the engine skipped) so it runs again on the fixed code, and move back to
/// in_progress. QA the user skipped stays skipped. The caller sets the next run in the same update.
fn add_rework(
    task: &mut Task,
    feedback: String,
    fixes: Vec<String>,
    _settings: &Settings,
) -> Result<String> {
    let round = task.review.rework_count + 1;
    let review_round = task.review_round();
    let mut id = format!("rework-{review_round}");
    let mut n = 1;
    while task.subtask(&id).is_some() {
        n += 1;
        id = format!("rework-{review_round}-{n}");
    }
    let mut sub = Subtask::new(
        &id,
        SubtaskKind::Dev,
        format!("Rework round {review_round}"),
        feedback,
    );
    sub.progress_label = Some("Reworking".into());
    sub.rework_round = Some(round);
    sub.fixes = fixes;
    // Rework goes after the last dev subtask, before the QA subtasks.
    let at = task
        .subtasks
        .iter()
        .rposition(|s| s.kind == SubtaskKind::Dev)
        .map_or(0, |i| i + 1);
    task.subtasks.insert(at, sub);
    // A task from before 3.3 gets the engine's review from its next round on.
    if task.subtask(ENGINE_REVIEW_ID).is_none() {
        task.subtasks.push(engine_review());
    }
    for qa in task.subtasks.iter_mut().filter(|s| {
        s.kind == SubtaskKind::Qa && (s.status == SubtaskStatus::Done || s.skipped_reason.is_some())
    }) {
        qa.status = SubtaskStatus::Pending;
        qa.verdict = None;
        qa.finished_at = None;
        qa.checkpoints.clear();
        qa.skipped_reason = None;
    }
    task.review.rework_count = round;
    // A round for development ends the one rerun of checks that could not run.
    task.review.checks_rerun = false;
    task.review.decision = None;
    task.run = None;
    apply_move(task, Phase::InProgress, Mover::Engine)?;
    Ok(id)
}

/// The previous tree's decisions that `next` dropped: a decision is pruned, with a reason, never
/// silently deleted.
pub fn dropped_nodes(previous: &[DecisionNode], next: &[DecisionNode]) -> Vec<String> {
    previous
        .iter()
        .filter(|p| !next.iter().any(|n| n.id == p.id))
        .map(|p| p.id.clone())
        .collect()
}

/// A turn's answer, as an error for a repair turn when it drops a decision the task holds.
pub fn check_turn(task: &Task, out: &TurnOut) -> std::result::Result<(), String> {
    let dropped = dropped_nodes(&task.planning.discussion.nodes, &out.tree());
    if dropped.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the tree lost {}: keep every decision, and mark one that no longer matters `pruned` \
             with `prunedWhy`",
            dropped.join(", ")
        ))
    }
}

/// Record a discussion turn: the new tree and question, the session to resume next time, and,
/// when it is done, the stage that sends planning on to the plan.
pub fn apply_turn(task: &mut Task, out: TurnOut, session: Option<DiscussionSession>) -> Result<()> {
    let tree = out.tree();
    let d = &mut task.planning.discussion;
    // A decision the agent dropped anyway (a repaired answer that still lost it) is kept.
    let mut nodes = tree;
    for old in &d.nodes {
        if !nodes.iter().any(|n| n.id == old.id) {
            nodes.push(old.clone());
        }
    }
    d.nodes = nodes;
    d.question = out.question.map(|q| TurnQuestion {
        text: q.text.trim().to_string(),
        options: q
            .options
            .into_iter()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect(),
        recommendation: q.recommendation.trim().to_string(),
        why: q.why.trim().to_string(),
        node: q
            .node
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
    });
    d.pending = None;
    d.pending_from_engine = false;
    d.turns += 1;
    if session.is_some() {
        d.session = session;
    }
    // A "done" turn is done even when a decision it dropped was kept above while still open: the
    // plan prompt lists it as not decided, and the planner chooses and says so.
    task.planning.stage = if out.kind == TurnKind::Done {
        task.planning.discussion.question = None;
        PlanningStage::Decided
    } else {
        PlanningStage::Discussing
    };
    task.run = None;
    Ok(())
}

/// The user's reply: the next turn answers it.
pub fn apply_reply(task: &mut Task, text: &str) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err(crate::error::CoreError::Invalid(
            "the reply is empty".into(),
        ));
    }
    if task.phase != Phase::Planning || task.planning.stage != PlanningStage::Discussing {
        return Err(crate::error::CoreError::Invalid(
            "the planning discussion is not waiting for a reply".into(),
        ));
    }
    if task.planning.discussion.pending.is_some() || task.has_active_run() {
        return Err(crate::error::CoreError::Invalid(
            "the planner is still answering the last reply".into(),
        ));
    }
    task.planning.discussion.pending = Some(text.to_string());
    task.planning.discussion.pending_from_engine = false;
    Ok(())
}

/// "Skip to plan": the plan is written from the decisions so far.
pub fn apply_skip(task: &mut Task) -> Result<()> {
    let ok = task.phase == Phase::Planning
        && matches!(
            task.planning.stage,
            PlanningStage::Discussing | PlanningStage::NotStarted
        )
        && task.require_plan_approval;
    if !ok {
        return Err(crate::error::CoreError::Invalid(
            "there is no planning discussion to skip".into(),
        ));
    }
    if task.has_active_run() {
        return Err(crate::error::CoreError::Invalid(
            "pause the task before skipping to the plan".into(),
        ));
    }
    let d = &mut task.planning.discussion;
    d.skipped = true;
    d.pending = None;
    d.question = None;
    task.planning.stage = PlanningStage::Decided;
    task.run = None;
    Ok(())
}

/// What the transcript and the next turn are told about missed decisions (the ids they will get).
pub fn missed_note(task: &Task, missed: &[MissedOut]) -> String {
    let mut next = task
        .planning
        .discussion
        .nodes
        .iter()
        .filter_map(|d| d.id.strip_prefix("D-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let mut note = String::from(
        "Before writing the plan, the plan step found decisions the discussion has not settled. \
         They are now open in the tree; ask about them, one at a time:\n",
    );
    for m in missed {
        next += 1;
        note.push_str(&format!("\n- D-{next}: {}", m.question.trim()));
        if !m.why.trim().is_empty() {
            note.push_str(&format!(" ({})", m.why.trim()));
        }
    }
    note
}

/// The plan step found decisions the discussion never reached: they become open decisions and
/// the discussion resumes on them, once (`missed_used`). Returns the note the next turn answers.
pub fn apply_missed(task: &mut Task, missed: &[MissedOut]) -> Result<String> {
    let note = missed_note(task, missed);
    let d = &mut task.planning.discussion;
    for m in missed {
        let id = d.next_node_id();
        d.nodes.push(DecisionNode {
            id,
            question: m.question.trim().to_string(),
            recommendation: m.recommendation.trim().to_string(),
            depends_on: Vec::new(),
            status: NodeStatus::Open,
            decision: None,
            pruned_why: None,
        });
    }
    d.missed_used = true;
    d.pending = Some(note.clone());
    d.pending_from_engine = true;
    d.question = None;
    task.planning.stage = PlanningStage::Discussing;
    task.run = None;
    Ok(note)
}

/// The engine's own QA subtask (see [`ENGINE_REVIEW_ID`]).
pub fn engine_review() -> Subtask {
    let mut review = Subtask::new(
        ENGINE_REVIEW_ID,
        SubtaskKind::Qa,
        "Engine code review",
        "Review the task's whole diff against the task description.",
    );
    review.progress_label = Some("Reviewing the whole diff".into());
    review
}

/// Stop for the user: the open findings wait for a decision in AI review.
pub fn apply_decide(task: &mut Task, reason: DecisionReason) -> Result<()> {
    task.review.decision = Some(Decision { reason });
    task.review.granted = false;
    task.run = None;
    Ok(())
}

fn require_decision(task: &Task) -> Result<()> {
    if task.review.decision.is_none() {
        return Err(crate::error::CoreError::Invalid(
            "the task is not waiting for a decision on its findings".into(),
        ));
    }
    Ok(())
}

/// Accept `id` as it is, with the user's note.
fn accept_finding(task: &mut Task, id: &str, note: &str) -> Result<()> {
    let round = task.review_round();
    let f = task
        .finding_mut(id)
        .ok_or_else(|| crate::error::CoreError::Invalid(format!("there is no finding {id}")))?;
    if f.status != FindingStatus::Open {
        return Err(crate::error::CoreError::Invalid(format!(
            "finding {id} is not open"
        )));
    }
    f.status = FindingStatus::Accepted;
    f.history.push(FindingNote {
        round,
        by: USER.into(),
        said: Said::Accepted,
        text: note.trim().to_string(),
    });
    Ok(())
}

/// The user's "one more round": accept the findings in `accept` as they are, send the rest of
/// the open ones (and failing checks) back to dev for exactly one round, then ask again. With
/// nothing left to send, the task goes on to human review. Returns the rework subtask, if any.
pub fn apply_decision_round(
    task: &mut Task,
    accept: &[(String, String)],
    note: &str,
    settings: &Settings,
) -> Result<Option<String>> {
    require_decision(task)?;
    for (id, why) in accept {
        accept_finding(task, id, why)?;
    }
    // The round the user grants is not stopped by an earlier failure's fingerprint.
    task.review.checks_failure = None;
    // Checks that ran out of time run again (with the time limit as it is now), and so do checks
    // that could not run (the user fixed the computer), with no rework.
    // Checks that could not run are run again once; still not running after that, the round goes
    // to development like any failure (whatever stopped the rounds: the limit, a granted round).
    let rerun_cannot_run = task.checks_cannot_run() && !task.review.checks_rerun;
    if task.checks_timed_out() || rerun_cannot_run {
        task.review.checks_rerun = rerun_cannot_run;
        let timed_out: Vec<String> = task
            .repos_to_check()
            .into_iter()
            .filter(|r| {
                task.review
                    .checks
                    .get(*r)
                    .is_some_and(|c| c.timed_out || (rerun_cannot_run && c.cannot_run))
            })
            .map(String::from)
            .collect();
        for r in timed_out {
            task.review.checks.remove(&r);
        }
        task.review.decision = None;
        return Ok(None);
    }
    let checks_failed = task.checks_failed();
    if !checks_failed && task.open_fixes().next().is_none() {
        apply_finish_review(task)?;
        return Ok(None);
    }
    let cause = if checks_failed {
        ReworkCause::Checks
    } else {
        ReworkCause::Qa
    };
    let mut feedback = rework_feedback(task, cause);
    if checks_failed && task.open_fixes().next().is_some() {
        feedback.push_str("\n\n");
        feedback.push_str(&rework_feedback(task, ReworkCause::Qa));
    }
    if !note.trim().is_empty() {
        feedback.push_str(&format!("\n\nThe reviewer adds: {}", note.trim()));
    }
    let fixes = task.open_fixes().map(|f| f.id.clone()).collect();
    let id = add_rework(task, feedback, fixes, settings)?;
    task.review.granted = true;
    Ok(Some(id))
}

/// The user's "accept as is": every open finding to fix is accepted, and the task goes on to
/// human review.
pub fn apply_accept_all(task: &mut Task, note: &str) -> Result<()> {
    require_decision(task)?;
    let open: Vec<String> = task.open_fixes().map(|f| f.id.clone()).collect();
    for id in open {
        accept_finding(task, &id, note)?;
    }
    apply_finish_review(task)
}

/// Record a QA answer: its rulings on earlier findings (one "still open" keeps a finding open),
/// its new findings under fresh ids, and its verdict. Rulings on unknown findings, or on findings
/// raised in this round, are ignored, except the judge's `duplicate` on a finding another
/// reviewer raised this round: a repeat of an earlier finding, open or settled, goes with it.
pub fn apply_qa_answer(task: &mut Task, sub_id: &str, out: QaOut) -> Result<()> {
    let round = task.review_round();
    let is_judge = judge(task) == Some(sub_id);
    // The other rulings first, so a duplicate's target is judged as they leave it, whatever
    // order the answer gives (check_rulings judges it the same way).
    let mut rulings = out.rulings;
    rulings.sort_by_key(|r| r.status == RulingStatus::Duplicate);
    for r in rulings {
        let said = match r.status {
            RulingStatus::Open => Said::Open,
            RulingStatus::Closed => Said::Closed,
            RulingStatus::DisputeAccepted => Said::DisputeAccepted,
            RulingStatus::Duplicate => Said::Duplicate,
        };
        let repeat = said == Said::Duplicate && is_repeat(task, sub_id, is_judge, round, &r.id);
        let of = if said == Said::Duplicate {
            duplicate_target(task, &r.id, repeat, r.of.as_deref())
        } else {
            None
        };
        let Some(f) = task.finding_mut(&r.id) else {
            continue;
        };
        // Only earlier rounds' findings are shown for a ruling; this round's are each reviewer's
        // own first look (but for the judge's repeats).
        if (f.round >= round && !repeat)
            || f.status == FindingStatus::Accepted
            || (said == Said::Duplicate && of.is_none())
        {
            continue;
        }
        if said == Said::Duplicate {
            f.duplicate_of = of;
        }
        f.history.push(FindingNote {
            round,
            by: sub_id.to_string(),
            said,
            text: r.why.trim().to_string(),
        });
        f.settle(round);
        if f.status != FindingStatus::Duplicate {
            f.duplicate_of = None;
        }
    }
    // A finding that became a duplicate takes its own duplicates with it: each points at the
    // finding it repeats in the end, so labels and the rework's "Seen again" lines see it.
    let roots: Vec<(String, String)> = task
        .review
        .findings
        .iter()
        .filter(|f| f.status == FindingStatus::Duplicate)
        .filter_map(|f| {
            let target = f.duplicate_of.as_deref()?;
            let root = repeat_root(task, target)?;
            (root != target && root != f.id).then(|| (f.id.clone(), root))
        })
        .collect();
    for (id, root) in roots {
        if let Some(f) = task.finding_mut(&id) {
            f.duplicate_of = Some(root);
        }
    }
    for n in out.findings {
        let id = task.next_finding_id();
        task.review.findings.push(Finding {
            id: id.clone(),
            kind: n.kind,
            title: n.title.trim().to_string(),
            file: n.file.filter(|f| !f.trim().is_empty()),
            line: n.line,
            scenario: n.scenario.trim().to_string(),
            raised_by: sub_id.to_string(),
            round,
            status: FindingStatus::Open,
            duplicate_of: None,
            history: Vec::new(),
        });
    }
    let sub = task
        .subtask_mut(sub_id)
        .ok_or_else(|| crate::error::CoreError::Invalid(format!("no subtask {sub_id:?}")))?;
    sub.status = SubtaskStatus::Done;
    sub.finished_at = Some(crate::util::now_ms());
    sub.verdict = Some(QaVerdict {
        summary: out.summary,
        recommendation: out.recommendation.filter(|r| !r.trim().is_empty()),
    });
    Ok(())
}

/// The judge closing another reviewer's new finding as a repeat of an earlier one (the F-17
/// case: the cold review raising again what was closed earlier in the round).
fn is_repeat(task: &Task, sub_id: &str, is_judge: bool, round: u32, id: &str) -> bool {
    is_judge
        && task
            .finding(id)
            .is_some_and(|f| f.round >= round && f.raised_by != sub_id)
}

/// Where a `duplicate` ruling on `id` may go, or None when it cannot be recorded. Either way the
/// target is followed to the finding it repeats in the end, so the order of an answer's
/// duplicates does not matter. A repeat goes into any earlier finding; any other finding only
/// into an open one, so an earlier finding cannot vanish into a closed, accepted or circular one. Either way the target is a finding to fix, or of the same
/// kind.
fn duplicate_target(task: &Task, id: &str, repeat: bool, of: Option<&str>) -> Option<String> {
    let kind = task.finding(id).map(|f| f.kind);
    let fits = |t: &Finding| t.kind == FindingKind::Fix || Some(t.kind) == kind;
    let of = of?;
    if repeat {
        repeat_root(task, of)
            .filter(|root| root != id)
            .filter(|root| task.finding(root).is_some_and(fits))
    } else {
        repeat_root(task, of)
            .filter(|root| root != id)
            .and_then(|root| task.finding(&root))
            .filter(|t| t.status == FindingStatus::Open && fits(t))
            .map(|t| t.id.clone())
    }
}

/// The finding `id` stands for in the end: itself, or what the duplicates it is one of point to.
/// None for an unknown id or a loop.
fn repeat_root(task: &Task, id: &str) -> Option<String> {
    let mut at = task.finding(id)?;
    for _ in 0..task.review.findings.len() {
        match (&at.status, &at.duplicate_of) {
            (FindingStatus::Duplicate, Some(next)) => at = task.finding(next)?,
            _ => return Some(at.id.clone()),
        }
    }
    None
}

/// Record a rework subtask's answers to the findings it was sent ("fixed" or "disputed").
pub fn apply_dev_answers(task: &mut Task, sub_id: &str, answers: Vec<DevAnswerOut>) {
    let round = task.review_round();
    let fixes = task
        .subtask(sub_id)
        .map(|s| s.fixes.clone())
        .unwrap_or_default();
    for a in answers {
        if !fixes.contains(&a.id) {
            continue;
        }
        if let Some(f) = task.finding_mut(&a.id) {
            f.history.push(FindingNote {
                round,
                by: sub_id.to_string(),
                said: match a.said {
                    DevSaid::Fixed => Said::Fixed,
                    DevSaid::Disputed => Said::Disputed,
                },
                text: a.why.trim().to_string(),
            });
        }
    }
}

/// Finish AI review. When checks still failed, the QA subtasks never ran; they are marked
/// skipped. Open findings stay in the ledger for the human reviewer.
pub fn apply_finish_review(task: &mut Task) -> Result<()> {
    task.review.decision = None;
    task.review.granted = false;
    let now = crate::util::now_ms();
    for qa in task
        .subtasks
        .iter_mut()
        .filter(|s| s.kind == SubtaskKind::Qa && s.status == SubtaskStatus::Pending)
    {
        qa.status = SubtaskStatus::Skipped;
        qa.finished_at = Some(now);
        qa.skipped_reason = Some("not run: the checks were still failing".into());
    }
    task.run = None;
    apply_move(task, Phase::HumanReview, Mover::Engine)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::output::{FindingOut, RulingOut};
    use super::*;
    use crate::task::{AgentConfig, Checks, Provider, Run, RunKind, RunState};
    use crate::util::ROOT_REPO;
    use std::collections::BTreeMap;

    fn settings() -> Settings {
        Settings::default()
    }

    fn base() -> Task {
        let mut t = Task::new("t", "", AgentConfig::new(Provider::Mock));
        t.base_commits.insert(ROOT_REPO.into(), "abc".into());
        t
    }

    fn sub(id: &str, kind: SubtaskKind, status: SubtaskStatus, finished: Option<i64>) -> Subtask {
        let mut s = Subtask::new(id, kind, id, id);
        s.status = status;
        s.finished_at = finished;
        s
    }

    fn with_phase(mut t: Task, phase: Phase) -> Task {
        t.phase = phase;
        t.planning.stage = PlanningStage::Approved;
        t
    }

    /// Checks that ran against `commit`.
    fn checks(passed: bool, commit: &str) -> BTreeMap<String, Checks> {
        let checks = Checks {
            passed,
            summary: if passed {
                "✓ build".into()
            } else {
                "✗ build".into()
            },
            details: (!passed).then(|| "error at x".into()),
            timed_out: false,
            cannot_run: false,
            at: 0,
            commit: commit.into(),
        };
        BTreeMap::from([(ROOT_REPO.to_string(), checks)])
    }

    fn done_dev(id: &str, checkpoint: &str) -> Subtask {
        let mut s = sub(id, SubtaskKind::Dev, SubtaskStatus::Done, Some(1));
        s.checkpoints.insert(ROOT_REPO.into(), checkpoint.into());
        s
    }

    /// A QA subtask finishing with `findings` (kind, title) and `rulings` (id, status).
    fn answer(
        t: &mut Task,
        sub: &str,
        findings: &[(FindingKind, &str)],
        rulings: &[(&str, RulingStatus, Option<&str>)],
    ) {
        let out = QaOut {
            summary: "checked".into(),
            findings: findings
                .iter()
                .map(|(kind, title)| FindingOut {
                    kind: *kind,
                    title: (*title).into(),
                    file: Some("src/a.rs".into()),
                    line: Some(3),
                    scenario: format!("{title} happens"),
                })
                .collect(),
            rulings: rulings
                .iter()
                .map(|(id, status, of)| RulingOut {
                    id: (*id).into(),
                    status: *status,
                    of: of.map(String::from),
                    why: "looked".into(),
                })
                .collect(),
            recommendation: None,
            learnings: vec![],
        };
        apply_qa_answer(t, sub, out).unwrap();
    }

    /// AI review with one finished dev subtask, passing checks and these pending QA subtasks.
    fn in_review(qa: &[&str]) -> Task {
        let mut t = with_phase(base(), Phase::AiReview);
        t.subtasks = vec![done_dev("dev-1", "c1")];
        for id in qa {
            t.subtasks
                .push(sub(id, SubtaskKind::Qa, SubtaskStatus::Pending, None));
        }
        t.review.checks = checks(true, "c1");
        t
    }

    /// Finish the newest rework subtask with a checkpoint, as dev would, and come back to review.
    fn finish_rework(t: &mut Task, checkpoint: &str) {
        let id = t
            .subtasks
            .iter()
            .rfind(|s| s.rework_round.is_some())
            .unwrap()
            .id
            .clone();
        let r = t.subtask_mut(&id).unwrap();
        r.status = SubtaskStatus::Done;
        r.finished_at = Some(5);
        r.checkpoints.insert(ROOT_REPO.into(), checkpoint.into());
        t.phase = Phase::AiReview;
        t.review.checks = checks(true, checkpoint);
    }

    #[test]
    fn planning_steps() {
        let s = settings();
        let mut t = Task::new("t", "", AgentConfig::new(Provider::Mock));
        assert_eq!(next_step(&t, &s), Step::CreateWorktree);
        t.base_commits.insert(ROOT_REPO.into(), "abc".into());
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Plan));
        t.require_plan_approval = true;
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Turn));
        t.planning.stage = PlanningStage::Discussing;
        assert_eq!(next_step(&t, &s), Step::Wait(Waiting::Reply));
        t.planning.discussion.pending = Some("cursor".into());
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Turn));
        t.planning.discussion.pending = None;
        t.planning.stage = PlanningStage::Decided;
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Plan));
        t.planning.stage = PlanningStage::PlanReady;
        assert_eq!(next_step(&t, &s), Step::Wait(Waiting::Approval));
        t.planning.revision = Some("use a cursor".into());
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Plan));
        t.planning.revision = None;
        t.require_plan_approval = false;
        assert_eq!(next_step(&t, &s), Step::AutoApprove);
        t.planning.stage = PlanningStage::Approved;
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Subtasks));
        t.subtasks
            .push(sub("dev-1", SubtaskKind::Dev, SubtaskStatus::Pending, None));
        assert_eq!(next_step(&t, &s), Step::Move(Phase::InProgress));
    }

    #[test]
    fn dev_steps_run_pending_subtasks_in_order() {
        let s = settings();
        let mut t = with_phase(base(), Phase::InProgress);
        t.subtasks = vec![
            sub("dev-1", SubtaskKind::Dev, SubtaskStatus::Done, Some(1)),
            sub("dev-2", SubtaskKind::Dev, SubtaskStatus::Skipped, Some(2)),
            sub("dev-3", SubtaskKind::Dev, SubtaskStatus::Pending, None),
            sub("qa-1", SubtaskKind::Qa, SubtaskStatus::Pending, None),
        ];
        assert_eq!(
            next_step(&t, &s),
            Step::Agent(AgentStep::Dev("dev-3".into()))
        );
        t.subtasks[2].status = SubtaskStatus::Done;
        t.subtasks[2].finished_at = Some(3);
        assert_eq!(next_step(&t, &s), Step::Move(Phase::AiReview));
    }

    #[test]
    fn a_halted_run_stops_everything() {
        let s = settings();
        let mut t = with_phase(base(), Phase::InProgress);
        t.subtasks = vec![sub("dev-1", SubtaskKind::Dev, SubtaskStatus::Pending, None)];
        for state in [
            RunState::Paused,
            RunState::Interrupted,
            RunState::Failed,
            RunState::RateLimited,
            RunState::LoggedOut,
        ] {
            t.run = Some(Run::new(RunKind::Dev, state, Some("dev-1".into())));
            assert_eq!(next_step(&t, &s), Step::Halted, "{state:?}");
        }
        t.run.as_mut().unwrap().state = RunState::Done;
        assert_eq!(
            next_step(&t, &s),
            Step::Agent(AgentStep::Dev("dev-1".into()))
        );
    }

    #[test]
    fn review_runs_checks_first_then_qa() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-2"]);
        t.review.checks.clear();
        assert_eq!(next_step(&t, &s), Step::RunChecks);
        t.review.checks = checks(true, "c0"); // ran against an older commit
        assert_eq!(next_step(&t, &s), Step::RunChecks);
        t.review.checks = checks(true, "c1");
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Qa("qa-1".into())));
        answer(&mut t, "qa-1", &[(FindingKind::Note, "naming")], &[]);
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Qa("qa-2".into())));
        answer(
            &mut t,
            "qa-2",
            &[(FindingKind::Person, "try on Windows")],
            &[],
        );
        assert_eq!(
            next_step(&t, &s),
            Step::FinishReview,
            "notes and person findings never send work back"
        );
        t.validate().unwrap();
    }

    #[test]
    fn failures_rework_until_the_limit_then_ask() {
        let s = settings();
        assert_eq!(s.rework_limit(), 5);
        let mut t = in_review(&["qa-1"]);
        t.review.checks = checks(false, "c1");
        assert_eq!(next_step(&t, &s), Step::Rework(ReworkCause::Checks));
        t.review.rework_count = 5;
        assert_eq!(next_step(&t, &s), Step::Decide(DecisionReason::Limit));

        t.review.rework_count = 0;
        t.review.checks = checks(true, "c1");
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "crash on empty input")],
            &[],
        );
        assert_eq!(next_step(&t, &s), Step::Rework(ReworkCause::Qa));
        t.review.rework_count = 5;
        assert_eq!(next_step(&t, &s), Step::Decide(DecisionReason::Limit));
        apply_decide(&mut t, DecisionReason::Limit).unwrap();
        assert_eq!(next_step(&t, &s), Step::Wait(Waiting::Decision));
        t.validate().unwrap();
    }

    #[test]
    fn a_rework_round_sends_the_open_fixes_and_resets_qa() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-user-skipped"]);
        t.subtasks[2].status = SubtaskStatus::Skipped;
        t.subtasks[2].finished_at = Some(31);
        answer(
            &mut t,
            "qa-1",
            &[
                (FindingKind::Fix, "broken thing"),
                (FindingKind::Note, "style"),
            ],
            &[],
        );
        let raised: Vec<&str> = t
            .review
            .findings
            .iter()
            .filter(|f| f.raised_by == "qa-1")
            .map(|f| f.id.as_str())
            .collect();
        assert_eq!(raised, ["F-1", "F-2"]);

        let id = apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        assert_eq!(id, "rework-1");
        assert_eq!(t.phase, Phase::InProgress);
        assert_eq!(t.review.rework_count, 1);
        let rework = t.subtask("rework-1").unwrap();
        assert_eq!(rework.title, "Rework round 1");
        assert_eq!(rework.rework_round, Some(1));
        assert_eq!(rework.fixes, ["F-1"], "only findings to fix go back");
        assert!(rework.detail.contains("F-1: broken thing (src/a.rs:3)"));
        assert!(rework.detail.contains("broken thing happens"));
        assert!(!rework.detail.contains("style"));
        assert_eq!(t.subtasks[1].id, "rework-1", "rework goes before QA");
        let qa = t.subtask("qa-1").unwrap();
        assert_eq!(qa.status, SubtaskStatus::Pending);
        assert!(qa.verdict.is_none());
        assert_eq!(
            t.subtask("qa-user-skipped").unwrap().status,
            SubtaskStatus::Skipped,
            "a user's skip must survive a rework round"
        );
        assert_eq!(t.review_round(), 2);
        t.validate().unwrap();
        assert_eq!(
            next_step(&t, &s),
            Step::Agent(AgentStep::Dev("rework-1".into()))
        );
    }

    #[test]
    fn one_still_open_ruling_keeps_a_finding_open() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-review"]);
        answer(
            &mut t,
            "qa-1",
            &[
                (FindingKind::Fix, "a"),
                (FindingKind::Fix, "b"),
                (FindingKind::Fix, "c"),
            ],
            &[],
        );
        answer(&mut t, "qa-review", &[(FindingKind::Fix, "b again")], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        // Round 2: qa-1 closes a and b; the engine review keeps a open, closes c, and merges
        // its own "b again" into b.
        answer(
            &mut t,
            "qa-1",
            &[],
            &[
                ("F-1", RulingStatus::Closed, None),
                ("F-2", RulingStatus::Closed, None),
            ],
        );
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-1", RulingStatus::Open, None),
                ("F-3", RulingStatus::DisputeAccepted, None),
                ("F-4", RulingStatus::Duplicate, Some("F-2")),
                ("F-9", RulingStatus::Closed, None),
            ],
        );
        let status = |t: &Task, id: &str| t.finding(id).unwrap().status;
        assert_eq!(status(&t, "F-1"), FindingStatus::Open);
        assert_eq!(status(&t, "F-2"), FindingStatus::Closed);
        assert_eq!(status(&t, "F-3"), FindingStatus::Closed);
        // Not merged into F-2, which this round closed: a duplicate may only join an open one.
        assert_eq!(status(&t, "F-4"), FindingStatus::Open);
        assert!(t.finding("F-4").unwrap().duplicate_of.is_none());
        assert_eq!(
            next_step(&t, &s),
            Step::Rework(ReworkCause::Qa),
            "progress was made"
        );
        t.validate().unwrap();
    }

    #[test]
    fn the_judge_closes_another_reviewers_repeat_of_a_settled_finding_with_it() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-review"]);
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a"), (FindingKind::Fix, "b")],
            &[],
        );
        answer(&mut t, "qa-review", &[], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        // Round 2: qa-1 closes a and b, and raises a again as new (F-3) and something real (F-4).
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a again"), (FindingKind::Fix, "d")],
            &[
                ("F-1", RulingStatus::Closed, None),
                ("F-2", RulingStatus::Closed, None),
            ],
        );
        // The judge closes F-3 as a repeat of the closed F-1; it may not touch F-4 otherwise.
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-3", RulingStatus::Duplicate, Some("F-1")),
                ("F-4", RulingStatus::Closed, None),
            ],
        );
        let f3 = t.finding("F-3").unwrap();
        assert_eq!(f3.status, FindingStatus::Duplicate);
        assert_eq!(f3.duplicate_of.as_deref(), Some("F-1"));
        assert_eq!(
            t.finding("F-4").unwrap().status,
            FindingStatus::Open,
            "only a duplicate ruling counts on another reviewer's new finding"
        );
        assert_eq!(
            t.open_fixes().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["F-4"]
        );
        assert_eq!(
            next_step(&t, &s),
            Step::Rework(ReworkCause::Qa),
            "F-4 goes back alone"
        );
        t.validate().unwrap();
    }

    /// A round where qa-1 closed F-1 (a) and raised it again as F-3 ("a back"), for the judge.
    fn closed_and_raised_again() -> Task {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-review"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        answer(&mut t, "qa-review", &[(FindingKind::Note, "n")], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a back")],
            &[("F-1", RulingStatus::Closed, None)],
        );
        t
    }

    #[test]
    fn a_regression_reopens_the_settled_finding_with_the_repeat_merged_into_it() {
        let s = settings();
        let mut t = closed_and_raised_again();
        // The judge finds the problem still there: F-1 open again, F-3 its duplicate.
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-1", RulingStatus::Open, None),
                ("F-3", RulingStatus::Duplicate, Some("F-1")),
            ],
        );
        assert_eq!(t.finding("F-1").unwrap().status, FindingStatus::Open);
        assert_eq!(t.finding("F-3").unwrap().status, FindingStatus::Duplicate);
        // F-1 was what the last rework fixed and it is still open: the user decides, as for any
        // round that fixed nothing it was sent.
        assert_eq!(next_step(&t, &s), Step::Decide(DecisionReason::Stuck));
        // Another round sends development F-1 with what the repeat saw.
        let feedback = rework_feedback(&t, ReworkCause::Qa);
        assert!(feedback.contains("F-1: a"), "{feedback}");
        assert!(
            feedback
                .contains("Seen again in round 2 (qa-1, F-3): a back (src/a.rs:3). a back happens"),
            "{feedback}"
        );
        t.validate().unwrap();
    }

    #[test]
    fn a_duplicate_the_engine_cannot_record_gets_a_repair_turn() {
        let t = closed_and_raised_again();
        let ruling = |id: &str, of: Option<&str>| QaOut {
            summary: "s".into(),
            findings: vec![],
            rulings: vec![RulingOut {
                id: id.into(),
                status: RulingStatus::Duplicate,
                of: of.map(String::from),
                why: "same".into(),
            }],
            recommendation: None,
            learnings: vec![],
        };
        // The judge's repeat into the closed F-1 can be recorded; into itself, nothing, an
        // unknown id or a note (F-2) it cannot.
        assert!(check_rulings(&t, "qa-review", &ruling("F-3", Some("F-1"))).is_ok());
        for of in [Some("F-3"), None, Some("F-9"), Some("F-2")] {
            let err = check_rulings(&t, "qa-review", &ruling("F-3", of)).unwrap_err();
            assert!(err.contains("cannot be recorded: F-3"), "{of:?}: {err}");
        }
        // Another reviewer's ruling on a new finding is ignored, not refused.
        assert!(check_rulings(&t, "qa-1", &ruling("F-3", None)).is_ok());
    }

    #[test]
    fn a_duplicate_is_judged_on_the_ledger_the_answers_other_rulings_leave() {
        let t = closed_and_raised_again();
        let out = |rulings: Vec<(&str, RulingStatus, Option<&str>)>| QaOut {
            summary: "s".into(),
            findings: vec![],
            rulings: rulings
                .into_iter()
                .map(|(id, status, of)| RulingOut {
                    id: id.into(),
                    status,
                    of: of.map(String::from),
                    why: "w".into(),
                })
                .collect(),
            recommendation: None,
            learnings: vec![],
        };
        // F-2 (a note from round 1, open) duplicated into F-1, which the same answer reopens:
        // fine in either order.
        let reopen = ("F-1", RulingStatus::Open, None);
        let dup = ("F-2", RulingStatus::Duplicate, Some("F-1"));
        assert!(check_rulings(&t, "qa-review", &out(vec![reopen, dup])).is_ok());
        assert!(check_rulings(&t, "qa-review", &out(vec![dup, reopen])).is_ok());
        let mut applied = t.clone();
        apply_qa_answer(&mut applied, "qa-review", out(vec![dup, reopen])).unwrap();
        assert_eq!(
            applied.finding("F-2").unwrap().status,
            FindingStatus::Duplicate
        );
    }

    #[test]
    fn duplicates_of_duplicates_land_on_the_open_finding_in_either_order() {
        let s = settings();
        let mut base = in_review(&["qa-1", "qa-review"]);
        answer(
            &mut base,
            "qa-1",
            &[
                (FindingKind::Fix, "a"),
                (FindingKind::Fix, "b"),
                (FindingKind::Fix, "c"),
            ],
            &[],
        );
        answer(&mut base, "qa-review", &[], &[]);
        apply_rework(&mut base, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut base, "c2");
        answer(&mut base, "qa-1", &[], &[]);
        let one = ("F-2", RulingStatus::Duplicate, Some("F-3"));
        let two = ("F-1", RulingStatus::Duplicate, Some("F-2"));
        for rulings in [[one, two], [two, one]] {
            let mut t = base.clone();
            answer(&mut t, "qa-review", &[], &rulings);
            assert_eq!(
                t.finding("F-2").unwrap().duplicate_of.as_deref(),
                Some("F-3")
            );
            // Flat in either order: F-1 points at F-3, not at the duplicate F-2.
            assert_eq!(
                t.finding("F-1").unwrap().duplicate_of.as_deref(),
                Some("F-3")
            );
            assert_eq!(t.finding("F-1").unwrap().status, FindingStatus::Duplicate);
            assert_eq!(
                t.open_fixes().map(|f| f.id.as_str()).collect::<Vec<_>>(),
                ["F-3"]
            );
            t.validate().unwrap();
        }
    }

    #[test]
    fn an_earlier_finding_repeating_a_settled_one_must_be_ruled_closed() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-review"]);
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a"), (FindingKind::Fix, "b")],
            &[],
        );
        answer(&mut t, "qa-review", &[], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        answer(&mut t, "qa-1", &[], &[("F-1", RulingStatus::Closed, None)]);
        // F-2, from round 1 and still open, repeats the now closed F-1: not a duplicate.
        let out = QaOut {
            summary: "s".into(),
            findings: vec![],
            rulings: vec![RulingOut {
                id: "F-2".into(),
                status: RulingStatus::Duplicate,
                of: Some("F-1".into()),
                why: "same".into(),
            }],
            recommendation: None,
            learnings: vec![],
        };
        let err = check_rulings(&t, "qa-review", &out).unwrap_err();
        assert!(err.contains("rule it `closed`"), "{err}");
    }

    #[test]
    fn a_repeat_goes_to_the_finding_its_target_repeats_in_the_end() {
        let mut t = closed_and_raised_again();
        // F-4 repeats F-3, itself a repeat of F-1: F-4 goes to F-1.
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a once more")], &[]);
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-3", RulingStatus::Duplicate, Some("F-1")),
                ("F-4", RulingStatus::Duplicate, Some("F-3")),
            ],
        );
        assert_eq!(
            t.finding("F-4").unwrap().duplicate_of.as_deref(),
            Some("F-1")
        );
        t.validate().unwrap();
    }

    #[test]
    fn a_repeat_merges_into_an_open_finding_and_only_the_judge_may_rule_it() {
        let s = settings();
        let mut t = in_review(&["qa-1", "qa-2", "qa-review"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        answer(&mut t, "qa-2", &[], &[]);
        answer(&mut t, "qa-review", &[], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        // Round 2: F-1 stays open; qa-1 raises it again as F-2; qa-2 (not the judge) tries to
        // close that repeat and is ignored.
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a still")],
            &[("F-1", RulingStatus::Open, None)],
        );
        answer(
            &mut t,
            "qa-2",
            &[],
            &[("F-2", RulingStatus::Duplicate, Some("F-1"))],
        );
        assert_eq!(t.finding("F-2").unwrap().status, FindingStatus::Open);
        // The judge merges it into F-1, still open, which goes back to development alone.
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-1", RulingStatus::Open, None),
                ("F-2", RulingStatus::Duplicate, Some("F-1")),
            ],
        );
        assert_eq!(t.finding("F-2").unwrap().status, FindingStatus::Duplicate);
        assert_eq!(
            t.open_fixes().map(|f| f.id.as_str()).collect::<Vec<_>>(),
            ["F-1"]
        );
        t.validate().unwrap();
    }

    #[test]
    fn a_round_that_closes_nothing_stops_early() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        answer(&mut t, "qa-1", &[], &[("F-1", RulingStatus::Open, None)]);
        answer(&mut t, ENGINE_REVIEW_ID, &[], &[]);
        assert_eq!(next_step(&t, &s), Step::Decide(DecisionReason::Stuck));
    }

    #[test]
    fn one_more_round_sends_back_only_what_was_not_accepted_then_asks_again() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a"), (FindingKind::Fix, "b")],
            &[],
        );
        t.review.rework_count = 5;
        apply_decide(&mut t, DecisionReason::Limit).unwrap();
        assert!(
            apply_move(&mut t, Phase::HumanReview, Mover::User).is_err(),
            "a drag cannot skip the decision"
        );

        let id = apply_decision_round(
            &mut t,
            &[("F-2".into(), "fine for now".into())],
            "keep it small",
            &s,
        )
        .unwrap()
        .unwrap();
        let rework = t.subtask(&id).unwrap();
        assert_eq!(rework.fixes, ["F-1"]);
        assert!(rework.detail.contains("keep it small"));
        assert_eq!(t.finding("F-2").unwrap().status, FindingStatus::Accepted);
        assert!(t.review.granted && t.review.decision.is_none());
        t.validate().unwrap();

        finish_rework(&mut t, "c2");
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "c")],
            &[
                ("F-1", RulingStatus::Closed, None),
                ("F-2", RulingStatus::Open, None),
            ],
        );
        answer(&mut t, ENGINE_REVIEW_ID, &[], &[]);
        assert_eq!(
            t.finding("F-2").unwrap().status,
            FindingStatus::Accepted,
            "accepted stays accepted"
        );
        assert_eq!(
            next_step(&t, &s),
            Step::Decide(DecisionReason::Granted),
            "one round only"
        );
    }

    #[test]
    fn accepting_everything_goes_to_human_review() {
        let mut t = in_review(&["qa-1"]);
        answer(
            &mut t,
            "qa-1",
            &[(FindingKind::Fix, "a"), (FindingKind::Person, "look at it")],
            &[],
        );
        assert!(
            apply_accept_all(&mut t, "known").is_err(),
            "only at a decision"
        );
        apply_decide(&mut t, DecisionReason::Limit).unwrap();
        apply_accept_all(&mut t, "known").unwrap();
        assert_eq!(t.phase, Phase::HumanReview);
        assert_eq!(t.finding("F-1").unwrap().status, FindingStatus::Accepted);
        assert_eq!(
            t.finding("F-2").unwrap().status,
            FindingStatus::Open,
            "a person finding stays for review"
        );
        assert!(t.review.decision.is_none());
        t.validate().unwrap();
    }

    #[test]
    fn finishing_with_failing_checks_skips_unrun_qa() {
        let mut t = in_review(&["qa-1"]);
        t.review.checks = checks(false, "c1");
        apply_finish_review(&mut t).unwrap();
        assert_eq!(t.phase, Phase::HumanReview);
        assert_eq!(t.subtasks[1].status, SubtaskStatus::Skipped);
        assert!(
            t.subtasks[1].skipped_reason.is_some(),
            "engine skips are marked"
        );
        t.validate().unwrap();
    }

    #[test]
    fn human_review_and_done_wait() {
        let s = settings();
        assert_eq!(
            next_step(&with_phase(base(), Phase::HumanReview), &s),
            Step::Wait(Waiting::HumanReview)
        );
        assert_eq!(
            next_step(&with_phase(base(), Phase::Done), &s),
            Step::Wait(Waiting::Done)
        );
    }

    #[test]
    fn a_clock_jump_cannot_keep_checks_stale() {
        let s = settings();
        let mut t = with_phase(base(), Phase::AiReview);
        let mut dev = done_dev("dev-1", "c1");
        dev.finished_at = Some(i64::MAX); // finished "in the future"
        t.subtasks = vec![
            dev,
            sub("qa-1", SubtaskKind::Qa, SubtaskStatus::Pending, None),
        ];
        t.review.checks = checks(true, "c1");
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Qa("qa-1".into())));
    }

    #[test]
    fn the_discussion_ends_when_approval_is_switched_off() {
        let s = settings();
        let mut t = base();
        t.planning.stage = PlanningStage::Discussing;
        t.planning.discussion.pending = Some("a reply".into());
        t.require_plan_approval = false;
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Plan));
    }

    fn node(id: &str, status: NodeStatus, deps: &[&str]) -> crate::engine::output::NodeOut {
        crate::engine::output::NodeOut {
            id: id.into(),
            question: format!("{id}?"),
            recommendation: String::new(),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
            status,
            decision: (status == NodeStatus::Resolved).then(|| "yes".into()),
            pruned_why: (status == NodeStatus::Pruned).then(|| "moot".into()),
        }
    }

    fn turn(kind: TurnKind, nodes: Vec<crate::engine::output::NodeOut>) -> TurnOut {
        TurnOut {
            kind,
            message: "m".into(),
            question: (kind != TurnKind::Done).then(|| crate::engine::output::TurnQuestionOut {
                text: "q".into(),
                options: vec![],
                recommendation: String::new(),
                why: String::new(),
                node: nodes.last().map(|n| n.id.clone()),
            }),
            nodes,
        }
    }

    #[test]
    fn turns_build_the_tree_and_done_hands_over_to_the_plan() {
        use crate::engine::output::AgentOutput;
        let mut t = base();
        t.require_plan_approval = true;
        let first = turn(TurnKind::Question, vec![node("D-1", NodeStatus::Open, &[])]);
        first.validate().unwrap();
        // Ids are trimmed: " D-1 " in a dependency or the question names D-1.
        let mut spaced = turn(
            TurnKind::Question,
            vec![
                node("D-1", NodeStatus::Open, &[]),
                node("D-2", NodeStatus::Open, &[" D-1 "]),
            ],
        );
        spaced.question.as_mut().unwrap().node = Some("D-2 ".into());
        spaced.validate().unwrap();
        assert_eq!(spaced.tree()[1].depends_on, ["D-1"]);
        let session = DiscussionSession {
            id: "s1".into(),
            provider: crate::task::Provider::Mock,
        };
        apply_turn(&mut t, first, Some(session.clone())).unwrap();
        assert_eq!(t.planning.stage, PlanningStage::Discussing);
        assert_eq!(t.planning.discussion.turns, 1);
        assert_eq!(t.planning.discussion.session, Some(session));
        apply_reply(&mut t, "yes").unwrap();
        assert!(apply_reply(&mut t, "again").is_err(), "one reply per turn");

        // A turn that drops D-1 is refused for repair; a repaired one that still drops it keeps it.
        let lossy = turn(TurnKind::Question, vec![node("D-2", NodeStatus::Open, &[])]);
        assert!(check_turn(&t, &lossy).unwrap_err().contains("D-1"));
        apply_turn(&mut t, lossy, None).unwrap();
        let ids: Vec<_> = t
            .planning
            .discussion
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(ids, ["D-2", "D-1"]);

        // Structure: a cycle, a dangling dependency and a resolved node without a decision.
        let cycle = turn(
            TurnKind::Question,
            vec![
                node("D-1", NodeStatus::Open, &["D-2"]),
                node("D-2", NodeStatus::Open, &["D-1"]),
            ],
        );
        assert!(cycle.validate().unwrap_err().contains("circle"));
        let dangling = turn(
            TurnKind::Question,
            vec![node("D-1", NodeStatus::Open, &["D-9"])],
        );
        assert!(dangling.validate().is_err());
        let mut undecided = node("D-1", NodeStatus::Resolved, &[]);
        undecided.decision = None;
        assert!(
            turn(TurnKind::Question, vec![undecided])
                .validate()
                .is_err()
        );
        // Done with a decision still open is refused.
        assert!(
            turn(TurnKind::Done, vec![node("D-1", NodeStatus::Open, &[])])
                .validate()
                .is_err()
        );

        let done = turn(
            TurnKind::Done,
            vec![
                node("D-1", NodeStatus::Resolved, &[]),
                node("D-2", NodeStatus::Pruned, &["D-1"]),
            ],
        );
        done.validate().unwrap();
        t.planning.discussion.pending = Some("ok".into());
        apply_turn(&mut t, done, None).unwrap();
        assert_eq!(t.planning.stage, PlanningStage::Decided);
        assert!(
            t.planning.discussion.question.is_none() && t.planning.discussion.pending.is_none()
        );
        t.validate().unwrap();
        assert_eq!(next_step(&t, &settings()), Step::Agent(AgentStep::Plan));

        // The plan step's missed decisions reopen the discussion, once.
        let note = apply_missed(
            &mut t,
            &[crate::engine::output::MissedOut {
                question: "Page size?".into(),
                recommendation: "50".into(),
                why: "the plan needs it".into(),
            }],
        )
        .unwrap();
        assert!(note.contains("D-3: Page size?"));
        assert!(t.planning.discussion.missed_used);
        assert_eq!(next_step(&t, &settings()), Step::Agent(AgentStep::Turn));
        t.validate().unwrap();
    }

    #[test]
    fn skipping_is_only_for_a_discussion() {
        let mut t = base();
        assert!(
            apply_skip(&mut t).is_err(),
            "no plan approval, no discussion"
        );
        t.require_plan_approval = true;
        apply_skip(&mut t).unwrap();
        assert_eq!(t.planning.stage, PlanningStage::Decided);
        assert!(t.planning.discussion.skipped);
    }

    #[test]
    fn replanning_waits_for_approval_and_is_not_undone() {
        let s = settings();
        let mut t = with_phase(base(), Phase::AiReview);
        t.subtasks = vec![
            done_dev("dev-1", "c1"),
            sub("qa-1", SubtaskKind::Qa, SubtaskStatus::Pending, None),
        ];
        t.planning.plan = Some("# P".into());
        apply_move(&mut t, Phase::Planning, Mover::User).unwrap();
        assert!(t.subtasks.is_empty());
        assert_eq!(t.planning.stage, PlanningStage::PlanReady);
        assert!(!t.require_plan_approval, "the user's setting is untouched");
        assert_eq!(
            next_step(&t, &s),
            Step::Wait(Waiting::Approval),
            "the engine must not move it straight back"
        );
        t.validate().unwrap();
    }

    #[test]
    fn a_rework_drag_needs_feedback_and_user_rework_is_not_undone() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        answer(&mut t, "qa-1", &[], &[]);
        t.phase = Phase::HumanReview;
        t.review.rework_count = 2;
        assert!(apply_move(&mut t, Phase::InProgress, Mover::User).is_err());

        let id = apply_user_rework(&mut t, "Rename the endpoint", &s).unwrap();
        assert_eq!(t.phase, Phase::InProgress);
        assert_eq!(
            t.review.rework_count, 1,
            "a user rework starts a fresh budget"
        );
        let f = t.finding("F-1").unwrap();
        assert_eq!(
            (f.raised_by.as_str(), f.kind),
            (USER, FindingKind::Fix),
            "the request is checked like a finding"
        );
        let rework = t.subtask(&id).unwrap();
        assert!(rework.detail.contains("Rename the endpoint"));
        assert_eq!(rework.fixes, ["F-1"]);
        assert_eq!(next_step(&t, &s), Step::Agent(AgentStep::Dev(id)));
        assert!(
            apply_user_rework(&mut t, "again", &s).is_err(),
            "only from review"
        );
        t.validate().unwrap();
    }

    #[test]
    fn a_review_that_closes_everything_finishes() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        answer(&mut t, "qa-1", &[], &[("F-1", RulingStatus::Closed, None)]);
        assert_eq!(
            next_step(&t, &s),
            Step::Agent(AgentStep::Qa(ENGINE_REVIEW_ID.into())),
            "a 3.2-style task gets the engine's review from its first rework"
        );
        answer(&mut t, ENGINE_REVIEW_ID, &[], &[]);
        assert_eq!(next_step(&t, &s), Step::FinishReview);
    }

    #[test]
    fn a_replan_hands_the_findings_to_the_planner() {
        let mut t = in_review(&["qa-1"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        t.planning.plan = Some("# P".into());
        apply_move(&mut t, Phase::Planning, Mover::User).unwrap();
        assert!(t.review.findings.is_empty());
        assert_eq!(t.planning.previous_findings.len(), 1);
        t.validate().unwrap();
    }

    #[test]
    fn without_the_engine_review_the_last_qa_rules_on_everything() {
        let s = settings();
        // A 3.2 task: no qa-review. The user's request is ruled on by the last QA subtask.
        let mut t = in_review(&["qa-1", "qa-2"]);
        answer(&mut t, "qa-1", &[], &[]);
        answer(&mut t, "qa-2", &[], &[]);
        t.phase = Phase::HumanReview;
        apply_user_rework(&mut t, "Rename the endpoint", &s).unwrap();
        assert!(
            t.subtask(ENGINE_REVIEW_ID).is_some(),
            "added at the next round"
        );
        assert_eq!(judge(&t), Some(ENGINE_REVIEW_ID));
        // Skipped by the user: the last QA subtask that runs judges instead.
        let review = t.subtask_mut(ENGINE_REVIEW_ID).unwrap();
        review.status = SubtaskStatus::Skipped;
        review.finished_at = Some(9);
        assert_eq!(judge(&t), Some("qa-2"));
        finish_rework(&mut t, "c2");
        assert_eq!(
            to_rule_on(&t, "qa-2")
                .iter()
                .map(|f| f.id.as_str())
                .collect::<Vec<_>>(),
            ["F-1"]
        );
        assert!(to_rule_on(&t, "qa-1").is_empty(), "qa-1 raised nothing");
        let empty = QaOut {
            summary: "s".into(),
            findings: vec![],
            rulings: vec![],
            recommendation: None,
            learnings: vec![],
        };
        assert!(
            check_rulings(&t, "qa-2", &empty)
                .unwrap_err()
                .contains("F-1")
        );
        // A note or a finding for the person needs no ruling round after round.
        let f = t.finding_mut("F-1").unwrap();
        f.kind = FindingKind::Note;
        assert!(check_rulings(&t, "qa-2", &empty).is_ok());
        assert!(check_rulings(&t, "qa-1", &empty).is_ok());
    }

    #[test]
    fn a_finding_nobody_ruled_on_is_not_counted_as_unfixed() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &s).unwrap();
        finish_rework(&mut t, "c2");
        // The rework ran its QA, which forgot to rule: not stuck, another round.
        answer(&mut t, "qa-1", &[], &[]);
        answer(&mut t, ENGINE_REVIEW_ID, &[], &[]);
        assert_eq!(next_step(&t, &s), Step::Rework(ReworkCause::Qa));
    }

    #[test]
    fn a_duplicate_only_merges_into_an_open_finding_and_open_wins() {
        let mut t = in_review(&["qa-1", "qa-review"]);
        answer(
            &mut t,
            "qa-1",
            &[
                (FindingKind::Fix, "a"),
                (FindingKind::Fix, "b"),
                (FindingKind::Fix, "c"),
            ],
            &[],
        );
        answer(&mut t, "qa-review", &[], &[]);
        apply_rework(&mut t, ReworkCause::Qa, &settings()).unwrap();
        finish_rework(&mut t, "c2");
        answer(
            &mut t,
            "qa-1",
            &[],
            &[
                ("F-3", RulingStatus::Closed, None),
                ("F-1", RulingStatus::Duplicate, Some("F-2")),
            ],
        );
        let status = |t: &Task, id: &str| t.finding(id).unwrap().status;
        // Circular (F-1 is a duplicate of F-2) and into a closed one: both refused.
        let mut refused = t.clone();
        answer(
            &mut refused,
            "qa-review",
            &[],
            &[
                ("F-2", RulingStatus::Duplicate, Some("F-1")),
                ("F-2", RulingStatus::Duplicate, Some("F-3")),
            ],
        );
        assert_eq!(status(&refused, "F-2"), FindingStatus::Open);
        assert_eq!(status(&refused, "F-1"), FindingStatus::Duplicate);
        refused.validate().unwrap();
        // Another reviewer's "open" wins over qa-1's duplicate, whatever order the answer gives;
        // F-2 may then go with the reopened F-1, but not into the closed F-3.
        answer(
            &mut t,
            "qa-review",
            &[],
            &[
                ("F-2", RulingStatus::Duplicate, Some("F-3")),
                ("F-1", RulingStatus::Open, None),
            ],
        );
        assert_eq!(
            status(&t, "F-1"),
            FindingStatus::Open,
            "open wins over a duplicate"
        );
        assert!(t.finding("F-1").unwrap().duplicate_of.is_none());
        assert_eq!(status(&t, "F-2"), FindingStatus::Open);
        assert_eq!(status(&t, "F-3"), FindingStatus::Closed);
        t.validate().unwrap();
    }

    #[test]
    fn a_replan_without_findings_clears_the_old_ones() {
        let mut t = in_review(&["qa-1"]);
        t.planning.previous_findings = vec![];
        answer(&mut t, "qa-1", &[(FindingKind::Fix, "a")], &[]);
        t.planning.plan = Some("# P".into());
        apply_move(&mut t, Phase::Planning, Mover::User).unwrap();
        assert_eq!(t.planning.previous_findings.len(), 1);
        // Planned again, reviewed clean, replanned for another reason: nothing old is carried.
        t.phase = Phase::AiReview;
        t.review = Default::default();
        apply_move(&mut t, Phase::Planning, Mover::User).unwrap();
        assert!(t.planning.previous_findings.is_empty());
    }

    #[test]
    fn a_run_stopped_before_its_result_is_not_a_run_without_a_cost() {
        let mut u = crate::task::Usage::default();
        u.add(Some(0.5), true);
        u.add(None, true);
        u.add(None, false);
        u.add(Some(0.25), false);
        assert_eq!((u.runs, u.runs_without_cost), (3, 1));
        assert!((u.cost_usd - 0.75).abs() < 1e-9);
    }

    #[test]
    fn refused_calls_are_counted_once_each_and_capped_per_reviewer_and_round() {
        let mut r = crate::task::Review::default();
        let calls: Vec<String> = (0..12).map(|i| format!("node t{i}.js")).collect();
        r.keep_denials(1, "qa-1", calls.iter().map(|c| ("Bash", c.as_str())));
        // The same call again only counts.
        r.keep_denials(1, "qa-1", [("Bash", "node t0.js"), ("Bash", "node t0.js")]);
        let qa1: Vec<_> = r.denials.iter().filter(|d| d.subtask == "qa-1").collect();
        assert_eq!(qa1.len(), crate::task::DENIALS_PER_ROUND);
        assert_eq!(qa1[0].times, 3);
        // Another reviewer, and another round, have room of their own.
        r.keep_denials(1, "qa-review", [("Bash", "node e2e/run.js")]);
        r.keep_denials(2, "qa-1", [("Bash", "node t0.js")]);
        assert!(r.denials.iter().any(|d| d.subtask == "qa-review"));
        assert!(r.denials.iter().any(|d| d.round == 2 && d.times == 1));
    }

    #[test]
    fn a_session_counts_what_each_run_added_never_less_than_nothing() {
        let mut u = crate::task::TaskUsage::default();
        assert!(
            (u.session_cost("s1", 1.0) - 1.0).abs() < 1e-9,
            "a new session from 0"
        );
        assert!((u.session_cost("s1", 1.5) - 0.5).abs() < 1e-9);
        // A run that ended at a limit reports 0: it adds nothing and keeps the last total.
        assert_eq!(u.session_cost("s1", 0.0), 0.0);
        assert!((u.session_cost("s1", 1.75) - 0.25).abs() < 1e-9);
        assert!((u.session_cost("s2", 0.3) - 0.3).abs() < 1e-9);
        u.keep_sessions(&["s2"]);
        assert_eq!(u.sessions.keys().collect::<Vec<_>>(), ["s2"]);
    }

    #[test]
    fn a_check_out_of_time_goes_to_the_user_and_runs_again_without_rework() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        let mut slow = checks(false, "c1");
        slow.get_mut(ROOT_REPO).unwrap().timed_out = true;
        t.review.checks = slow;
        assert_eq!(
            next_step(&t, &s),
            Step::Decide(DecisionReason::ChecksTimedOut)
        );
        apply_decide(&mut t, DecisionReason::ChecksTimedOut).unwrap();
        assert_eq!(apply_decision_round(&mut t, &[], "", &s).unwrap(), None);
        assert_eq!(t.phase, Phase::AiReview, "no rework round");
        assert_eq!(next_step(&t, &s), Step::RunChecks, "the checks run again");
        t.validate().unwrap();
    }

    #[test]
    fn a_check_that_cannot_run_goes_to_the_user_and_runs_again_without_rework() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        let mut missing = checks(false, "c1");
        missing.get_mut(ROOT_REPO).unwrap().cannot_run = true;
        t.review.checks = missing;
        assert_eq!(
            next_step(&t, &s),
            Step::Decide(DecisionReason::ChecksCannotRun),
            "no rework round for a missing program"
        );
        apply_decide(&mut t, DecisionReason::ChecksCannotRun).unwrap();
        assert_eq!(apply_decision_round(&mut t, &[], "", &s).unwrap(), None);
        assert_eq!(t.phase, Phase::AiReview, "no rework round");
        assert_eq!(next_step(&t, &s), Step::RunChecks, "the checks run again");
        t.validate().unwrap();
        // They still cannot run: the program may be one the change should add, so development
        // gets the round instead of the same question again.
        let mut again = checks(false, "c1");
        again.get_mut(ROOT_REPO).unwrap().cannot_run = true;
        t.review.checks = again;
        assert_eq!(next_step(&t, &s), Step::Rework(ReworkCause::Checks));
        apply_rework(&mut t, ReworkCause::Checks, &s).unwrap();
        assert!(!t.review.checks_rerun, "a round ends the one rerun");
    }

    #[test]
    fn checks_that_still_cannot_run_reach_development_even_when_the_rounds_are_used_up() {
        let s = settings();
        for (granted, used) in [(true, 0), (false, 5)] {
            let mut t = in_review(&["qa-1"]);
            t.review.granted = granted;
            t.review.rework_count = used;
            let missing = || {
                let mut c = checks(false, "c1");
                c.get_mut(ROOT_REPO).unwrap().cannot_run = true;
                c
            };
            t.review.checks = missing();
            assert_eq!(
                next_step(&t, &s),
                Step::Decide(DecisionReason::ChecksCannotRun)
            );
            apply_decide(&mut t, DecisionReason::ChecksCannotRun).unwrap();
            // The first click runs the checks again, with no rework.
            assert_eq!(apply_decision_round(&mut t, &[], "", &s).unwrap(), None);
            assert!(t.review.checks_rerun);
            // Still cannot run: development gets the next round, straight away while rounds
            // are left (deciding used up the grant), or at the user's next "one more round" once
            // the limit is reached; never "run the checks again" a second time.
            t.review.checks = missing();
            let rework = match next_step(&t, &s) {
                Step::Rework(ReworkCause::Checks) => {
                    Some(apply_rework(&mut t, ReworkCause::Checks, &s).unwrap())
                }
                Step::Decide(reason) => {
                    assert_eq!(reason, DecisionReason::Limit, "granted {granted}");
                    apply_decide(&mut t, reason).unwrap();
                    apply_decision_round(&mut t, &[], "", &s).unwrap()
                }
                other => panic!("{other:?}"),
            };
            assert!(rework.is_some(), "granted {granted}, used {used}");
            assert_eq!(t.phase, Phase::InProgress);
            assert!(!t.review.checks_rerun);
            t.validate().unwrap();
        }
    }

    #[test]
    fn checks_failing_the_same_way_after_their_rework_stop_for_the_user() {
        let s = settings();
        let mut t = in_review(&["qa-1"]);
        t.review.checks = checks(false, "c1");
        assert_eq!(next_step(&t, &s), Step::Rework(ReworkCause::Checks));
        apply_rework(&mut t, ReworkCause::Checks, &s).unwrap();
        let remembered = t.review.checks_failure.clone();
        assert!(remembered.is_some());
        // The rework ran; the checks fail again, word for word but for a timing.
        let mut t2 = in_review(&["qa-1"]);
        t2.review.checks = checks(false, "c1");
        t2.review.checks.get_mut(ROOT_REPO).unwrap().details = Some("error at x".into());
        t2.review.checks_failure = remembered.clone();
        t2.review.rework_count = 1;
        assert_eq!(
            next_step(&t2, &s),
            Step::Decide(DecisionReason::ChecksStuck)
        );
        // Timings do not make it a different failure.
        let mut c = t2.clone();
        c.review.checks.get_mut(ROOT_REPO).unwrap().details = Some("error at x".into());
        c.review.checks.get_mut(ROOT_REPO).unwrap().summary = "✗ build".into();
        assert_eq!(c.checks_fingerprint(), remembered);
        let mut timed = c.clone();
        timed.review.checks.get_mut(ROOT_REPO).unwrap().details =
            Some("error at x (took 12.5 s)".into());
        let mut base_timed = c.clone();
        base_timed.review.checks.get_mut(ROOT_REPO).unwrap().details =
            Some("error at x (took 3.1 s)".into());
        assert_eq!(timed.checks_fingerprint(), base_timed.checks_fingerprint());
        // A different failure is progress: another round.
        t2.review.checks.get_mut(ROOT_REPO).unwrap().details = Some("error at y".into());
        assert_eq!(next_step(&t2, &s), Step::Rework(ReworkCause::Checks));
        // The user's one more round is not stopped by the old fingerprint.
        t2.review.checks.get_mut(ROOT_REPO).unwrap().details = Some("error at x".into());
        apply_decide(&mut t2, DecisionReason::ChecksStuck).unwrap();
        assert!(
            apply_decision_round(&mut t2, &[], "", &s)
                .unwrap()
                .is_some()
        );
        assert_eq!(t2.review.checks_failure, None);
        t2.validate().unwrap();
    }

    #[test]
    fn attention_names_what_the_task_waits_for() {
        use crate::task::Attention;
        let mut t = base();
        assert_eq!(t.attention(), None);
        t.require_plan_approval = true;
        t.planning.stage = PlanningStage::Discussing;
        assert_eq!(t.attention(), Some(Attention::Reply));
        t.planning.discussion.pending = Some("x".into());
        assert_eq!(t.attention(), None, "a turn is due");
        t.planning.discussion.pending = None;
        t.planning.stage = PlanningStage::PlanReady;
        assert_eq!(t.attention(), Some(Attention::PlanApproval));
        t.run = Some(Run::new(RunKind::Plan, RunState::Running, None));
        assert_eq!(t.attention(), None, "an agent works");
        t.planning.diagram_fix = vec![crate::task::DiagramError {
            index: 0,
            error: "e".into(),
        }];
        assert_eq!(
            t.attention(),
            Some(Attention::PlanApproval),
            "a diagram fix leaves the plan waiting for approval"
        );
        t.planning.diagram_fix.clear();
        t.run = None;
        let mut r = in_review(&["qa-1"]);
        apply_decide(&mut r, DecisionReason::Limit).unwrap();
        assert_eq!(r.attention(), Some(Attention::Decision));
        r.phase = Phase::HumanReview;
        r.review.decision = None;
        assert_eq!(r.attention(), Some(Attention::HumanReview));
    }
}
