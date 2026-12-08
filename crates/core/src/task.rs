//! The task file, schema 4 (schema 1 files from 3.0, schema 2 from 3.1 and schema 3 from 3.2 are
//! converted on read: see `store`).
//!
//! One file per task at `.code-automata/tasks/<id>/task.json`. Every piece of state lives in exactly
//! one place:
//!
//! * `phase` is the Kanban column and nothing else;
//! * `run` says whether an agent is working, paused, interrupted, failed or waiting out a CLI's rate
//!   limit, and on which subtask;
//! * a subtask is `pending`, `done` or `skipped` ("running" is `run.subtaskId`);
//! * `planning.stage` says where planning stands ("generating" is a `plan` run).
//!
//! A task works on one or more repositories, keyed by name ([`ROOT_REPO`] when the project is
//! itself a repository): every per-repository value is a map with those keys.
//!
//! Nothing derivable is stored (the branch and worktree paths follow from the id; each repository's
//! last checkpoint is its worktree's HEAD), and [`Task::validate`] rejects the combinations that
//! could still disagree, such as a run whose kind does not belong to the phase. Files are strict: unknown keys
//! and any other schema version are refused rather than guessed at.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{CoreError, Result};
use crate::util::{ROOT_REPO, now_ms, random_base36, validate_repo_name, validate_task_id};

/// Version of the task file format. Files with any other value are refused.
pub const SCHEMA: u32 = 4;

/// The QA subtask the engine adds after the planner's: a cold review of the whole diff against
/// the task description. A planner may not use this id.
pub const ENGINE_REVIEW_ID: &str = "qa-review";

/// The Kanban column. Fixed order; see `transitions` for which moves are allowed.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Planning,
    InProgress,
    AiReview,
    HumanReview,
    Done,
}

impl Phase {
    pub const ALL: [Phase; 5] = [
        Phase::Planning,
        Phase::InProgress,
        Phase::AiReview,
        Phase::HumanReview,
        Phase::Done,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Planning => "planning",
            Phase::InProgress => "in_progress",
            Phase::AiReview => "ai_review",
            Phase::HumanReview => "human_review",
            Phase::Done => "done",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Which CLI agent runs the task.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Cursor,
    Amp,
    Codex,
    Gemini,
    Mock,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentConfig {
    pub provider: Provider,
    /// Provider model id; `None` uses the provider's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Claude Code's and Codex's effort (`high`), or Amp's mode (`low`); `None` uses the
    /// provider's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// Anything else a provider takes, passed through to its adapter.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub options: Map<String, Value>,
}

impl AgentConfig {
    pub fn new(provider: Provider) -> Self {
        AgentConfig {
            provider,
            model: None,
            mode: None,
            options: Map::new(),
        }
    }
}

/// The agent of each phase: planning (questions, plan, subtasks), development (dev subtasks and
/// triage) and QA. Each may be a different CLI.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PhaseAgents {
    pub planning: AgentConfig,
    pub dev: AgentConfig,
    pub qa: AgentConfig,
}

impl PhaseAgents {
    /// The same agent for every phase.
    pub fn same(agent: AgentConfig) -> Self {
        PhaseAgents {
            planning: agent.clone(),
            dev: agent.clone(),
            qa: agent,
        }
    }

    /// The agent that runs a run of this kind.
    pub fn for_kind(&self, kind: RunKind) -> &AgentConfig {
        match kind {
            RunKind::Plan | RunKind::SubtaskGen => &self.planning,
            RunKind::Dev => &self.dev,
            // Checks run no agent; QA's agent stands for the phase.
            RunKind::Qa | RunKind::Checks => &self.qa,
        }
    }

    /// Every phase's agent, in phase order.
    pub fn all(&self) -> [&AgentConfig; 3] {
        [&self.planning, &self.dev, &self.qa]
    }
}

impl From<AgentConfig> for PhaseAgents {
    fn from(agent: AgentConfig) -> Self {
        PhaseAgents::same(agent)
    }
}

/// Where planning stands. While an agent takes a discussion turn or writes a plan, the stage stays
/// put and a `plan` run is active.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanningStage {
    #[default]
    NotStarted,
    /// The planning discussion is under way: a turn is due, or the user's reply is awaited.
    Discussing,
    /// The discussion ended (done or skipped); the plan is next.
    Decided,
    /// A plan is written and waiting for approval.
    PlanReady,
    Approved,
}

/// Where a decision in the planning discussion stands.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeStatus {
    Open,
    Resolved,
    /// Settled once, opened again (a later answer conflicts with it).
    Reopened,
    /// No longer relevant, with the reason.
    Pruned,
}

/// One decision in the planning discussion's tree. The agent proposes and rewrites the tree; the
/// engine only checks its structure (see [`Discussion::check_tree`]).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionNode {
    /// `D-1`, `D-2`, …
    pub id: String,
    pub question: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recommendation: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    pub status: NodeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pruned_why: Option<String>,
}

/// The question the agent asked last, as the discussion page shows it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnQuestion {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recommendation: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The decision it settles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

/// The planning agent's session, resumed by the CLI that started it: each discussion turn, then the
/// plan, its revisions and the subtasks, so the agent that asked the questions writes the plan with
/// what it found. Cleared by a replan and when a resumed step fails.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscussionSession {
    pub id: String,
    pub provider: Provider,
}

/// The grill-style planning discussion: one question per turn, a decision tree, the user's reply
/// awaited between turns. The words of each turn are in `tasks/<id>/discussion.ndjson`.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Discussion {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<DecisionNode>,
    /// What the next turn answers: the user's reply, or the plan step's missed branches. A turn
    /// is due while it is set; it is cleared with the turn's result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<String>,
    /// `pending` is the engine's (the plan step's missed decisions), not the user's reply.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending_from_engine: bool,
    /// The agent's last question, until the user replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<TurnQuestion>,
    /// The planning session (see [`DiscussionSession`]), also when there was no discussion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<DiscussionSession>,
    /// Agent turns taken.
    #[serde(default)]
    pub turns: u32,
    /// The plan step has sent missed branches back once (it may not again).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missed_used: bool,
    /// The user skipped to the plan.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
}

