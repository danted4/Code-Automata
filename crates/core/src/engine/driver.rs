//! Executing a task's steps, one at a time.
//!
//! Each turn of the loop reads the task file, asks [`next_step`] what to do, does it, and writes
//! the result in one store update (for agent steps, the result and clearing the run happen
//! together). The loop stops when the task waits for the user, finishes, fails, or is halted.
//!
//! A run record exists only while a step is in progress or halted: `running` while it works,
//! `paused` / `interrupted` / `failed` when it stops early, `rate_limited` while its CLI's usage
//! limit lasts, and gone once its result is written.

use std::sync::Arc;

use serde_json::Value;

use super::limits::{self, Limit, LimitScope, now_secs};
use super::output::{
    AgentOutput, DevOut, PlanOut, QaOut, SubtaskKindOut, SubtasksOut, TriageOut, TriageVerdict,
    TurnOut, read_output,
};
use super::reconcile::process_started;
use super::runlog::{RunLogLine, RunLogWriter};
use super::settings::Settings;
use super::step::{
    AgentStep, Step, apply_decide, apply_dev_answers, apply_finish_review, apply_qa_answer,
    apply_rework, next_step,
};
use super::{Control, EngineEvent, Halt, Inner, RepoWorktree, checks, prompts, skills};
use crate::agent::{self, Access, AgentEvent, Outcome, OutcomeKind, RunRequest};
use crate::error::{CoreError, Result};
use crate::git::{self, Worktrees};
use crate::task::{
    ENGINE_REVIEW_ID, Phase, PlanningStage, Run, RunKind, RunState, Subtask, SubtaskKind,
    SubtaskStatus, Task,
};
use crate::transitions::{Mover, apply_move};
use crate::util::{ROOT_REPO, now_ms};

/// Diff shown to a resumed agent.
const DIFF_LIMIT: usize = 64 * 1024;

/// The agent of the task's current run's phase (a run without a record yet counts as dev).
fn run_agent_config(task: &Task) -> &crate::task::AgentConfig {
    task.agents
        .for_kind(task.run.as_ref().map_or(RunKind::Dev, |r| r.kind))
}

pub(crate) async fn drive(inner: Arc<Inner>, id: &str, control: &Control) {
    loop {
        // Copied out: the channel's read guard must not be held across an await.
        if let Some(halt) = control.halt_requested() {
            halt_queued_run(&inner, id, halt).await;
            break;
        }
        let task = match inner.store.load(id).await {
            Ok(Some(t)) => t,
            _ => break,
        };
        let settings = inner.settings();
        let step = match &task.run {
            // A resumed dev subtask: continue it, whatever next_step would pick.
            Some(r) if r.state == RunState::Queued && r.kind == RunKind::Dev => {
                match &r.subtask_id {
                    Some(sub) => Step::Agent(AgentStep::Dev(sub.clone())),
                    None => break,
                }
            }
            _ => next_step(&task, &settings),
        };
        let result = match step {
            Step::Wait(_) | Step::Halted => break,
            Step::CreateWorktree => create_worktree(&inner, id).await,
            Step::AutoApprove => inner
                .update(id, |t| {
                    t.planning.stage = PlanningStage::Approved;
                    Ok(())
                })
                .await
                .map(drop),
            Step::Move(phase) => inner
                .update(id, |t| apply_move(t, phase, Mover::Engine))
                .await
                .map(drop),
            Step::RunChecks => match run_checks(&inner, id, &settings, control).await {
                Ok(true) => Ok(()),
                Ok(false) => break,
                Err(e) => Err(e),
            },
            Step::Rework(cause) => inner
                .update(id, |t| apply_rework(t, cause, &settings).map(drop))
                .await
                .map(drop),
            Step::Decide(reason) => inner
                .update(id, |t| apply_decide(t, reason))
                .await
                .map(drop),
            Step::FinishReview => inner.update(id, apply_finish_review).await.map(drop),
            Step::Agent(step) => match run_agent(&inner, id, &task, step, &settings, control).await
            {
                Ok(true) => Ok(()),
                Ok(false) => break,
                Err(e) => Err(e),
            },
        };
        if let Err(e) = result {
            record_failure(&inner, id, &e.to_string()).await;
            break;
        }
    }
}

/// A halt that arrives while a resumed run is still queued.
async fn halt_queued_run(inner: &Inner, id: &str, halt: Halt) {
    let _ = inner
        .update(id, |t| {
            if let Some(run) = t.run.as_mut()
                && run.state.is_active()
            {
                run.state = halted_state(halt);
            }
            Ok(())
        })
        .await;
}

fn halted_state(halt: Halt) -> RunState {
    match halt {
        Halt::Pause => RunState::Paused,
        Halt::Shutdown => RunState::Interrupted,
    }
}

/// Make a failure visible: the current run (or a new one fitting the phase) becomes `failed`.
/// When no run can hold it, an `EngineEvent::Error` carries it instead.
pub(crate) async fn record_failure(inner: &Inner, id: &str, error: &str) {
    let mut recorded = false;
    let written = inner
        .update(id, |t| {
            recorded = mark_failed(t, error);
            Ok(())
        })
        .await;
    // Shown some other way when the task file could not take it (an update it refuses).
    if written.is_err() || !recorded {
        inner.emit(EngineEvent::Error {
            task_id: id.to_string(),
            message: error.to_string(),
        });
    }
}

/// The task's run (or a new one fitting its phase) becomes `failed` with `error`. Whether there
/// was a place to record it.
fn mark_failed(t: &mut Task, error: &str) -> bool {
    if let Some(run) = t.run.as_mut() {
        run.state = RunState::Failed;
        run.error = Some(error.to_string());
        // A failed run waits for nothing (a rate-limited one's reset would make the file invalid).
        run.resets_at = None;
        run.reset_estimated = false;
        run.limit_scope = None;
        run.updated_at = now_ms();
        return true;
    }
    let (kind, subtask) = match t.phase {
        Phase::Planning => (RunKind::Plan, None),
        Phase::InProgress => (
            RunKind::Dev,
            t.subtasks_of(SubtaskKind::Dev)
                .find(|s| s.status == SubtaskStatus::Pending)
                .map(|s| s.id.clone()),
        ),
        Phase::AiReview => (RunKind::Checks, None),
        Phase::HumanReview | Phase::Done => return false,
    };
    if kind == RunKind::Dev && subtask.is_none() {
        return false; // no valid place to record it; the task stays where it is
    }
    let mut run = Run::new(kind, RunState::Failed, subtask);
    run.error = Some(error.to_string());
    t.run = Some(run);
    true
}

