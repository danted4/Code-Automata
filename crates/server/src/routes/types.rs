//! Request and response bodies that are not core types.

use std::path::PathBuf;

use ca_core::agent::preflight::Preflight;
use ca_core::engine::settings::Settings;
use ca_core::{Phase, PhaseAgents, Provider};
use serde::{Deserialize, Serialize};

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenProjectRequest {
    pub path: PathBuf,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenProjectResponse {
    /// The project folder: a repository root, or a workspace folder.
    pub root: PathBuf,
    pub kind: ca_core::project::ProjectKind,
    /// The repositories: `["."]` for a repository, the folder names in a workspace.
    pub repos: Vec<String>,
    /// Tasks that could not be reconciled when the project was opened, with why.
    pub reconcile_problems: Vec<String>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub provider: Provider,
    pub label: String,
    pub preflight: Preflight,
    /// The command that logs this CLI in, from the file found (for a plain browser to show and
    /// copy; the app runs it in a terminal). None when no file was found or it needs no login.
    pub login: Option<String>,
}

/// The CLI file the user chose for an agent, if any (kept per machine, not per project).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPath {
    pub provider: Provider,
    pub label: String,
    pub path: Option<PathBuf>,
}

/// `PUT /api/cli-paths/:provider`: the file to use, or `null` to find it again.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChooseCliRequest {
    pub path: Option<PathBuf>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateTaskRequest {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// The agent of each phase.
    pub agents: PhaseAgents,
    #[serde(default)]
    pub require_plan_approval: bool,
    /// Start planning at once (the default).
    #[serde(default = "yes")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub start: bool,
}

fn yes() -> bool {
    true
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MoveRequest {
    pub to: Phase,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyRequest {
    /// The user's reply in the planning discussion.
    pub text: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedbackRequest {
    pub feedback: String,
}

/// A finding the user accepts as it is at a review decision.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptedFinding {
    pub id: String,
    #[serde(default)]
    pub note: String,
}

/// "One more round": the findings accepted as they are; every other open one goes back to dev.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionRoundRequest {
    #[serde(default)]
    pub accept: Vec<AcceptedFinding>,
    /// For dev, with the findings sent back.
    #[serde(default)]
    pub note: String,
}

/// "Accept as is": every open finding to fix, with one note.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcceptAllRequest {
    #[serde(default)]
    pub note: String,
}

/// The plan's Mermaid diagrams the page could not draw.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixDiagramsRequest {
    pub blocks: Vec<ca_core::task::DiagramError>,
}

/// Keep or drop one of a task's learnings, named by its text.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LearningChoice {
    pub text: String,
    pub keep: bool,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LearningsRequest {
    pub choices: Vec<LearningChoice>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanRequest {
    pub plan: String,
}

/// The editable part of the four prompts a user can change, as shipped.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptDefaults {
    pub plan: String,
    pub subtasks: String,
    /// The planning discussion's method (the bundled grill).
    pub discussion: String,
    /// The engine review's method.
    pub review: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsResponse {
    pub settings: Settings,
    pub prompt_defaults: PromptDefaults,
    /// Each repository's check commands as a task would run them, and where they come from.
    pub repo_checks: Vec<ca_core::engine::RepoChecks>,
    /// Saved MCP servers and variables today's rules refuse, left out until the next save.
    pub mcp_dropped: Vec<ca_core::agent::mcp::McpDropped>,
}

/// `PUT /api/memory`: the project memory's new text.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveMemoryRequest {
    pub text: String,
    /// The text the edit started from (see `Engine::save_memory`).
    pub base: String,
}