impl Discussion {
    pub fn is_empty(&self) -> bool {
        *self == Discussion::default()
    }

    /// The id the next node gets.
    pub fn next_node_id(&self) -> String {
        let n = self
            .nodes
            .iter()
            .filter_map(|d| d.id.strip_prefix("D-")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        format!("D-{}", n + 1)
    }

    /// A tree's structure: unique ids, `dependsOn` naming nodes that exist, no cycles, a decision
    /// on every resolved node and a reason on every pruned one.
    pub fn check_tree(nodes: &[DecisionNode]) -> std::result::Result<(), String> {
        let mut ids = std::collections::HashSet::new();
        for n in nodes {
            if n.id.trim().is_empty() || n.question.trim().is_empty() {
                return Err("every decision needs an id and a question".into());
            }
            if !ids.insert(n.id.as_str()) {
                return Err(format!("decision {} appears twice", n.id));
            }
        }
        for n in nodes {
            if let Some(d) = n.depends_on.iter().find(|d| !ids.contains(d.as_str())) {
                return Err(format!("{} depends on {d}, which is not a decision", n.id));
            }
            if n.status == NodeStatus::Resolved
                && n.decision.as_deref().is_none_or(|d| d.trim().is_empty())
            {
                return Err(format!("{} is resolved but has no decision", n.id));
            }
            if n.status == NodeStatus::Pruned
                && n.pruned_why.as_deref().is_none_or(|d| d.trim().is_empty())
            {
                return Err(format!("{} is pruned but says not why", n.id));
            }
        }
        // No cycles: a depth-first walk that never meets a node on its own path.
        fn visit<'a>(
            id: &'a str,
            nodes: &'a [DecisionNode],
            path: &mut Vec<&'a str>,
            done: &mut std::collections::HashSet<&'a str>,
        ) -> std::result::Result<(), String> {
            if done.contains(id) {
                return Ok(());
            }
            if path.contains(&id) {
                return Err(format!("decisions depend on each other in a circle ({id})"));
            }
            path.push(id);
            if let Some(n) = nodes.iter().find(|n| n.id == id) {
                for d in &n.depends_on {
                    visit(d, nodes, path, done)?;
                }
            }
            path.pop();
            done.insert(id);
            Ok(())
        }
        let mut done = std::collections::HashSet::new();
        for n in nodes {
            visit(&n.id, nodes, &mut Vec::new(), &mut done)?;
        }
        Ok(())
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Planning {
    #[serde(default)]
    pub stage: PlanningStage,
    #[serde(default, skip_serializing_if = "Discussion::is_empty")]
    pub discussion: Discussion,
    /// The plan, as markdown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// The user's feedback on the plan, waiting for a revision run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Wait for the user's approval even when plan approval is off (set by replanning).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// The review findings of the work a replan set aside, for the planner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_findings: Vec<Finding>,
    /// Mermaid diagrams of the plan that the page could not draw, waiting for a fix turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagram_fix: Vec<DiagramError>,
    /// The diagrams (by their place among the plan's Mermaid blocks) a fix was asked for since the
    /// plan was last written: each is fixed at most once per plan.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagrams_tried: Vec<u32>,
}

/// A Mermaid block of the plan that did not draw, and the parser's error.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiagramError {
    /// Its place among the plan's Mermaid blocks (0 is the first).
    pub index: u32,
    pub error: String,
}

impl Planning {
    /// A new plan text: diagrams waiting for a fix, and the record of fixes tried, are about the
    /// old one.
    pub fn set_plan(&mut self, plan: String) {
        self.plan = Some(plan);
        self.diagram_fix.clear();
        self.diagrams_tried.clear();
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtaskKind {
    Dev,
    Qa,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubtaskStatus {
    Pending,
    Done,
    /// Skipped by the user. Counts as finished for moving on, but is not reported as done.
    Skipped,
}

impl SubtaskStatus {
    pub fn is_finished(self) -> bool {
        matches!(self, SubtaskStatus::Done | SubtaskStatus::Skipped)
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Subtask {
    pub id: String,
    pub kind: SubtaskKind,
    /// Short label for the card.
    pub title: String,
    /// What the agent is asked to do.
    pub detail: String,
    pub status: SubtaskStatus,
    /// Present-tense label shown while it runs ("Running tests").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(as = "Option<f64>"))]
    pub finished_at: Option<i64>,
    /// The repositories the plan says it touches: guidance for the agent and the card, not a
    /// limit. Empty for a one-repository project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    /// The commit made in each repository it changed when it finished. A finished dev subtask that
    /// changed nothing has none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub checkpoints: BTreeMap<String, String>,
    /// The agent's note for the subtasks after this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<String>,
    /// Set on dev subtasks added by a rework round (1-based), for the "Reworking (n/m)" label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_round: Option<u32>,
    /// A rework subtask's findings to fix (ids in `review.findings`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<String>,
    /// What a finished dev subtask could not try itself (QA tries these first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<String>,
    /// A finished QA subtask's verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<QaVerdict>,
    /// Why the engine skipped it (a user's skip has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_reason: Option<String>,
}

/// What a QA reviewer concluded. Its findings are in the task's ledger (`review.findings`, raised
/// by it in the current round). Whether the work goes back to dev follows from the ledger.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QaVerdict {
    pub summary: String,
    /// The engine review's advice when findings to fix remain: another round, or a replan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommendation: Option<String>,
}

/// What a finding asks for; the kind decides what the engine does with it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// Goes back to dev.
    Fix,
    /// Only a person can settle it; shown in Human Review.
    Person,
    /// Recorded only.
    Note,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    Closed,
    /// The user accepted it as it is.
    Accepted,
    /// The same as another finding (`duplicateOf`).
    Duplicate,
}

impl FindingStatus {
    pub fn is_resolved(self) -> bool {
        self != FindingStatus::Open
    }
}

/// One answer or ruling in a finding's history.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    /// Dev: fixed.
    Fixed,
    /// Dev: not a problem, and why.
    Disputed,
    /// QA: still open.
    Open,
    /// QA: addressed.
    Closed,
    /// QA: the dispute holds.
    DisputeAccepted,
    /// QA: the same as another finding.
    Duplicate,
    /// The user accepted it as it is.
    Accepted,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FindingNote {
    /// The review round it was said in.
    pub round: u32,
    /// A subtask id, or "you" for the user.
    pub by: String,
    pub said: Said,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// One problem found in review, kept across rounds under a stable id.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Finding {
    /// `F-1`, `F-2`, … in the order raised.
    pub id: String,
    pub kind: FindingKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The concrete failure the reviewer confirmed (or, for the user's own, what to change).
    pub scenario: String,
    /// The subtask that raised it, or "you".
    pub raised_by: String,
    /// The review round it was raised in.
    pub round: u32,
    pub status: FindingStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<FindingNote>,
}

impl Finding {
    /// Work out the status from `round`'s rulings: one "still open" keeps it open (over another
    /// reviewer's duplicate too), a duplicate merges it, and otherwise a closing ruling (or an accepted dispute) closes it. A finding the
    /// user accepted keeps that.
    pub fn settle(&mut self, round: u32) {
        if self.status == FindingStatus::Accepted {
            return;
        }
        let rulings: Vec<Said> = self
            .history
            .iter()
            .filter(|n| n.round == round && n.by != USER)
            .map(|n| n.said)
            .collect();
        if rulings.contains(&Said::Open) {
            self.status = FindingStatus::Open;
        } else if rulings.contains(&Said::Duplicate) && self.duplicate_of.is_some() {
            self.status = FindingStatus::Duplicate;
        } else if rulings
            .iter()
            .any(|s| matches!(s, Said::Closed | Said::DisputeAccepted))
        {
            self.status = FindingStatus::Closed;
        }
    }

    /// An open finding that sends the work back to dev.
    pub fn is_open_fix(&self) -> bool {
        self.kind == FindingKind::Fix && self.status == FindingStatus::Open
    }
}

/// Who `by` is when the user said it.
pub const USER: &str = "you";

impl Subtask {
    pub fn new(
        id: impl Into<String>,
        kind: SubtaskKind,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Subtask {
            id: id.into(),
            kind,
            title: title.into(),
            detail: detail.into(),
            status: SubtaskStatus::Pending,
            progress_label: None,
            finished_at: None,
            repos: Vec::new(),
            checkpoints: BTreeMap::new(),
            handoff: None,
            rework_round: None,
            fixes: Vec::new(),
            unverified: Vec::new(),
            verdict: None,
            skipped_reason: None,
        }
    }
}

/// Result of the automated typecheck/build/lint after QA.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Checks {
    pub passed: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    /// A check ran past its time limit: no failure for dev to fix, so the user decides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
    /// A check could not run at all (a program not found, or one that did not start): no failure
    /// for dev to fix, so the user decides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cannot_run: bool,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub at: i64,
    /// The commit the checks ran against. They are current while it is the last dev checkpoint.
    pub commit: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Review {
    /// Automatic rework rounds so far; capped by the engine (a user's rework starts again at 0).
    #[serde(default)]
    pub rework_count: u32,
    /// The last checks of each repository that has changes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub checks: BTreeMap<String, Checks>,
    /// Every finding raised in review, open or not, in the order raised.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    /// Set while the task waits in AI review for the user to decide what happens to open findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// The round now running was granted by the user at a decision: ask again after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub granted: bool,
    /// How the checks failed when the last automatic rework for them started
    /// (`Task::checks_fingerprint`): failing the same way again stops for the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_failure: Option<String>,
    /// The user ran checks that could not run again: if they still cannot, the next round goes to
    /// development (the program may be one the change should have added) instead of asking again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub checks_rerun: bool,
    /// Tool calls the CLI's permission check refused review runs (repair turns too), at most
    /// `DENIALS_PER_ROUND` a round: a review that could not try something says why. Absent in
    /// task files from before 3.3.8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denials: Vec<ReviewDenial>,
}

/// The most different refused tool calls kept per reviewer and round.
pub const DENIALS_PER_ROUND: usize = 10;

/// A tool call refused to a review run, as Human Review shows it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReviewDenial {
    pub round: u32,
    /// The QA subtask whose run was refused.
    pub subtask: String,
    pub tool: String,
    pub input: String,
    /// How often this same call was refused in the round.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub times: u32,
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

impl Review {
    /// Keep the tool calls refused to `subtask`'s run in `round`: the same call again counts
    /// (`times`), a different one is kept while the reviewer has fewer than
    /// [`DENIALS_PER_ROUND`] that round.
    pub fn keep_denials<'a>(
        &mut self,
        round: u32,
        subtask: &str,
        calls: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) {
        for (tool, input) in calls {
            let same = |d: &&mut ReviewDenial| {
                d.round == round && d.subtask == subtask && d.tool == tool && d.input == input
            };
            if let Some(d) = self.denials.iter_mut().find(same) {
                d.times = d.times.saturating_add(1);
                continue;
            }
            let held = self
                .denials
                .iter()
                .filter(|d| d.round == round && d.subtask == subtask)
                .count();
            if held < DENIALS_PER_ROUND {
                self.denials.push(ReviewDenial {
                    round,
                    subtask: subtask.to_string(),
                    tool: tool.to_string(),
                    input: input.to_string(),
                    times: 1,
                });
            }
        }
    }
}

/// Why the rounds stopped for the user.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub reason: DecisionReason,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionReason {
    /// The rework limit was reached.
    Limit,
    /// A round closed none of the findings sent back.
    Stuck,
    /// The round the user allowed has finished.
    Granted,
    /// A check ran past its time limit (`timeouts.checkMinutes`).
    ChecksTimedOut,
    /// A check could not run on this computer (a program or Node version missing).
    ChecksCannotRun,
    /// The checks failed the same way after a rework for them: development cannot fix it alone.
    ChecksStuck,
}

impl Review {
    pub fn is_empty(&self) -> bool {
        *self == Review::default()
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PullRequest {
    /// The pull (merge) request, or on a host Code-Automata cannot open one on, the page the host
    /// printed for opening it. None when the host printed no link (the branch is pushed).
    pub url: Option<String>,
    /// Where it was opened. None in task files from before 3.0.1, which were all GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<PrHost>,
    /// The newest dev checkpoint when the branch was last pushed to this PR. Any later dev work (a
    /// rework round, a retried subtask, a replan's new run) has a different newest checkpoint, and
    /// the PR lacks it until it is updated (the UI says so). None in task files from before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed_checkpoint: Option<String>,
}

/// How a task's pull request is opened, from the repository's `origin`.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrHost {
    /// With the GitHub CLI (`gh`): github.com and GitHub Enterprise.
    Github,
    /// With git push options, no CLI: gitlab.com and self-hosted GitLab (11.10 and later).
    Gitlab,
    /// Any other host: the branch is pushed and the host's own page opens the pull request.
    Other,
}

/// What a run is doing. One run at a time per task.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// Planning questions, plan generation or plan modification.
    Plan,
    /// Turning the approved plan into subtasks.
    SubtaskGen,
    /// Working through dev subtasks.
    Dev,
    /// Working through QA subtasks.
    Qa,
    /// Automated typecheck/build/lint after QA.
    Checks,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    /// Stopped by the user; resumes on the same step.
    Paused,
    /// The app or agent died mid-step; resumes on the same step.
    Interrupted,
    /// The agent reported an error or timed out.
    Failed,
    /// The run's CLI hit its subscription's usage limit; resumes on its own at `Run::resets_at`
    /// (or on the user's "Resume now").
    RateLimited,
    /// The run's CLI is not logged in (or its login expired); nothing retries on its own. Resume
    /// (once the user has logged in) continues a dev step's session and starts another step again.
    LoggedOut,
    Done,
}

impl RunKind {
    /// The only phase a run of this kind can belong to.
    pub fn phase(self) -> Phase {
        match self {
            RunKind::Plan | RunKind::SubtaskGen => Phase::Planning,
            RunKind::Dev => Phase::InProgress,
            RunKind::Qa | RunKind::Checks => Phase::AiReview,
        }
    }

    /// The subtask kind a run of this kind works through, if any.
    pub fn subtask_kind(self) -> Option<SubtaskKind> {
        match self {
            RunKind::Dev => Some(SubtaskKind::Dev),
            RunKind::Qa => Some(SubtaskKind::Qa),
            RunKind::Plan | RunKind::SubtaskGen | RunKind::Checks => None,
        }
    }
}

impl RunState {
    /// An agent is (or is about to be) working on the task.
    pub fn is_active(self) -> bool {
        matches!(self, RunState::Queued | RunState::Running)
    }

    /// The run stopped part-way and can be resumed.
    pub fn is_resumable(self) -> bool {
        matches!(
            self,
            RunState::Paused
                | RunState::Interrupted
                | RunState::Failed
                | RunState::RateLimited
                | RunState::LoggedOut
        )
    }
}

/// Durable record of the task's current or last run: the single answer to "where were we".
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Run {
    pub id: String,
    pub kind: RunKind,
    pub state: RunState,
    /// Subtask being worked on, for `dev` and `qa` runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtask_id: Option<String>,
    /// 1 for the first try of the current step; incremented on retry and resume.
    pub attempt: u32,
    /// The provider that ran it (the task's agent config can change afterwards).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    /// Provider conversation id, used to resume the same session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// When that process started, as `ps` reports it, so a reused pid is never mistaken for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_started: Option<String>,
    /// The app process that owns the run; a different boot id means the owner died.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub started_at: i64,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// For a rate-limited run: when the limit resets (seconds since the epoch), and the run
    /// resumes on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(as = "Option<f64>"))]
    pub resets_at: Option<i64>,
    /// The CLI did not say when the limit resets, so `resets_at` is a guess (a retry).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset_estimated: bool,
    /// Whom else the limit holds back (the CLI's account, one model, or only this run), so it is
    /// learnt again after a restart. Absent on a rate-limited run: the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_scope: Option<crate::agent::limits::LimitScope>,
    /// For a dev run: each repository's HEAD when the run started. Commits after it are this
    /// run's (a checkpoint commit a crash left unrecorded, or one the agent made), so a resume or a
    /// dropped run undoes those and never anything older, such as an earlier plan's checkpoints.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub heads: BTreeMap<String, String>,
}

impl Run {
    pub fn new(kind: RunKind, state: RunState, subtask_id: Option<String>) -> Self {
        let now = now_ms();
        Run {
            id: format!("run-{now}-{}", random_base36(6)),
            kind,
            state,
            subtask_id,
            attempt: 1,
            provider: None,
            session_id: None,
            pid: None,
            process_started: None,
            boot_id: None,
            started_at: now,
            updated_at: now,
            error: None,
            resets_at: None,
            reset_estimated: false,
            limit_scope: None,
            heads: BTreeMap::new(),
        }
    }
}

/// What a task waits for the user to do, if anything (what a notification says).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    /// A run stopped because its CLI is not logged in.
    Login(Provider),
    /// The planning discussion asked a question.
    Reply,
    /// A plan waits for approval.
    PlanApproval,
    /// Review stopped with findings open.
    Decision,
    /// The work waits in Human Review.
    HumanReview,
}

impl Attention {
    /// The notification's words.
    pub fn text(self) -> String {
        match self {
            Attention::Login(provider) => {
                format!("{} is logged out", crate::agent::short_label(provider))
            }
            Attention::Reply => "The planner asked a question".into(),
            Attention::PlanApproval => "The plan is ready for your approval".into(),
            Attention::Decision => "Review needs your decision".into(),
            Attention::HumanReview => "Ready for your review".into(),
        }
    }
}

/// A lasting fact an agent learned about the project, held on the task until it is done: the user
/// keeps or drops each one in Human Review, and the kept ones go into the project memory when the
/// task moves to Done.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingLearning {
    pub text: String,
    /// The subtask whose run learned it.
    pub from: String,
    /// The user's choice; kept unless dropped.
    #[serde(default = "keep_default")]
    pub keep: bool,
    /// Written to the project memory (a reopened task does not write it twice).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub written: bool,
}

fn keep_default() -> bool {
    true
}

/// Learnings one run may add, and the most a task holds (the newest are kept).
pub const LEARNINGS_PER_RUN: usize = 3;
pub const LEARNINGS_PER_TASK: usize = 5;

/// What a phase's runs have cost. Only some CLIs report a cost; the others are counted apart.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Usage {
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub runs: u32,
    /// Runs whose CLI reported no cost.
    #[serde(default)]
    pub runs_without_cost: u32,
}