/// Create a worktree in every repository of the project and record each base commit, in one
/// update. A worktree a previous attempt created but never recorded is kept (its base recovered
/// from the branch). If one repository fails, the worktrees made by this attempt are removed again
/// and the step fails naming that repository.
async fn create_worktree(inner: &Inner, id: &str) -> Result<()> {
    let mut bases = std::collections::BTreeMap::new();
    let mut created: Vec<Worktrees> = Vec::new();
    // The repositories as they are now (a workspace may have gained one since it was opened),
    // checked by the same rules as opening it.
    let current = crate::project::ProjectDir::open(inner.project.root()).await?;
    let repos: Vec<String> = current.repos().iter().map(|r| r.name.clone()).collect();
    for repo in repos {
        let worktrees = inner.repo_worktrees(&repo)?;
        let result = async {
            let path = worktrees.path_for(id)?;
            if git::is_task_worktree(&path, id).await {
                // Created by a previous attempt that died before recording it.
                git::fork_point(worktrees.main_checkout(), &Worktrees::branch_for(id)).await
            } else {
                let info = worktrees.create(id).await?;
                created.push(worktrees.clone());
                info.base_commit.ok_or_else(|| {
                    CoreError::Invalid("worktree created without a base commit".into())
                })
            }
        }
        .await;
        match result {
            Ok(base) => {
                bases.insert(repo, base);
            }
            Err(e) => {
                for w in created {
                    let opts = git::DeleteOptions {
                        force: true,
                        delete_branch: true,
                        ..git::DeleteOptions::default()
                    };
                    if let Err(undo) = w.delete(id, opts).await {
                        log::warn!(
                            "task {id}: could not remove the worktree in {}: {undo}",
                            w.repo()
                        );
                    }
                }
                return Err(if inner.project.is_workspace() {
                    CoreError::Invalid(format!("the worktree in {repo}/ could not be created: {e}"))
                } else {
                    e
                });
            }
        }
    }
    inner
        .update(id, |t| {
            t.base_commits = bases;
            Ok(())
        })
        .await
        .map(drop)
}

/// `Ok(false)` when a halt stopped the checks (the run is marked paused or interrupted).
async fn run_checks(
    inner: &Inner,
    id: &str,
    settings: &Settings,
    control: &Control,
) -> Result<bool> {
    let task = inner
        .store
        .load(id)
        .await?
        .ok_or_else(|| CoreError::TaskNotFound(id.to_string()))?;
    // Checks are recorded against each repository's last dev checkpoint, which next_step compares
    // with. If HEAD is somewhere else (a hand-made commit in the worktree), say so once instead of
    // re-running checks that could never count as current.
    let mut plan = Vec::new();
    for repo in task.repos_to_check() {
        let wt = inner.repo_worktrees(repo)?.path_for(id)?;
        let expected = task
            .last_dev_checkpoint(repo)
            .ok_or_else(|| CoreError::Invalid("the task has no checkpoint to check".into()))?
            .to_string();
        let head = git::head(&wt).await?;
        if head != expected {
            let place = if repo == ROOT_REPO {
                "the worktree".to_string()
            } else {
                format!("the worktree of {repo}/")
            };
            return Err(CoreError::Invalid(format!(
                "{place} is at {head}, not at the last checkpoint {expected}; commits made by hand \
                 in a task worktree are not supported. Reset the worktree to the checkpoint or \
                 replan."
            )));
        }
        let commands = checks::commands_for(&inner.project, settings, repo, &wt).await;
        plan.push((repo.to_string(), wt, expected, commands));
    }
    let mut run = Run::new(RunKind::Checks, RunState::Running, None);
    run.boot_id = Some(inner.boot_id.clone());
    let run_id = run.id.clone();
    inner
        .update(id, |t| {
            t.run = Some(run);
            Ok(())
        })
        .await?;
    let mut results = std::collections::BTreeMap::new();
    for (repo, wt, expected, commands) in plan {
        // The Node version the repository asks for, first on the checks' PATH when installed.
        let pin = super::node_pin::resolve(&inner.bins, &wt);
        let pinned_path = pin
            .as_ref()
            .and_then(super::node_pin::Resolved::bin)
            .map(|bin| super::node_pin::path_with(bin, inner.bins.path_var()));
        let path_var = pinned_path.as_deref().or(inner.bins.path_var());
        // A halt drops the running check, whose guard kills its process group.
        let runs = tokio::select! {
            runs = checks::run_all(
                &wt,
                &commands.commands,
                path_var,
                settings.timeouts.check(),
            ) => runs,
            () = control.halted() => {
                git::discard_to(&wt, &expected).await?;
                let state = control.halt_requested().map_or(RunState::Interrupted, halted_state);
                inner
                    .update(id, |t| {
                        if let Some(r) = t.run.as_mut()
                            && r.id == run_id
                        {
                            r.state = state;
                        }
                        Ok(())
                    })
                    .await?;
                return Ok(false);
            }
        };
        // Checks must not leave files that a later checkpoint would commit (ignored build output
        // stays).
        git::discard_to(&wt, &expected).await?;
        let mut runs = runs;
        if let Some(pin) = &pin {
            // Which node ran, so a failure shows it (and development sees it in a rework).
            for r in &mut runs {
                r.output = format!("{}\n{}", pin.note(), r.output);
            }
        }
        results.insert(repo, checks::summarize(&runs, &expected));
    }
    inner
        .update(id, |t| {
            // Passing checks end the "same failure again" watch.
            if results.values().all(|c| c.passed) {
                t.review.checks_failure = None;
                t.review.checks_rerun = false;
            }
            t.review.checks = results;
            t.run = None;
            Ok(())
        })
        .await?;
    Ok(true)
}

/// What one agent attempt produced.
enum Attempt<T> {
    Answer(T),
    /// The run was halted or failed; its state is already written.
    Stopped,
}

struct Ctx<'a> {
    inner: &'a Inner,
    id: &'a str,
    run_id: String,
    settings: &'a Settings,
    control: &'a Control,
    access: Access,
    /// Store the agent's session id on the run (false for side runs such as triage, whose
    /// conversation must never be resumed as the dev subtask's).
    record_session: bool,
    /// Names this context's run logs: `run` for the step itself, `triage` for the check before a
    /// resume. A repair turn adds `-repair`. Side runs share the step's run id, so the label is
    /// what keeps their logs apart.
    log_label: &'static str,
    /// Files removed from a workspace task's folder after this context's runs (outside every
    /// repository), for the dev subtask's handoff note.
    removed: std::sync::Mutex<Vec<String>>,
    /// The agent the step runs (the phase's).
    agent: crate::task::AgentConfig,
}

impl Ctx<'_> {
    fn take_removed(&self) -> Vec<String> {
        std::mem::take(&mut *self.removed.lock().unwrap_or_else(|p| p.into_inner()))
    }
}

/// Run one agent step to its written result. `Ok(false)` means the task stopped (halted or
/// failed) and the driver should stop too.
async fn run_agent(
    inner: &Inner,
    id: &str,
    task: &Task,
    step: AgentStep,
    settings: &Settings,
    control: &Control,
) -> Result<bool> {
    let (kind, subtask_id, access) = match &step {
        AgentStep::Turn | AgentStep::Plan | AgentStep::FixDiagrams => {
            (RunKind::Plan, None, Access::ReadOnly)
        }
        AgentStep::Subtasks => (RunKind::SubtaskGen, None, Access::ReadOnly),
        AgentStep::Dev(s) => (RunKind::Dev, Some(s.clone()), Access::Full),
        AgentStep::Qa(s) => (RunKind::Qa, Some(s.clone()), Access::Review),
    };
    let resuming = task.run.as_ref().is_some_and(|r| {
        r.state == RunState::Queued && r.kind == kind && r.subtask_id == subtask_id
    });
    let mut run = match (&task.run, resuming) {
        (Some(r), true) => r.clone(),
        _ => Run::new(kind, RunState::Running, subtask_id.clone()),
    };
    run.state = RunState::Running;
    run.boot_id = Some(inner.boot_id.clone());
    run.pid = None;
    run.process_started = None;
    run.error = None;
    run.resets_at = None;
    run.reset_estimated = false;
    run.limit_scope = None;
    run.updated_at = now_ms();
    // A session is only resumed by the provider that created it (the phase's agent may have been
    // changed while the run was halted).
    let agent = task.agents.for_kind(kind).clone();
    let provider = agent.provider;
    let session = run
        .session_id
        .clone()
        .filter(|_| run.provider.is_none_or(|p| p == provider));
    if session.is_none() {
        run.session_id = None;
    }
    run.provider = Some(provider);
    if kind == RunKind::Dev && !resuming {
        // Where this run's work starts in each repository (see `Run::heads`).
        run.heads.clear();
        for w in inner.task_worktrees(task)? {
            run.heads.insert(w.repo, git::head(&w.path).await?);
        }
    }
    // The CLI is known to be rate-limited: wait for its reset without starting anything (not even
    // a triage), instead of every task on it failing in turn.
    if let Some((limit, scope)) = inner.limits.holding(&agent, now_secs()) {
        mark_rate_limited(&mut run, limit, scope, &limit_message(provider, None));
        inner
            .update(id, |t| {
                t.run = Some(run);
                Ok(())
            })
            .await?;
        return Ok(false);
    }
    let ctx = Ctx {
        inner,
        id,
        run_id: run.id.clone(),
        settings,
        control,
        access,
        record_session: true,
        log_label: "run",
        removed: std::sync::Mutex::new(Vec::new()),
        agent,
    };
    // Written only if the agents and the run are still what this step was decided from: an edit
    // (or a pause) that landed since is read by the next pass of the driver instead, so a run never
    // mixes the agent it records with another it starts.
    let mut changed = false;
    let task = inner
        .update(id, |t| {
            if t.agents != task.agents || t.run != task.run {
                changed = true;
                return Ok(());
            }
            t.run = Some(run);
            Ok(())
        })
        .await?;
    if changed {
        return Ok(true);
    }
    let sub = subtask_id.as_ref().and_then(|s| task.subtask(s)).cloned();
    let worktrees = inner.task_worktrees(&task)?;
    let layout = layout_for(inner, &worktrees).await;
    let memory = if settings.use_project_memory {
        // A memory that cannot be read is left out, never a failed step.
        let text = super::memory::read(&inner.project)
            .await
            .unwrap_or_default();
        Some(super::memory::for_prompt(&text).0)
    } else {
        None
    };
    let pctx = prompts::PromptContext {
        layout: layout.as_ref(),
        memory: memory.as_deref(),
        provider: Some(provider),
    };
    let layout = &pctx;

    match step {
        AgentStep::Turn => {
            let session = planning_session(&task, provider);
            // A fresh session gets the last turns from the transcript (also the fallback when the
            // stored session cannot be resumed).
            let recent = {
                let dir = inner.store.task_dir(id)?;
                let mut entries = super::discussion::read(&dir).await.unwrap_or_default();
                // The reply this turn answers is in the prompt already: not twice.
                let d = &task.planning.discussion;
                if let Some(p) = d.pending.as_deref()
                    && entries.last().is_some_and(|e| e.text.trim() == p.trim())
                {
                    entries.pop();
                }
                super::discussion::recent_text(&entries, 12)
            };
            let fresh = prompts::turn(&task, settings, false, &recent, layout);
            let (prompt, fallback) = match &session {
                Some(_) => (
                    prompts::turn(&task, settings, true, "", layout),
                    Some(fresh),
                ),
                None => (fresh, None),
            };
            let check = |v: &TurnOut| super::step::check_turn(&task, v);
            let resumed = session.is_some();
            let Attempt::Answer(out) =
                attempt_planning::<TurnOut>(&ctx, &task, prompt, session, fallback, &check).await?
            else {
                if resumed {
                    forget_failed_session(inner, id).await;
                }
                return Ok(false);
            };
            let dir = inner.store.task_dir(id)?;
            let entry = super::discussion::DiscussionEntry {
                at: now_ms(),
                by: super::discussion::Speaker::Agent,
                kind: Some(out.kind),
                text: out.message.trim().to_string(),
                question: out.question.as_ref().map(|q| crate::task::TurnQuestion {
                    text: q.text.trim().to_string(),
                    options: q.options.clone(),
                    recommendation: q.recommendation.trim().to_string(),
                    why: q.why.trim().to_string(),
                    node: q.node.clone(),
                }),
            };
            // Written once the turn is recorded (a refused write reruns the turn, which must not
            // leave it twice), then the task is touched so the page reads it.
            let done = finish_then(
                &ctx,
                |t| {
                    // The run's session (recorded as the agent started) is the one to resume.
                    let session = t
                        .run
                        .as_ref()
                        .and_then(|r| r.session_id.clone())
                        .map(|id| crate::task::DiscussionSession { id, provider });
                    super::step::apply_turn(t, out, session)
                },
                || async move {
                    if let Err(e) = super::discussion::append(&dir, &entry).await {
                        log::warn!("task {id}: could not write the discussion: {e}");
                    }
                    // A change event after the entry exists, so the page reads it.
                    let _ = inner.update(id, |_| Ok(())).await;
                },
            )
            .await?;
            Ok(done)
        }
        AgentStep::Plan => {
            let revising = task.planning.revision.is_some();
            // The planning session goes on into the plan, so the agent that asked the questions
            // writes it with what it found. A fresh one gets the conversation instead.
            let session = planning_session(&task, provider);
            let resumed = session.is_some();
            let discussion = {
                let dir = inner.store.task_dir(id)?;
                let entries = super::discussion::read(&dir).await.unwrap_or_default();
                super::discussion::recent_text(&entries, 40)
            };
            let prompt_with = |discussion: &str| match &task.planning.revision {
                Some(feedback) => prompts::plan_revision(&task, feedback, discussion, layout),
                None => prompts::plan(&task, settings, discussion, layout),
            };
            // Resumed, the session holds the conversation; the fresh fallback gets it written out.
            let (prompt, fallback) = if resumed {
                (prompt_with(""), Some(prompt_with(&discussion)))
            } else {
                (prompt_with(&discussion), None)
            };
            // Missed decisions go back to the discussion once, and never from a revision.
            let send_back = !revising && prompts::may_send_back(&task);
            let check =
                |p: &PlanOut| {
                    if !p.missed.is_empty() && !send_back {
                        Err("write the plan now; list what is still open under `## Open questions` \
                         and leave `missed` empty"
                        .to_string())
                    } else {
                        Ok(())
                    }
                };
            let Attempt::Answer(p) =
                attempt_planning::<PlanOut>(&ctx, &task, prompt, session, fallback, &check).await?
            else {
                if resumed {
                    forget_failed_session(inner, id).await;
                }
                return Ok(false);
            };
            if send_back && !p.missed.is_empty() {
                // In the transcript before the update that shows the page the open decisions.
                let dir = inner.store.task_dir(id)?;
                let entry = super::discussion::DiscussionEntry {
                    at: now_ms(),
                    by: super::discussion::Speaker::Engine,
                    kind: None,
                    text: super::step::missed_note(&task, &p.missed),
                    question: None,
                };
                if let Err(e) = super::discussion::append(&dir, &entry).await {
                    log::warn!("task {id}: could not write the discussion: {e}");
                }
                let missed = p.missed.clone();
                return finish(&ctx, |t| {
                    keep_planning_session(t, provider);
                    super::step::apply_missed(t, &missed).map(drop)
                })
                .await;
            }
            // A repaired answer that still sent decisions back without a plan cannot be used.
            if let Err(e) = super::output::check_plan_text(&p.plan) {
                fail_run(&ctx, &format!("the agent's answer could not be used: {e}")).await?;
                return Ok(false);
            }
            finish(&ctx, |t| {
                keep_planning_session(t, provider);
                t.planning.set_plan(p.plan);
                t.planning.revision = None;
                t.planning.stage = PlanningStage::PlanReady;
                // A reply no turn answered went into this plan's prompt.
                t.planning.discussion.pending = None;
                t.planning.discussion.pending_from_engine = false;
                Ok(())
            })
            .await
        }
        AgentStep::FixDiagrams => {
            let prompt = prompts::fix_diagrams(&task, layout);
            // What this run fixes: these blocks of this plan text.
            let original = task.planning.plan.clone();
            let asked: Vec<u32> = task.planning.diagram_fix.iter().map(|d| d.index).collect();
            let Attempt::Answer(out) =
                attempt::<super::output::DiagramsOut>(&ctx, &task, prompt, None).await?
            else {
                // A fix that failed, or found its CLI logged out, leaves the diagram as code; the
                // plan stays reviewable (and the card keeps offering it).
                let _ = inner
                    .update(id, |t| {
                        if t.run.as_ref().is_some_and(|r| {
                            matches!(r.state, RunState::Failed | RunState::LoggedOut)
                        }) {
                            t.run = None;
                            t.planning.diagram_fix.clear();
                        }
                        Ok(())
                    })
                    .await;
                return Ok(false);
            };
            finish(&ctx, |t| {
                // Dropped when the user acted meanwhile (approved, asked for changes, edited the
                // plan): its blocks are of a plan that is no longer there. Fixes reported since
                // (for an edited plan) stay queued for the next run.
                if t.planning.stage != PlanningStage::PlanReady
                    || t.planning.plan != original
                    || t.planning.diagram_fix.is_empty()
                {
                    return Ok(());
                }
                let fixes: Vec<(u32, String)> = out
                    .diagrams
                    .into_iter()
                    .filter(|d| asked.contains(&d.index))
                    .map(|d| (d.index, d.code))
                    .collect();
                if let Some(plan) = &t.planning.plan {
                    t.planning.plan = Some(super::diagrams::splice(plan, &fixes));
                }
                t.planning.diagram_fix.retain(|d| !asked.contains(&d.index));
                Ok(())
            })
            .await
        }
        AgentStep::Subtasks => {
            let prompt = prompts::subtasks(&task, settings, layout);
            let session = planning_session(&task, provider);
            let resumed = session.is_some();
            let fallback = resumed.then(|| prompt.clone());
            let Attempt::Answer(s) = attempt_planning::<SubtasksOut>(
                &ctx,
                &task,
                prompt,
                session,
                fallback,
                &|_: &SubtasksOut| Ok(()),
            )
            .await?
            else {
                if resumed {
                    forget_failed_session(inner, id).await;
                }
                return Ok(false);
            };
            finish(&ctx, |t| {
                keep_planning_session(t, provider);
                t.subtasks = s
                    .subtasks
                    .into_iter()
                    .map(|s| {
                        let kind = match s.kind {
                            SubtaskKindOut::Dev => SubtaskKind::Dev,
                            SubtaskKindOut::Qa => SubtaskKind::Qa,
                        };
                        let mut sub = Subtask::new(s.id, kind, s.title, s.detail);
                        sub.progress_label = s.progress_label;
                        // Guidance only: names that are not the task's repositories are dropped.
                        sub.repos = s
                            .repos
                            .iter()
                            .map(|r| crate::util::plain_repo_name(r).to_string())
                            .filter(|r| r != ROOT_REPO && t.base_commits.contains_key(r))
                            .fold(Vec::new(), |mut v, r| {
                                if !v.contains(&r) {
                                    v.push(r);
                                }
                                v
                            });
                        sub
                    })
                    .collect();
                // Review always ends with the engine's own: a cold read of the whole diff against
                // the task description, which does not depend on what the plan thought to check.
                t.subtasks.push(super::step::engine_review());
                // The earlier attempt's findings have served the new plan.
                t.planning.previous_findings.clear();
                Ok(())
            })
            .await
        }
        AgentStep::Qa(sub_id) => {
            let sub = sub.ok_or_else(|| CoreError::Invalid(format!("no subtask {sub_id:?}")))?;
            let prompt = if sub.id == ENGINE_REVIEW_ID {
                prompts::qa_review(&task, settings, layout)
            } else {
                prompts::qa(&task, &sub, layout)
            };
            // Every finding it must rule on gets a ruling: a missing one costs a repair turn (and
            // after it counts as unruled, never as "not fixed").
            let check = |v: &QaOut| super::step::check_rulings(&task, &sub_id, v);
            let Attempt::Answer(v) =
                attempt_checked::<QaOut>(&ctx, &task, prompt, None, &check).await?
            else {
                return Ok(false);
            };
            let learnings = v.learnings.clone();
            let done = finish(&ctx, |t| apply_qa_answer(t, &sub_id, v)).await?;
            remember(&ctx, done, &sub_id, &learnings).await;
            Ok(done)
        }
        AgentStep::Dev(sub_id) => {
            let sub = sub.ok_or_else(|| CoreError::Invalid(format!("no subtask {sub_id:?}")))?;
            let caps = agent::capabilities(provider);
            let (prompt, resume_session) = if resuming {
                // A crash during an earlier triage may have left the work parked, and a crash
                // between two repositories' checkpoint commits may have left one committed: the
                // run's own commits become uncommitted work again. Never anything older than the
                // run (a run from before 3.1 has no heads: nothing is undone).
                let heads = task
                    .run
                    .as_ref()
                    .map(|r| r.heads.clone())
                    .unwrap_or_default();
                for w in &worktrees {
                    git::unpark_changes(&w.path).await?;
                    if let Some(start) = heads.get(&w.repo) {
                        git::uncommit_to(&w.path, start).await?;
                    }
                }
                let diff = repo_diffs(&worktrees).await?;
                if settings.triage_on_resume && !diff.is_empty() {
                    match triage(&ctx, &task, &sub, &diff, layout).await? {
                        None => return Ok(false),
                        Some(TriageVerdict::Done) => {
                            let summary = "Judged complete by triage after an interruption.";
                            return finish_dev(
                                &ctx,
                                &task,
                                &sub,
                                summary,
                                "",
                                Vec::new(),
                                Vec::new(),
                            )
                            .await;
                        }
                        Some(TriageVerdict::Broken) => {
                            for w in &worktrees {
                                git::discard_changes(&w.path).await?;
                            }
                            (prompts::dev(&task, &sub, None, layout), None)
                        }
                        Some(TriageVerdict::Partial) => {
                            let session = session.as_deref();
                            resume_prompt(&task, &sub, &diff, session, caps.resume, layout)
                        }
                    }
                } else {
                    resume_prompt(&task, &sub, &diff, session.as_deref(), caps.resume, layout)
                }
            } else {
                (prompts::dev(&task, &sub, None, layout), None)
            };
            let Attempt::Answer(d) = attempt::<DevOut>(&ctx, &task, prompt, resume_session).await?
            else {
                return Ok(false);
            };
            let done = finish_dev(
                &ctx,
                &task,
                &sub,
                &d.summary,
                &d.handoff,
                d.unverified,
                d.answers,
            )
            .await?;
            remember(&ctx, done, &sub_id, &d.learnings).await;
            Ok(done)
        }
    }
}