impl Usage {
    /// Count a run: its cost when the CLI reported one, else (a finished run only) as a run
    /// without a cost. A run stopped before its result (paused, timed out, crashed) that reported
    /// nothing is not counted at all.
    pub fn add(&mut self, cost_usd: Option<f64>, finished: bool) {
        match cost_usd {
            Some(c) if c.is_finite() && c >= 0.0 => {
                self.runs += 1;
                self.cost_usd += c;
            }
            _ if finished => {
                self.runs += 1;
                self.runs_without_cost += 1;
            }
            _ => {}
        }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskUsage {
    #[serde(default)]
    pub planning: Usage,
    #[serde(default)]
    pub dev: Usage,
    #[serde(default)]
    pub qa: Usage,
    /// The last counted total of each session a later run may resume, by session id. A CLI that
    /// resumes a session (Claude Code) reports the session's running total, so a resumed run
    /// counts only what it added. Absent in task files from before 3.3.8.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sessions: BTreeMap<String, f64>,
}

impl TaskUsage {
    pub fn is_empty(&self) -> bool {
        *self == TaskUsage::default()
    }

    /// Count `total`, the running total `session` reported, against what was counted for it
    /// before; returns the run's own cost. A session seen for the first time starts from 0, and
    /// a total below the last one (a run that ended at a limit reports 0) adds nothing.
    pub fn session_cost(&mut self, session: &str, total: f64) -> f64 {
        let before = self.sessions.get(session).copied().unwrap_or(0.0);
        self.sessions.insert(session.to_string(), total.max(before));
        (total - before).max(0.0)
    }

    /// Forget the totals of every session but these: the ones a later run may still resume.
    pub fn keep_sessions(&mut self, keep: &[&str]) {
        self.sessions.retain(|id, _| keep.contains(&id.as_str()));
    }

    /// The usage of a run of `kind` (subtask generation counts as planning).
    pub fn for_kind(&mut self, kind: RunKind) -> &mut Usage {
        match kind {
            RunKind::Plan | RunKind::SubtaskGen => &mut self.planning,
            RunKind::Dev => &mut self.dev,
            RunKind::Qa | RunKind::Checks => &mut self.qa,
        }
    }
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Task {
    pub schema: u32,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub created_at: i64,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub updated_at: i64,

    pub phase: Phase,
    pub agents: PhaseAgents,
    /// Stop for the user's answers and plan approval; otherwise planning runs straight through.
    #[serde(default)]
    pub require_plan_approval: bool,
    #[serde(default)]
    pub planning: Planning,
    /// Dev and QA subtasks, in execution order within each kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtasks: Vec<Subtask>,
    #[serde(default, skip_serializing_if = "Review::is_empty")]
    pub review: Review,
    /// What the agents' runs have cost so far, by phase.
    #[serde(default, skip_serializing_if = "TaskUsage::is_empty")]
    pub usage: TaskUsage,
    /// What the agents learned about the project, waiting for the task to be done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub learnings: Vec<PendingLearning>,

    /// The commit each repository's task branch started from, set when the worktrees are created.
    /// Its keys are the task's repositories; empty until then. The branch (`code-automata/<id>` in
    /// each repository) and worktree paths (`.code-automata/worktrees/<id>`, or `<id>/<repo>` in a
    /// workspace) follow from the id and are not stored.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub base_commits: BTreeMap<String, String>,
    /// The pull request of each repository that has one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pull_requests: BTreeMap<String, PullRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Run>,
}

impl Task {
    /// A new task in planning, with no run and no worktree yet. A blank title becomes the id.
    pub fn new(title: &str, description: &str, agents: impl Into<PhaseAgents>) -> Self {
        let now = now_ms();
        let id = format!("task-{now}-{}", random_base36(5));
        let title = if title.trim().is_empty() {
            id.clone()
        } else {
            title.trim().to_string()
        };
        Task {
            schema: SCHEMA,
            id,
            title,
            description: description.to_string(),
            created_at: now,
            updated_at: now,
            phase: Phase::Planning,
            agents: agents.into(),
            require_plan_approval: false,
            planning: Planning::default(),
            subtasks: Vec::new(),
            review: Review::default(),
            usage: TaskUsage::default(),
            learnings: Vec::new(),
            base_commits: BTreeMap::new(),
            pull_requests: BTreeMap::new(),
            run: None,
        }
    }

    pub fn subtask(&self, id: &str) -> Option<&Subtask> {
        self.subtasks.iter().find(|s| s.id == id)
    }

    pub fn subtask_mut(&mut self, id: &str) -> Option<&mut Subtask> {
        self.subtasks.iter_mut().find(|s| s.id == id)
    }

    pub fn subtasks_of(&self, kind: SubtaskKind) -> impl Iterator<Item = &Subtask> {
        self.subtasks.iter().filter(move |s| s.kind == kind)
    }

    /// True when the task has at least one subtask of `kind` and every one is done or skipped.
    pub fn all_finished(&self, kind: SubtaskKind) -> bool {
        let mut any = false;
        for s in self.subtasks_of(kind) {
            any = true;
            if !s.status.is_finished() {
                return false;
            }
        }
        any
    }

    /// The task's repositories (the keys of `base_commits`); none before its worktrees exist.
    pub fn repos(&self) -> impl Iterator<Item = &str> {
        self.base_commits.keys().map(String::as_str)
    }

    /// Have the task's worktrees been created?
    pub fn has_worktrees(&self) -> bool {
        !self.base_commits.is_empty()
    }

    /// The commit `repo`'s task branch started from.
    pub fn base_commit(&self, repo: &str) -> Option<&str> {
        self.base_commits.get(repo).map(String::as_str)
    }

    /// The checkpoint of the newest dev subtask that changed `repo`: the last work a squash puts in
    /// that repository's PR. None while no dev subtask has changed it.
    pub fn newest_dev_checkpoint(&self, repo: &str) -> Option<&str> {
        self.subtasks_of(SubtaskKind::Dev)
            .filter_map(|s| s.checkpoints.get(repo).map(String::as_str))
            .last()
    }

    /// The commit `repo`'s latest finished dev work was checkpointed at, or its base commit.
    pub fn last_dev_checkpoint(&self, repo: &str) -> Option<&str> {
        self.newest_dev_checkpoint(repo)
            .or_else(|| self.base_commit(repo))
    }

    /// The repositories some dev subtask has changed (whose last checkpoint is not the base).
    pub fn changed_repos(&self) -> Vec<&str> {
        self.repos()
            .filter(|r| {
                self.newest_dev_checkpoint(r)
                    .is_some_and(|c| Some(c) != self.base_commit(r))
            })
            .collect()
    }

    /// The repositories whose checks count: a one-repository task's repository always (as in
    /// 3.0), otherwise the ones some dev subtask changed.
    pub fn repos_to_check(&self) -> Vec<&str> {
        if self.base_commits.contains_key(ROOT_REPO) {
            vec![ROOT_REPO]
        } else {
            self.changed_repos()
        }
    }

    /// Did a check of a repository that counts fail without running (`Checks::cannot_run`)?
    pub fn checks_cannot_run(&self) -> bool {
        self.repos_to_check().iter().any(|r| {
            self.review
                .checks
                .get(*r)
                .is_some_and(|c| !c.passed && c.cannot_run)
        })
    }

    /// How the counted checks fail now, as a short stable text (FNV-1a of each failing
    /// repository's summary and output, timings left out: [`without_timings`]); `None` when none
    /// fails. Line numbers and counts stay, so a rework that moved the failure is progress.
    pub fn checks_fingerprint(&self) -> Option<String> {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut any = false;
        for r in self.repos_to_check() {
            let Some(c) = self.review.checks.get(r).filter(|c| !c.passed) else {
                continue;
            };
            any = true;
            let text = format!("{r}\n{}\n{}", c.summary, c.details.as_deref().unwrap_or(""));
            for b in without_timings(&text).bytes() {
                hash ^= u64::from(b);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        any.then(|| format!("{hash:016x}"))
    }

    /// Did a check of a repository that counts run past its time limit?
    pub fn checks_timed_out(&self) -> bool {
        self.repos_to_check().iter().any(|r| {
            self.review
                .checks
                .get(*r)
                .is_some_and(|c| !c.passed && c.timed_out)
        })
    }

    /// Did the checks of a repository that counts fail?
    pub fn checks_failed(&self) -> bool {
        self.repos_to_check()
            .iter()
            .any(|r| self.review.checks.get(*r).is_some_and(|c| !c.passed))
    }

    pub fn has_active_run(&self) -> bool {
        self.run.as_ref().is_some_and(|r| r.state.is_active())
    }

    /// What the task waits for the user to do now; `None` while an agent works, a run is halted
    /// (except for a login), or nothing is asked.
    pub fn attention(&self) -> Option<Attention> {
        if let Some(run) = self.run.as_ref().filter(|r| r.state == RunState::LoggedOut) {
            let provider = run
                .provider
                .unwrap_or_else(|| self.agents.for_kind(run.kind).provider);
            return Some(Attention::Login(provider));
        }
        // A diagram fix runs while the plan stays reviewable: it still waits for approval.
        let fixing = self.phase == Phase::Planning
            && self.planning.stage == PlanningStage::PlanReady
            && !self.planning.diagram_fix.is_empty();
        if self.run.is_some() && !fixing {
            return None;
        }
        match self.phase {
            Phase::Planning => match self.planning.stage {
                PlanningStage::Discussing
                    if self.require_plan_approval && self.planning.discussion.pending.is_none() =>
                {
                    Some(Attention::Reply)
                }
                PlanningStage::PlanReady
                    if (self.require_plan_approval || self.planning.hold)
                        && self.planning.revision.is_none() =>
                {
                    Some(Attention::PlanApproval)
                }
                _ => None,
            },
            Phase::AiReview if self.review.decision.is_some() => Some(Attention::Decision),
            Phase::HumanReview => Some(Attention::HumanReview),
            _ => None,
        }
    }

    /// The review round now running or last run: 1, plus one per rework subtask.
    pub fn review_round(&self) -> u32 {
        1 + u32::try_from(
            self.subtasks_of(SubtaskKind::Dev)
                .filter(|s| s.rework_round.is_some())
                .count(),
        )
        .unwrap_or(u32::MAX - 1)
    }

    pub fn finding(&self, id: &str) -> Option<&Finding> {
        self.review.findings.iter().find(|f| f.id == id)
    }

    pub fn finding_mut(&mut self, id: &str) -> Option<&mut Finding> {
        self.review.findings.iter_mut().find(|f| f.id == id)
    }

    /// The findings that send the work back to dev.
    pub fn open_fixes(&self) -> impl Iterator<Item = &Finding> {
        self.review.findings.iter().filter(|f| f.is_open_fix())
    }

    /// Hold a run's learnings: one line each, at most [`LEARNINGS_PER_RUN`] of them, none already
    /// held (or, `known`, already in the project memory); the task keeps the newest
    /// [`LEARNINGS_PER_TASK`] that are not written yet.
    pub fn add_learnings(&mut self, from: &str, learnings: &[String], known: &str) {
        let one_line = |s: &str| -> String {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(500)
                .collect()
        };
        let mut added = 0;
        for l in learnings {
            let text = one_line(l);
            if text.is_empty()
                || added == LEARNINGS_PER_RUN
                || self.learnings.iter().any(|p| p.text == text)
                || known
                    .lines()
                    .any(|line| line.trim_end().ends_with(&format!(": {text}")))
            {
                continue;
            }
            self.learnings.push(PendingLearning {
                text,
                from: from.to_string(),
                keep: true,
                written: false,
            });
            added += 1;
        }
        while self.learnings.iter().filter(|p| !p.written).count() > LEARNINGS_PER_TASK {
            if let Some(i) = self.learnings.iter().position(|p| !p.written) {
                self.learnings.remove(i);
            }
        }
    }

    /// The id the next finding gets.
    pub fn next_finding_id(&self) -> String {
        let n = self
            .review
            .findings
            .iter()
            .filter_map(|f| f.id.strip_prefix("F-")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        format!("F-{}", n + 1)
    }

    /// Structural checks run before every write.
    pub fn validate(&self) -> Result<()> {
        use CoreError::Invalid;
        validate_task_id(&self.id)?;
        if self.schema != SCHEMA {
            return Err(Invalid(format!("schema must be {SCHEMA}")));
        }
        if self.title.trim().is_empty() {
            return Err(Invalid("the title is empty".into()));
        }
        let mut seen = std::collections::HashSet::new();
        for s in &self.subtasks {
            if s.id.trim().is_empty() {
                return Err(Invalid("a subtask has an empty id".into()));
            }
            if !seen.insert(s.id.as_str()) {
                return Err(Invalid(format!("duplicate subtask id {:?}", s.id)));
            }
            match s.status {
                SubtaskStatus::Pending if s.finished_at.is_some() || !s.checkpoints.is_empty() => {
                    return Err(Invalid(format!(
                        "pending subtask {:?} has a finish time or checkpoint",
                        s.id
                    )));
                }
                SubtaskStatus::Done | SubtaskStatus::Skipped if s.finished_at.is_none() => {
                    return Err(Invalid(format!(
                        "finished subtask {:?} has no finish time",
                        s.id
                    )));
                }
                SubtaskStatus::Skipped if !s.checkpoints.is_empty() => {
                    return Err(Invalid(format!(
                        "skipped subtask {:?} has a checkpoint",
                        s.id
                    )));
                }
                _ => {}
            }
            if s.verdict.is_some() && (s.kind != SubtaskKind::Qa || s.status != SubtaskStatus::Done)
            {
                return Err(Invalid(format!(
                    "subtask {:?} has a verdict but is not a finished QA subtask",
                    s.id
                )));
            }
            for repo in s.checkpoints.keys().chain(&s.repos) {
                self.known_repo(repo, &format!("subtask {:?}", s.id))?;
            }
            if s.skipped_reason.is_some() && s.status != SubtaskStatus::Skipped {
                return Err(Invalid(format!(
                    "subtask {:?} has a skip reason but is not skipped",
                    s.id
                )));
            }
            if s.rework_round.is_some() && s.kind != SubtaskKind::Dev {
                return Err(Invalid(format!(
                    "rework subtask {:?} must be a dev subtask",
                    s.id
                )));
            }
        }
        for repo in self.base_commits.keys() {
            validate_repo_name(repo)?;
        }
        if self.base_commits.len() > 1 && self.base_commits.contains_key(ROOT_REPO) {
            return Err(Invalid(format!(
                "{ROOT_REPO:?} is the only repository of a one-repository task"
            )));
        }
        for repo in self.review.checks.keys() {
            self.known_repo(repo, "the checks")?;
        }
        self.validate_findings()?;
        for repo in self.pull_requests.keys() {
            self.known_repo(repo, "a pull request")?;
        }
        Discussion::check_tree(&self.planning.discussion.nodes)
            .map_err(|e| Invalid(format!("the planning discussion: {e}")))?;
        if let Some(run) = &self.run {
            self.validate_run(run)?;
            for repo in run.heads.keys() {
                self.known_repo(repo, "the run")?;
            }
        }
        Ok(())
    }

    fn validate_findings(&self) -> Result<()> {
        use CoreError::Invalid;
        let mut seen = std::collections::HashSet::new();
        for f in self
            .review
            .findings
            .iter()
            .chain(&self.planning.previous_findings)
        {
            if !f.id.starts_with("F-") || f.id[2..].parse::<u32>().is_err() {
                return Err(Invalid(format!("finding id {:?} is not F-<number>", f.id)));
            }
            if f.kind == FindingKind::Fix && f.scenario.trim().is_empty() {
                return Err(Invalid(format!("finding {} to fix has no scenario", f.id)));
            }
            if (f.status == FindingStatus::Duplicate) != f.duplicate_of.is_some() {
                return Err(Invalid(format!(
                    "finding {}: a duplicate, and only that, names the finding it repeats",
                    f.id
                )));
            }
        }
        for f in &self.review.findings {
            if !seen.insert(f.id.as_str()) {
                return Err(Invalid(format!("duplicate finding id {}", f.id)));
            }
        }
        for f in &self.review.findings {
            if let Some(of) = &f.duplicate_of
                && (of == &f.id || !seen.contains(of.as_str()))
            {
                return Err(Invalid(format!(
                    "finding {} repeats {of}, which is not another finding",
                    f.id
                )));
            }
        }
        for s in &self.subtasks {
            if s.kind == SubtaskKind::Dev && s.id == ENGINE_REVIEW_ID {
                return Err(Invalid(format!("{ENGINE_REVIEW_ID} must be a QA subtask")));
            }
            if let Some(id) = s.fixes.iter().find(|id| !seen.contains(id.as_str())) {
                return Err(Invalid(format!(
                    "subtask {:?} fixes {id}, which is not a finding",
                    s.id
                )));
            }
            if !s.fixes.is_empty() && s.rework_round.is_none() {
                return Err(Invalid(format!(
                    "only a rework subtask fixes findings ({:?})",
                    s.id
                )));
            }
        }
        if self.learnings.iter().filter(|l| !l.written).count() > LEARNINGS_PER_TASK {
            return Err(Invalid(format!(
                "a task holds at most {LEARNINGS_PER_TASK} learnings"
            )));
        }
        if self.review.decision.is_some() && (self.phase != Phase::AiReview || self.run.is_some()) {
            return Err(Invalid(
                "a review decision waits only in AI review, with no run".into(),
            ));
        }
        Ok(())
    }

    /// `repo` must be one of the task's repositories.
    fn known_repo(&self, repo: &str, owner: &str) -> Result<()> {
        if self.base_commits.contains_key(repo) {
            Ok(())
        } else {
            Err(CoreError::Invalid(format!(
                "{owner} names repository {repo:?}, which is not one of the task's"
            )))
        }
    }

    /// A run must belong to the task's phase, and a `dev`/`qa` run must point at a subtask of its
    /// kind that is still pending (or finished, once the run itself is done).
    fn validate_run(&self, run: &Run) -> Result<()> {
        use CoreError::Invalid;
        if (run.state == RunState::RateLimited) != run.resets_at.is_some() {
            return Err(Invalid(
                "a rate-limited run, and only that, has a reset time".into(),
            ));
        }
        if (run.reset_estimated || run.limit_scope.is_some()) && run.resets_at.is_none() {
            return Err(Invalid(
                "a reset estimate or limit scope needs a reset time".into(),
            ));
        }
        if run.kind.phase() != self.phase {
            return Err(Invalid(format!(
                "a {:?} run cannot belong to a task in {}",
                run.kind, self.phase
            )));
        }
        match (run.kind.subtask_kind(), &run.subtask_id) {
            (None, None) => Ok(()),
            (None, Some(sub)) => Err(Invalid(format!(
                "a {:?} run does not work on subtasks but points at {sub:?}",
                run.kind
            ))),
            (Some(_), None) => Err(Invalid(format!(
                "a {:?} run must point at a subtask",
                run.kind
            ))),
            (Some(kind), Some(sub)) => {
                let Some(subtask) = self.subtask(sub) else {
                    return Err(Invalid(format!(
                        "run points at subtask {sub:?}, which does not exist"
                    )));
                };
                if subtask.kind != kind {
                    return Err(Invalid(format!(
                        "a {:?} run points at {sub:?}, which is a {:?} subtask",
                        run.kind, subtask.kind
                    )));
                }
                if run.state != RunState::Done && subtask.status != SubtaskStatus::Pending {
                    return Err(Invalid(format!(
                        "an unfinished run points at {sub:?}, which is already {:?}",
                        subtask.status
                    )));
                }
                Ok(())
            }
        }
    }
}

/// `text` without what changes from run to run of the same failure: durations ("12.5 s",
/// "830ms", "Done in 2.31s.", "(1m 4s)"), clock times ("14:03:22") and ISO timestamps. Everything
/// else, line numbers and counts included, stays.
pub fn without_timings(text: &str) -> String {
    const UNITS: [&str; 12] = [
        "ms", "s", "sec", "secs", "second", "seconds", "m", "min", "mins", "minutes", "h", "µs",
    ];
    let bare = |w: &str| {
        w.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | '.' | ':'))
            .to_string()
    };
    let number =
        |w: &str| w.chars().next().is_some_and(|c| c.is_ascii_digit()) && w.parse::<f64>().is_ok();
    // "12.5s", "830ms", "1m": a number glued to a unit.
    let duration = |w: &str| UNITS.iter().any(|u| w.strip_suffix(u).is_some_and(number));
    // "14:03:22", "14:03:22.123", "2026-12-01T14:03:22Z": two digits after each colon, so a
    // position such as ESLint's "12:5" stays ("12:15" reads as a clock and is dropped; the message
    // beside it still tells failures apart).
    let clock = |w: &str| {
        let time = w.rsplit('T').next().unwrap_or(w).trim_end_matches('Z');
        let pieces: Vec<&str> = time.split(':').collect();
        let digits = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit());
        pieces.len() >= 2
            && digits(pieces[0])
            && pieces[0].len() <= 2
            && pieces[1..].iter().all(|p| {
                let whole = p.split('.').next().unwrap_or("");
                whole.len() == 2 && digits(whole)
            })
    };
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let mut kept = Vec::with_capacity(words.len());
        let mut i = 0;
        while i < words.len() {
            let w = bare(words[i]);
            let next = words.get(i + 1).map(|n| bare(n));
            if number(&w) && next.as_deref().is_some_and(|n| UNITS.contains(&n)) {
                i += 2;
                continue;
            }
            if duration(&w) || clock(&w) {
                i += 1;
                continue;
            }
            kept.push(words[i]);
            i += 1;
        }
        out.push_str(&kept.join(" "));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::without_timings;

    #[test]
    fn timings_go_and_everything_else_stays() {
        let same =
            |a: &str, b: &str| assert_eq!(without_timings(a), without_timings(b), "{a} / {b}");
        let differ =
            |a: &str, b: &str| assert_ne!(without_timings(a), without_timings(b), "{a} / {b}");
        same("error at x (took 12.5 s)", "error at x (took 3.1 s)");
        same("Done in 2.31s.", "Done in 0.4s.");
        same(
            "Duration 830ms (transform 12ms)",
            "Duration 1204ms (transform 9ms)",
        );
        same("[14:03:22] build failed", "[09:11:05] build failed");
        same(
            "at 2026-12-01T14:03:22Z: failed",
            "at 2026-12-01T09:00:01Z: failed",
        );
        differ(
            "src/a.ts(12,5): error TS2322",
            "src/a.ts(40,5): error TS2345",
        );
        differ("Tests: 3 failed, 10 passed", "Tests: 1 failed, 12 passed");
        differ("exit code 1", "exit code 2");
        differ(
            "  12:5  error  no-unused-vars",
            "  40:5  error  no-unused-vars",
        );
    }
}