/// The planning session to resume: the one the discussion, the plan, its revisions and the
/// subtasks share (`discussion.session`), if this phase's CLI made it and resumes.
fn planning_session(task: &Task, provider: crate::task::Provider) -> Option<String> {
    let caps = agent::capabilities(provider);
    task.planning
        .discussion
        .session
        .as_ref()
        .filter(|s| s.provider == provider && caps.resume)
        .map(|s| s.id.clone())
}

/// Keep the finished planning run's session as the planning session, so the next planning step
/// resumes it (also when there was no discussion).
fn keep_planning_session(t: &mut Task, provider: crate::task::Provider) {
    if let Some(id) = t.run.as_ref().and_then(|r| r.session_id.clone()) {
        t.planning.discussion.session = Some(crate::task::DiscussionSession { id, provider });
    }
}

/// A resumed planning step failed: its session may be expired or unknown, so the next one starts
/// fresh (with the transcript) instead of failing the same way again.
async fn forget_failed_session(inner: &Inner, id: &str) {
    let _ = inner
        .update(id, |t| {
            if t.run.as_ref().is_some_and(|r| r.state == RunState::Failed) {
                t.planning.discussion.session = None;
            }
            Ok(())
        })
        .await;
}

/// Hold a finished step's learnings on the task (written to the project memory when it is done).
/// A memory that cannot be read only loses the duplicate check, never the step.
async fn remember(ctx: &Ctx<'_>, finished: bool, from: &str, learnings: &[String]) {
    if !finished
        || !ctx.settings.use_project_memory
        || learnings.iter().all(|l| l.trim().is_empty())
    {
        return;
    }
    let known = super::memory::read(&ctx.inner.project)
        .await
        .unwrap_or_default();
    if let Err(e) = ctx
        .inner
        .update(ctx.id, |t| {
            t.add_learnings(from, learnings, &known);
            Ok(())
        })
        .await
    {
        log::warn!("task {}: could not keep its learnings: {e}", ctx.id);
    }
}

fn resume_prompt(
    task: &Task,
    sub: &Subtask,
    diff: &prompts::RepoDiffs,
    session: Option<&str>,
    provider_resumes: bool,
    layout: &prompts::PromptContext<'_>,
) -> (String, Option<String>) {
    match session {
        Some(s) if provider_resumes => (prompts::resume_same_session(diff), Some(s.to_string())),
        _ => (prompts::dev(task, sub, Some(diff), layout), None),
    }
}

/// Checkpoint a finished dev subtask and record it, in one update.
async fn finish_dev(
    ctx: &Ctx<'_>,
    task: &Task,
    sub: &Subtask,
    summary: &str,
    handoff: &str,
    unverified: Vec<String>,
    answers: Vec<super::output::DevAnswerOut>,
) -> Result<bool> {
    // Only repositories whose HEAD moves get a checkpoint. All commits are made before the one
    // update that records them; a crash in between is undone on resume (`uncommit_to`).
    let mut checkpoints = std::collections::BTreeMap::new();
    for w in ctx.inner.task_worktrees(task)? {
        let checkpoint =
            git::checkpoint_commit(&w.path, &task.id, &sub.id, &sub.title, summary).await?;
        // A commit the agent made itself moves HEAD too, and counts as the checkpoint.
        if checkpoint.created || task.last_dev_checkpoint(&w.repo) != Some(&checkpoint.commit) {
            checkpoints.insert(w.repo, checkpoint.commit);
        }
    }
    let sub_id = sub.id.clone();
    let mut handoff = handoff.trim().to_string();
    let removed = ctx.take_removed();
    if !removed.is_empty() {
        if !handoff.is_empty() {
            handoff.push_str("\n\n");
        }
        handoff.push_str(&format!(
            "Removed after the run, because they were outside every repository: {}",
            removed.join(", ")
        ));
    }
    finish(ctx, |t| {
        if let Some(s) = t.subtask_mut(&sub_id) {
            s.status = SubtaskStatus::Done;
            s.finished_at = Some(now_ms());
            s.checkpoints = checkpoints;
            s.handoff = (!handoff.is_empty()).then_some(handoff);
            s.unverified = unverified
                .into_iter()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty())
                .collect();
        }
        apply_dev_answers(t, &sub_id, answers);
        Ok(())
    })
    .await
}

/// [`finish`], then `after` once the result is written, before the next step.
async fn finish_then<F, A, Fut>(ctx: &Ctx<'_>, apply: F, after: A) -> Result<bool>
where
    F: FnOnce(&mut Task) -> Result<()>,
    A: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let done = finish(ctx, apply).await?;
    after().await;
    Ok(done)
}

/// Write a step's result and clear its run, together.
async fn finish<F>(ctx: &Ctx<'_>, apply: F) -> Result<bool>
where
    F: FnOnce(&mut Task) -> Result<()>,
{
    let run_id = ctx.run_id.clone();
    ctx.inner
        .update(ctx.id, |t| {
            if t.run.as_ref().map(|r| r.id.as_str()) != Some(run_id.as_str()) {
                return Err(CoreError::Invalid(
                    "the run changed while the agent was working".into(),
                ));
            }
            apply(t)?;
            t.run = None;
            Ok(())
        })
        .await?;
    Ok(true)
}

/// Ask a read-only agent how an interrupted subtask stands. `None` means the triage run itself
/// stopped (its state is written). The partial work is parked in a temporary commit while the
/// agent looks, because review runs discard changes afterwards, and is restored exactly after.
async fn triage(
    ctx: &Ctx<'_>,
    task: &Task,
    sub: &Subtask,
    diff: &prompts::RepoDiffs,
    layout: &prompts::PromptContext<'_>,
) -> Result<Option<TriageVerdict>> {
    let triage_ctx = Ctx {
        inner: ctx.inner,
        id: ctx.id,
        run_id: ctx.run_id.clone(),
        settings: ctx.settings,
        control: ctx.control,
        access: Access::Review,
        record_session: false,
        log_label: "triage",
        removed: std::sync::Mutex::new(Vec::new()),
        agent: ctx.agent.clone(),
    };
    let worktrees = ctx.inner.task_worktrees(task)?;
    for w in &worktrees {
        git::park_changes(&w.path).await?;
    }
    let result = attempt::<TriageOut>(
        &triage_ctx,
        task,
        prompts::triage(task, sub, diff, layout),
        None,
    )
    .await;
    for w in &worktrees {
        git::unpark_changes(&w.path).await?;
    }
    Ok(match result? {
        Attempt::Answer(t) => Some(t.verdict),
        Attempt::Stopped => None,
    })
}

/// Run the agent once (plus one repair turn if its answer cannot be read) and return the answer.
async fn attempt<T: AgentOutput>(
    ctx: &Ctx<'_>,
    task: &Task,
    prompt: String,
    session: Option<String>,
) -> Result<Attempt<T>> {
    attempt_checked(ctx, task, prompt, session, &|_: &T| Ok(())).await
}

/// [`attempt_checked`] for a planning step that resumes the planning session: when the resumed run
/// fails as a lost session does (an error or a crash: the CLI no longer has it, weeks later or
/// after its files were cleaned), the same step runs once more at once in a fresh session with
/// `fallback`, the prompt that carries what the session held. Pauses and limits are not failures
/// and keep the session.
async fn attempt_planning<T: AgentOutput>(
    ctx: &Ctx<'_>,
    task: &Task,
    prompt: String,
    session: Option<String>,
    fallback: Option<String>,
    check: &(dyn Fn(&T) -> std::result::Result<(), String> + Sync),
) -> Result<Attempt<T>> {
    attempt_inner(ctx, task, prompt, session, fallback, check).await
}

/// [`attempt`], with `check` for what the answer's own validation cannot know (it needs the task):
/// an answer that fails it gets the repair turn, and the repaired answer is used even if it still
/// fails it.
async fn attempt_checked<T: AgentOutput>(
    ctx: &Ctx<'_>,
    task: &Task,
    prompt: String,
    session: Option<String>,
    check: &(dyn Fn(&T) -> std::result::Result<(), String> + Sync),
) -> Result<Attempt<T>> {
    attempt_inner(ctx, task, prompt, session, None, check).await
}

async fn attempt_inner<T: AgentOutput>(
    ctx: &Ctx<'_>,
    task: &Task,
    prompt: String,
    session: Option<String>,
    fallback: Option<String>,
    check: &(dyn Fn(&T) -> std::result::Result<(), String> + Sync),
) -> Result<Attempt<T>> {
    let caps = agent::capabilities(run_agent_config(task).provider);
    let schema = caps.structured_output.then(|| {
        if ctx.settings.use_project_memory {
            T::schema()
        } else {
            prompts::without_learnings(T::schema())
        }
    });
    let resumed = session.is_some();
    let mut outcome = execute(ctx, task, prompt, session, schema.clone(), ctx.log_label).await?;
    if resumed
        && ctx.record_session
        && matches!(
            outcome.kind,
            OutcomeKind::AgentError { .. } | OutcomeKind::Crashed { .. }
        )
    {
        // The stored session may be expired or unknown; the next resume starts a fresh one
        // (with the diff) instead of failing the same way again.
        update_run(ctx, |r| r.session_id = None).await?;
        if let Some(fresh) = fallback {
            log::info!(
                "task {}: the resumed session failed; running the step again in a fresh one",
                ctx.id
            );
            outcome = execute(
                ctx,
                task,
                fresh,
                None,
                schema.clone(),
                &format!("{}-fresh", ctx.log_label),
            )
            .await?;
        }
    }
    if !handle_stop(ctx, &outcome).await? {
        return Ok(Attempt::Stopped);
    }
    let error = match read_output::<T>(&outcome) {
        Ok(answer) => match check(&answer) {
            Ok(()) => return Ok(Attempt::Answer(answer)),
            Err(e) => e,
        },
        Err(e) => e,
    };
    // One repair turn, in the same session when the provider resumes.
    let session = outcome.session_id.clone().filter(|_| caps.resume);
    let repaired = execute(
        ctx,
        task,
        prompts::repair::<T>(&error),
        session,
        schema,
        &format!("{}-repair", ctx.log_label),
    )
    .await?;
    if !handle_stop(ctx, &repaired).await? {
        return Ok(Attempt::Stopped);
    }
    match read_output::<T>(&repaired) {
        Ok(answer) => Ok(Attempt::Answer(answer)),
        Err(e) => {
            fail_run(ctx, &format!("the agent's answer could not be used: {e}")).await?;
            Ok(Attempt::Stopped)
        }
    }
}

/// Record how a run that did not complete ended. `Ok(true)` when it completed.
async fn handle_stop(ctx: &Ctx<'_>, outcome: &Outcome) -> Result<bool> {
    let message = match &outcome.kind {
        OutcomeKind::Completed => return Ok(true),
        OutcomeKind::Stopped => {
            let state = ctx
                .control
                .halt_requested()
                .map_or(RunState::Interrupted, halted_state);
            set_run_state(ctx, state, None).await?;
            return Ok(false);
        }
        OutcomeKind::TimedOut => "the agent timed out".to_string(),
        OutcomeKind::AgentError { message } => {
            // A model the login cannot use fails here: say which one ran, so it can be changed.
            match ctx.agent.model.as_deref().filter(|m| !message.contains(*m)) {
                Some(model) => format!(
                    "the agent reported an error: {message} (it ran with model {model}; change the \
                     task's agents if that model is not available to you)"
                ),
                None => format!("the agent reported an error: {message}"),
            }
        }
        OutcomeKind::Crashed { exit_code } => format!(
            "the agent exited without finishing (exit code {})",
            exit_code.map_or("unknown".into(), |c| c.to_string())
        ),
        // A task that runs on an API key from the environment: a refused key is not fixed by
        // logging in, so it fails with the CLI's words, as any other error.
        OutcomeKind::LoggedOut { message }
            if crate::agent::option_bool(&ctx.agent, "useApiKeyFromEnv") =>
        {
            format!("the agent reported an error: {message}")
        }
        OutcomeKind::LoggedOut { message } => {
            // The session is kept for a dev step, which Resume continues; another step starts
            // again. Either way the CLI's own words stay on the run.
            let name = crate::agent::short_label(ctx.agent.provider);
            let message = format!(
                "{name} is logged out: {}",
                message.trim().trim_end_matches('.')
            );
            set_run_state(ctx, RunState::LoggedOut, Some(&message)).await?;
            return Ok(false);
        }
        OutcomeKind::RateLimited {
            resets_at,
            message,
            scope,
        } => {
            let now = now_secs();
            // A reset that just passed (the CLI's clock, a late message) is this one: resume
            // after the grace. Anything older is not a time to trust.
            let limit = match resets_at.filter(|at| *at > now - JUST_PASSED_SECS) {
                Some(until) => Limit {
                    until: until.max(now),
                    estimated: false,
                },
                None => Limit {
                    until: now
                        + i64::try_from(ctx.inner.timing.unknown_reset_wait.as_secs())
                            .unwrap_or(1800),
                    estimated: true,
                },
            };
            let scope = limits::resolve(scope.clone(), &ctx.agent);
            ctx.inner.limits.record(ctx.agent.provider, &scope, limit);
            // Another task may have recorded a later reset meanwhile.
            let limit = match ctx.inner.limits.holding(&ctx.agent, now) {
                Some((held, _)) if scope != LimitScope::Run && held.until > limit.until => held,
                _ => limit,
            };
            let message = limit_message(ctx.agent.provider, Some(message));
            let run_id = ctx.run_id.clone();
            ctx.inner
                .update(ctx.id, |t| {
                    if let Some(run) = t.run.as_mut()
                        && run.id == run_id
                    {
                        mark_rate_limited(run, limit, scope, &message);
                    }
                    Ok(())
                })
                .await?;
            return Ok(false);
        }
    };
    fail_run(ctx, &message).await?;
    Ok(false)
}

/// A reset this recent counts as just passed rather than unknown.
const JUST_PASSED_SECS: i64 = 10 * 60;

/// The run waits for `limit` to reset.
fn mark_rate_limited(run: &mut Run, limit: Limit, scope: LimitScope, message: &str) {
    run.state = RunState::RateLimited;
    run.resets_at = Some(limit.until);
    run.reset_estimated = limit.estimated;
    run.limit_scope = (scope != LimitScope::Account).then_some(scope);
    run.error = Some(message.to_string());
    run.pid = None;
    run.updated_at = now_ms();
}

fn limit_message(provider: crate::task::Provider, cli_said: Option<&str>) -> String {
    let name = crate::agent::provider_label(provider);
    match cli_said.map(str::trim).filter(|m| !m.is_empty()) {
        Some(said) => format!("{name} hit its usage limit: {said}"),
        None => format!("{name} is at its usage limit; waiting for it to reset"),
    }
}

async fn fail_run(ctx: &Ctx<'_>, message: &str) -> Result<()> {
    set_run_state(ctx, RunState::Failed, Some(message)).await
}

async fn set_run_state(ctx: &Ctx<'_>, state: RunState, error: Option<&str>) -> Result<()> {
    let run_id = ctx.run_id.clone();
    ctx.inner
        .update(ctx.id, |t| {
            if let Some(run) = t.run.as_mut()
                && run.id == run_id
            {
                run.state = state;
                run.error = error.map(String::from);
                run.pid = None;
                run.resets_at = None;
                run.reset_estimated = false;
                run.limit_scope = None;
                run.updated_at = now_ms();
            }
            Ok(())
        })
        .await
        .map(drop)
}

/// Start the agent, keep the run record current (pid, start time, session id) and stream its
/// events, until it finishes. Review and read-only runs have their changes discarded afterwards.
async fn execute(
    ctx: &Ctx<'_>,
    task: &Task,
    prompt: String,
    session: Option<String>,
    schema: Option<Value>,
    label: &str,
) -> Result<Outcome> {
    let inner = ctx.inner;
    let cwd = inner.task_dir(ctx.id)?;
    let worktrees = inner.task_worktrees(task)?;
    let attempt_no = task.run.as_ref().map_or(1, |r| r.attempt);
    let log_path = inner
        .store
        .task_dir(ctx.id)?
        .join("runs")
        .join(format!("{}-{attempt_no}-{label}.ndjson", ctx.run_id));
    let agent_config = run_agent_config(task).clone();
    let provider = agent_config.provider;
    let mut req = RunRequest::new(agent_config, &cwd, prompt, log_path.clone());
    req.resume = session;
    req.access = ctx.access;
    req.json_schema = schema;
    // Planning is read-only: an MCP server (a database, GitHub) could change things outside the
    // worktree that no discard undoes, so it gets none. Dev and QA (which checks the work, often
    // through a browser server) get the project's allowlist.
    if ctx.access != Access::ReadOnly {
        req.mcp_servers = ctx.settings.mcp_servers.clone();
    }
    // The Node version the project asks for, so the agent's own runs of the tests use the one the
    // engine's checks use (in a workspace, only when its repositories agree).
    let folders: Vec<std::path::PathBuf> = worktrees.iter().map(|w| w.path.clone()).collect();
    match super::node_pin::common(&inner.bins, &folders) {
        Some(pin) => {
            log::info!("task {}: agent run on {}", ctx.id, pin.note());
            req.path_prefix = pin.bin().map(std::path::Path::to_path_buf);
        }
        None => {
            // Pins that are not installed, or repositories that ask for different versions.
            let notes: Vec<String> = folders
                .iter()
                .filter_map(|d| super::node_pin::resolve(&inner.bins, d))
                .map(|p| p.note())
                .collect();
            if !notes.is_empty() {
                log::info!(
                    "task {}: agent run on the PATH's node; the project asks for {}",
                    ctx.id,
                    notes.join(" ")
                );
            }
        }
    }
    // What the command line carries, from the same request, for the log's start line.
    let (passed_model, passed_mode) = agent::passed_model_and_mode(&req);
    let (passed_model, passed_mode) = (
        passed_model.map(String::from),
        passed_mode.map(String::from),
    );
    req.idle_timeout = Some(ctx.settings.timeouts.idle());
    req.tool_timeout = Some(ctx.settings.timeouts.tool());
    req.total_timeout = Some(ctx.settings.timeouts.total());

    // Waiting for a free agent slot gives way to a pause or shutdown.
    let _permit = tokio::select! {
        permit = inner.agents.clone().acquire_owned() => permit
            .map_err(|_| CoreError::Invalid("the engine is shutting down".into()))?,
        () = ctx.control.halted() => return Ok(stopped_outcome()),
    };
    if ctx.control.halt_requested().is_some() {
        return Ok(stopped_outcome());
    }
    // The CLI hit its limit while this run waited for a slot (or before a repair turn).
    if let Some((limit, scope)) = inner.limits.holding(&ctx.agent, now_secs()) {
        return Ok(Outcome {
            kind: OutcomeKind::RateLimited {
                resets_at: Some(limit.until),
                message: String::new(),
                scope,
            },
            ..stopped_outcome()
        });
    }
    // Where a run that may not change anything must leave each worktree.
    let mut heads_before = Vec::new();
    for w in &worktrees {
        heads_before.push(git::head(&w.path).await?);
    }
    let mut events_log = RunLogWriter::create(
        &log_path,
        RunLogLine::Start {
            at: now_ms(),
            run_id: ctx.run_id.clone(),
            attempt: attempt_no,
            label: label.to_string(),
            kind: task.run.as_ref().map_or(RunKind::Dev, |r| r.kind),
            subtask_id: task.run.as_ref().and_then(|r| r.subtask_id.clone()),
            provider,
            model: passed_model,
            mode: passed_mode,
        },
    )
    .await;
    let mut agent = match agent::start(req, &inner.bins).await {
        Ok(agent) => agent,
        Err(e) => {
            events_log.abandon(&e.to_string()).await;
            return Err(e);
        }
    };
    *ctx.control
        .stopper
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(agent.stopper());
    // A halt that arrived between the check above and registering the stopper.
    if ctx.control.halt_requested().is_some() {
        agent.stopper().stop();
    }

    let pid = agent.pid();
    let started = match pid {
        Some(p) => process_started(p).await,
        None => None,
    };
    let known_session = agent
        .session_id()
        .map(String::from)
        .filter(|_| ctx.record_session);
    update_run(ctx, |r| {
        r.pid = pid;
        r.process_started = started;
        if known_session.is_some() {
            r.session_id = known_session;
        }
    })
    .await?;

    let mut outcome = None;
    let kind = task.run.as_ref().map_or(RunKind::Dev, |r| r.kind);
    while let Some(mut event) = agent.next_event().await {
        match &mut event {
            AgentEvent::Session { id } if ctx.record_session => {
                let id = id.clone();
                update_run(ctx, |r| r.session_id = Some(id)).await?;
            }
            AgentEvent::Finished { outcome: o } => {
                // Counted before the event is logged and sent, so a viewer watching live sees
                // the run's own cost too.
                record_finished(ctx, provider, kind, o).await;
                for p in &o.left_running {
                    events_log
                        .note(&format!("Stopped after the run, left running by it: {p}"))
                        .await;
                }
                for d in &o.denials {
                    events_log
                        .note(&format!(
                            "Denied by the permission check: {} `{}`",
                            d.tool, d.input
                        ))
                        .await;
                }
                outcome = Some((**o).clone());
            }
            _ => {}
        }
        let seq = events_log.event(&event).await;
        inner.emit(EngineEvent::Agent {
            task_id: ctx.id.to_string(),
            run_id: ctx.run_id.clone(),
            log: events_log.name().to_string(),
            seq,
            event,
        });
    }
    *ctx.control
        .stopper
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = None;
    if ctx.access != Access::Full {
        // Changes and any commits the agent made during this run; earlier commits stay.
        for (w, head) in worktrees.iter().zip(&heads_before) {
            git::discard_to(&w.path, head).await?;
        }
    }
    if inner.project.is_workspace() {
        // The run's outcome is known; a file that cannot be removed is noted, never a failure.
        let removed = match remove_strays(&cwd, &worktrees).await {
            Ok(removed) => removed,
            Err(e) => {
                let note = format!("could not remove files left outside every repository: {e}");
                log::warn!("task {}: {note}", ctx.id);
                events_log.note(&note).await;
                Vec::new()
            }
        };
        if !removed.is_empty() {
            let note = format!(
                "removed after the run, outside every repository: {}",
                removed.join(", ")
            );
            log::info!("task {}: {note}", ctx.id);
            events_log.note(&note).await;
            ctx.removed
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .extend(removed);
        }
    }
    let outcome = outcome.unwrap_or_else(stopped_outcome);
    Ok(outcome)
}

/// Count a finished run in the task's usage (its cost, by phase) and keep a review run's refused
/// tool calls, in one update. Bookkeeping only: a task deleted meanwhile, say, must not turn the
/// run into a failure.
///
/// Claude Code (and the mock, which plays it) reports a resumed session's running total, so only
/// what the run added counts, and that goes on the outcome (`own_cost_usd`) for the run log. Any
/// other CLI's cost is the run's own, counted as it comes.
async fn record_finished(
    ctx: &Ctx<'_>,
    provider: crate::task::Provider,
    kind: RunKind,
    outcome: &mut Outcome,
) {
    let finished = matches!(outcome.kind, OutcomeKind::Completed);
    let running_total = agent::reports_session_total(provider);
    let reported = outcome.cost_usd.filter(|c| c.is_finite() && *c >= 0.0);
    let session = outcome.session_id.clone();
    let denials = outcome.denials.clone();
    let mut own = None;
    let result = ctx
        .inner
        .update(ctx.id, |t| {
            let cost = match (reported, session.as_deref()) {
                (Some(total), Some(id)) if running_total => {
                    let before = t.usage.sessions.get(id).copied().unwrap_or(0.0);
                    if total > 0.0 && total < before {
                        log::warn!(
                            "task {}: session {id} reported ${total:.4}, below the ${before:.4} \
                             counted for it before; nothing added",
                            ctx.id
                        );
                    }
                    let added = t.usage.session_cost(id, total);
                    own = Some(added);
                    Some(added)
                }
                _ => outcome.cost_usd,
            };
            // Only sessions a later run may resume keep their totals: this one (its repair
            // turn), the run's, and the planning session.
            let keep: Vec<String> = session
                .iter()
                .cloned()
                .chain(t.run.as_ref().and_then(|r| r.session_id.clone()))
                .chain(t.planning.discussion.session.as_ref().map(|s| s.id.clone()))
                .collect();
            t.usage
                .keep_sessions(&keep.iter().map(String::as_str).collect::<Vec<_>>());
            t.usage.for_kind(kind).add(cost, finished);
            // A review run's refused tool calls stay on the task, so Human Review can say why a
            // review could not try something.
            if kind == RunKind::Qa && !denials.is_empty() {
                let round = t.review_round();
                let subtask = t
                    .run
                    .as_ref()
                    .and_then(|r| r.subtask_id.clone())
                    .unwrap_or_default();
                t.review.keep_denials(
                    round,
                    &subtask,
                    denials.iter().map(|d| (d.tool.as_str(), d.input.as_str())),
                );
            }
            Ok(())
        })
        .await;
    match result {
        Ok(_) => {
            if let (Some(total), Some(own)) = (reported, own)
                && (total - own).abs() > f64::EPSILON
            {
                outcome.own_cost_usd = Some(own);
            }
        }
        Err(e) => log::warn!("task {}: could not record the run's cost: {e}", ctx.id),
    }
}

async fn update_run(ctx: &Ctx<'_>, change: impl FnOnce(&mut Run)) -> Result<()> {
    let run_id = ctx.run_id.clone();
    ctx.inner
        .update(ctx.id, |t| {
            if let Some(run) = t.run.as_mut()
                && run.id == run_id
            {
                change(run);
                run.updated_at = now_ms();
            }
            Ok(())
        })
        .await
        .map(drop)
}

fn stopped_outcome() -> Outcome {
    Outcome {
        kind: OutcomeKind::Stopped,
        session_id: None,
        final_text: String::new(),
        structured: None,
        turns: None,
        cost_usd: None,
        own_cost_usd: None,
        denials: Vec::new(),
        left_running: Vec::new(),
    }
}

/// The uncommitted work in each of the task's worktrees, for a resumed subtask's prompt.
async fn repo_diffs(worktrees: &[RepoWorktree]) -> Result<prompts::RepoDiffs> {
    let mut diffs = Vec::new();
    // The limit is shared, so a resume prompt is no bigger with several repositories.
    let per_repo = DIFF_LIMIT / worktrees.len().max(1);
    for w in worktrees {
        diffs.push((
            w.repo.clone(),
            git::diff_since_checkpoint(&w.path, per_repo).await?,
        ));
    }
    Ok(prompts::RepoDiffs(diffs))
}

/// Remove whatever an agent left directly in a workspace task's folder: nothing there belongs to a
/// repository, so it would never be checkpointed or reach a pull request. Returns the names.
async fn remove_strays(dir: &std::path::Path, worktrees: &[RepoWorktree]) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return Ok(removed);
    };
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(crate::error::io_at(dir))?
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if worktrees.iter().any(|w| w.repo == name) {
            continue;
        }
        let path = entry.path();
        let is_dir = tokio::fs::symlink_metadata(&path)
            .await
            .is_ok_and(|m| m.is_dir());
        let result = if is_dir {
            tokio::fs::remove_dir_all(&path).await
        } else {
            tokio::fs::remove_file(&path).await
        };
        result.map_err(crate::error::io_at(&path))?;
        removed.push(name);
    }
    removed.sort();
    Ok(removed)
}

/// What a workspace task's agents are told about their folder (see [`prompts::Layout`]): each
/// repository with the instruction files and skills at its root, and the workspace folder's own.
/// `None` for a one-repository project.
async fn layout_for(inner: &Inner, worktrees: &[RepoWorktree]) -> Option<prompts::Layout> {
    if !inner.project.is_workspace() {
        return None;
    }
    let present = |dir: std::path::PathBuf| async move {
        let mut found = Vec::new();
        for name in prompts::INSTRUCTION_FILES {
            if tokio::fs::try_exists(dir.join(name)).await.unwrap_or(false) {
                found.push(name);
            }
        }
        found
    };
    let mut repos = Vec::new();
    for w in worktrees {
        let instructions = present(w.path.clone())
            .await
            .into_iter()
            .map(|f| format!("{}/{f}", w.repo))
            .collect();
        let (dir, repo) = (w.path.clone(), w.repo.clone());
        let skills = tokio::task::spawn_blocking(move || {
            skills::find(&dir, |file| {
                let rel = file.strip_prefix(&dir).unwrap_or(file);
                format!("{repo}/{}", rel.to_string_lossy().replace('\\', "/"))
            })
        })
        .await
        .unwrap_or_default();
        repos.push(prompts::RepoLayout {
            name: w.repo.clone(),
            instructions,
            skills,
        });
    }
    let root = inner.project.root().to_path_buf();
    let root_instructions = present(root.clone())
        .await
        .into_iter()
        .map(|f| root.join(f).to_string_lossy().into_owned())
        .collect();
    let dir = root.clone();
    let root_skills = tokio::task::spawn_blocking(move || {
        skills::find(&dir, |file| file.to_string_lossy().into_owned())
    })
    .await
    .unwrap_or_default();
    Some(prompts::Layout {
        repos,
        root_instructions,
        root_skills,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::task::{AgentConfig, Provider};

    #[test]
    fn a_failure_on_a_rate_limited_run_leaves_a_valid_failed_run() {
        let mut t = Task::new("t", "", AgentConfig::new(Provider::Mock));
        let mut run = Run::new(RunKind::Plan, RunState::RateLimited, None);
        run.resets_at = Some(1_764_359_100);
        run.reset_estimated = true;
        run.limit_scope = Some(LimitScope::Run);
        t.run = Some(run);
        t.validate().unwrap();
        assert!(mark_failed(&mut t, "boom"));
        let run = t.run.as_ref().unwrap();
        assert_eq!(run.state, RunState::Failed);
        assert_eq!(run.error.as_deref(), Some("boom"));
        assert_eq!(
            (run.resets_at, run.reset_estimated, &run.limit_scope),
            (None, false, &None)
        );
        t.validate().unwrap();
    }
}
