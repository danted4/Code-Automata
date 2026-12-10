//! Running agent CLIs.
//!
//! One uniform interface over Claude Code, Cursor, Amp and the scripted mock: start a run in a
//! worktree, stream what the agent does, stop it, resume its session, and learn how it ended.
//!
//! How a run ended comes only from the provider's final `result` event, never from the exit code:
//! Amp exits 0 when killed, and every CLI reports "success" for a turn whose tool calls were all
//! refused. A run with no `result` event crashed, timed out or was stopped.

pub mod amp;
pub mod auth;
pub mod claude;
pub mod codex;
pub mod cursor;
pub mod env;
pub mod gemini;
pub mod limits;
pub mod login;
pub mod mcp;
pub mod mock;
pub mod models;
pub mod preflight;
pub mod process;
pub mod stream_json;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use env::Binaries;
pub use process::{RunningAgent, Stopper};

use crate::error::Result;
use crate::task::{AgentConfig, Provider};

/// Everything needed to start (or resume) one agent run.
#[derive(Debug, Clone)]
pub struct RunRequest {
    /// The task's agent settings: provider, model, mode, options.
    pub agent: AgentConfig,
    /// Working directory: the task worktree.
    pub cwd: PathBuf,
    /// Sent on stdin, never as an argument, so it never shows in a process list.
    pub prompt: String,
    /// Provider session id to continue instead of starting a new session.
    pub resume: Option<String>,
    /// What the agent may do. The engine resets the worktree after `Review` and `ReadOnly` runs,
    /// so a provider that cannot enforce the limit still cannot leave changes behind.
    pub access: Access,
    /// JSON Schema for the final answer, honoured by providers with structured output.
    pub json_schema: Option<Value>,
    /// The only MCP servers the agent may use (the project's allowlist); none when empty. Claude
    /// Code, Codex and Gemini CLI are held to it; Cursor and Amp load their own configuration.
    pub mcp_servers: mcp::McpServers,
    pub max_turns: Option<u32>,
    /// Raw stdout lines, stderr and the outcome are appended here as NDJSON.
    pub log_path: PathBuf,
    /// A folder put first on the agent's `PATH`: the Node version the project asks for.
    pub path_prefix: Option<PathBuf>,
    /// Stop the run if it produces no output for this long. Replaced by `tool_timeout` while a
    /// tool call is open, since CLIs print nothing while a command runs.
    pub idle_timeout: Option<Duration>,
    /// Stop the run if a tool call stays open with no output for this long (a dev server, a
    /// command waiting on input, or a call whose result never arrives).
    pub tool_timeout: Option<Duration>,
    /// Stop the run if it takes longer than this in total.
    pub total_timeout: Option<Duration>,
    /// How long a CLI may linger after printing its final result before it is ended.
    pub result_grace: Duration,
    /// How long `stop()` and timeouts wait after SIGTERM before SIGKILL.
    pub kill_grace: Duration,
}

impl RunRequest {
    pub fn new(
        agent: AgentConfig,
        cwd: impl Into<PathBuf>,
        prompt: impl Into<String>,
        log_path: impl Into<PathBuf>,
    ) -> Self {
        RunRequest {
            agent,
            cwd: cwd.into(),
            prompt: prompt.into(),
            resume: None,
            access: Access::Full,
            json_schema: None,
            mcp_servers: mcp::McpServers::new(),
            max_turns: None,
            log_path: log_path.into(),
            path_prefix: None,
            idle_timeout: None,
            total_timeout: None,
            tool_timeout: Some(Duration::from_secs(30 * 60)),
            result_grace: Duration::from_secs(10),
            kill_grace: Duration::from_secs(5),
        }
    }
}

/// How much an agent run may do.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Dev work: edit files and run commands.
    #[default]
    Full,
    /// QA and triage: run commands and tests, but no editing tools.
    Review,
    /// Planning: read files only.
    ReadOnly,
}

/// What the agent is doing, in provider-independent form.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
    /// The provider session id, as soon as it is known.
    Session {
        id: String,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        is_error: bool,
        summary: String,
    },
    Stderr {
        line: String,
    },
    /// Always the last event of a run, sent exactly once.
    Finished {
        // Boxed: the outcome is much larger than every other event.
        outcome: Box<Outcome>,
    },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum OutcomeKind {
    /// The provider reported success.
    Completed,
    /// The provider reported an error (including hitting the turn limit).
    AgentError { message: String },
    /// Stopped by `Stopper::stop`.
    Stopped,
    /// Killed after the idle or total timeout.
    TimedOut,
    /// Exited without a final `result` event.
    Crashed { exit_code: Option<i32> },
    /// The CLI's subscription hit its usage limit. `resets_at` (seconds since the epoch) is when
    /// the CLI said it resets, if it did.
    RateLimited {
        #[cfg_attr(feature = "ts", ts(as = "Option<f64>"))]
        resets_at: Option<i64>,
        message: String,
        /// Whom else the limit holds back.
        scope: limits::LimitScope,
    },
    /// The CLI is not logged in, or its login expired: the user logs in and resumes.
    LoggedOut { message: String },
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    #[serde(flatten)]
    pub kind: OutcomeKind,
    pub session_id: Option<String>,
    /// The provider's final answer, or the concatenated text if it gave none.
    pub final_text: String,
    /// The schema-validated answer, for providers with structured output.
    pub structured: Option<Value>,
    pub turns: Option<u32>,
    /// The cost the CLI reported: for Claude Code, the session's running total.
    pub cost_usd: Option<f64>,
    /// What the run itself cost, when that differs from `cost_usd` (a resumed Claude Code
    /// session); set by the engine as it counts the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_cost_usd: Option<f64>,
    /// Tool calls the CLI's permission check refused; absent in logs from before 3.3.8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub denials: Vec<Denial>,
    /// What the run left running outside its process group, stopped when it ended
    /// (`proc::stop_escaped`), each with what became of it: "node serve.js (pid 4121): stopped",
    /// or that it could not be checked again and so was not stopped.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_running: Vec<String>,
}

impl Outcome {
    pub fn is_completed(&self) -> bool {
        self.kind == OutcomeKind::Completed
    }
}

/// What a provider can guarantee.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    /// `Access::ReadOnly` is enforced by the CLI, not just requested in the prompt.
    pub enforced_read_only: bool,
    /// `Access::Review` (no edits, commands allowed) is enforced by the CLI. No provider can: a
    /// shell can always change files. The engine discards a review run's changes afterwards in
    /// every case, so nothing depends on this being true.
    pub enforced_review: bool,
    /// `json_schema` is honoured and the answer arrives validated in `Outcome::structured`.
    pub structured_output: bool,
    /// `resume` continues the previous session.
    pub resume: bool,
    /// A resumed session takes the model (and effort) the run passes; Amp's thread keeps the ones
    /// it started with, so a changed model needs a fresh one.
    pub model_on_resume: bool,
}

pub fn capabilities(provider: Provider) -> Capabilities {
    match provider {
        Provider::Claude => Capabilities {
            enforced_read_only: true,
            // Edit and Write are disallowed, but Bash can still change files (`sed -i`).
            enforced_review: false,
            structured_output: true,
            resume: true,
            model_on_resume: true,
        },
        Provider::Cursor => Capabilities {
            enforced_read_only: true,
            enforced_review: false,
            structured_output: false,
            resume: true,
            model_on_resume: true,
        },
        Provider::Amp => Capabilities {
            enforced_read_only: false,
            enforced_review: false,
            structured_output: false,
            resume: true,
            model_on_resume: false,
        },
        Provider::Codex => Capabilities {
            // The read-only OS sandbox.
            enforced_read_only: true,
            enforced_review: false,
            structured_output: true,
            resume: true,
            model_on_resume: true,
        },
        Provider::Gemini => Capabilities {
            // Headless, a tool that needs approval is refused.
            enforced_read_only: true,
            enforced_review: false,
            structured_output: false,
            resume: true,
            model_on_resume: true,
        },
        Provider::Mock => Capabilities {
            enforced_read_only: false,
            enforced_review: false,
            structured_output: true,
            resume: true,
            model_on_resume: true,
        },
    }
}

/// The CLI's name as the user knows it.
pub fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude Code",
        Provider::Cursor => "Cursor",
        Provider::Amp => "Amp",
        Provider::Codex => "Codex",
        // Google ended Gemini CLI's free Google sign-in for individuals (November 2026): it works
        // with an API key, Vertex AI or a company plan, and has had no live run here.
        Provider::Gemini => "Gemini (experimental)",
        Provider::Mock => "Mock",
    }
}

/// The CLI's name in a sentence ("Gemini is logged out"), without the offer's "(experimental)".
pub fn short_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Gemini => "Gemini",
        other => provider_label(other),
    }
}

/// The order providers are offered in the app. Mock is left out; it exists for tests and dev
/// builds only.
pub const APP_PROVIDERS: [Provider; 5] = [
    Provider::Claude,
    Provider::Codex,
    Provider::Gemini,
    Provider::Cursor,
    Provider::Amp,
];

/// A process to spawn, built by a provider from a [`RunRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Variables removed from the inherited environment.
    pub env_remove: Vec<String>,
    /// Variables set (after removal).
    pub env_set: Vec<(String, String)>,
    /// Written to stdin, which is then closed.
    pub stdin: String,
    /// Known before the process starts (Claude, Gemini and the mock take the id we choose).
    pub session_id: Option<String>,
    /// Files the run needs (an MCP config, a schema), written readable only by the user before it
    /// starts and deleted when it ends. Kept beside the run log, outside every worktree.
    pub files: Vec<mcp::RunFile>,
}

/// The final `result` event, as each parser reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ResultInfo {
    pub subtype: Option<String>,
    pub is_error: bool,
    pub text: Option<String>,
    pub session_id: Option<String>,
    pub structured: Option<Value>,
    pub turns: Option<u32>,
    pub cost_usd: Option<f64>,
    /// The run ended because the CLI's usage limit was reached (see `limits`).
    pub rate_limit: Option<limits::RateLimit>,
    /// The run ended because the CLI is not logged in (see `auth`); a usage limit wins.
    pub logged_out: bool,
    /// Tool calls the CLI's permission check refused (Claude Code reports them).
    pub denials: Vec<Denial>,
}

/// A tool call the CLI's permission check refused (Claude Code's `permission_denials`): the tool
/// and its telling input (a command, a path), cut short.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Denial {
    pub tool: String,
    pub input: String,
}

impl ResultInfo {
    /// Success means the provider said so in both ways it can: no error flag, and a success
    /// subtype (or no subtype, for providers that send none).
    pub fn succeeded(&self) -> bool {
        !self.is_error && self.subtype.as_deref().is_none_or(|s| s == "success")
    }
}

/// One parsed stdout line.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Event(AgentEvent),
    Result(ResultInfo),
}

/// Turns a provider's stdout lines into events.
pub trait LineParser: Send + std::fmt::Debug {
    fn parse(&mut self, line: &str) -> Vec<Parsed>;

    /// Called once the output ended without a result: a CLI that reports some failures only on
    /// stderr or in a non-final error line (a usage limit) can still give one. `stderr_tail` is
    /// the run's last stderr lines.
    fn finish(&mut self, _stderr_tail: &[String]) -> Option<ResultInfo> {
        None
    }
}

/// The model and the mode (effort) a run's command line actually carries, as its log records
/// them. Amp takes either only for a new thread, a model winning over a mode; Cursor and Gemini
/// take no mode. The mock (tests only) is logged as asked, though its command carries neither,
/// so tests can check what a run asked for.
pub fn passed_model_and_mode(req: &RunRequest) -> (Option<&str>, Option<&str>) {
    let model = req.agent.model.as_deref();
    let mode = req.agent.mode.as_deref();
    match req.agent.provider {
        Provider::Amp if req.resume.is_some() => (None, None),
        Provider::Amp if model.is_some() => (model, None),
        Provider::Cursor | Provider::Gemini => (model, None),
        _ => (model, mode),
    }
}

/// Whether the CLI's reported cost is a resumed session's running total, not the run's own:
/// Claude Code's is (its cost ledger is restored on `--resume`), and the mock plays Claude Code.
/// Every other CLI reports none today; one that starts to is counted per run.
pub fn reports_session_total(provider: Provider) -> bool {
    matches!(provider, Provider::Claude | Provider::Mock)
}

/// Build the command for `req` and its parser.
pub fn command_for(
    req: &RunRequest,
    bins: &Binaries,
) -> Result<(CommandSpec, Box<dyn LineParser>)> {
    // A recorded demo: the mock agent plays this CLI's tasks.
    if bins.stand_in() == Some(req.agent.provider) {
        return Ok((
            mock::command(req, bins)?,
            Box::new(stream_json::StreamJson::default()),
        ));
    }
    match req.agent.provider {
        Provider::Claude => Ok((
            claude::command(req, bins)?,
            Box::new(stream_json::StreamJson::default()),
        )),
        Provider::Cursor => Ok((
            cursor::command(req, bins)?,
            Box::new(cursor::CursorParser::default()),
        )),
        Provider::Amp => Ok((
            amp::command(req, bins)?,
            Box::new(stream_json::StreamJson::amp()),
        )),
        Provider::Codex => Ok((
            codex::command(req, bins)?,
            Box::new(codex::CodexParser::default()),
        )),
        Provider::Gemini => Ok((
            gemini::command(req, bins)?,
            Box::new(gemini::GeminiParser::default()),
        )),
        Provider::Mock => Ok((
            mock::command(req, bins)?,
            Box::new(stream_json::StreamJson::default()),
        )),
    }
}

/// Start a run. Events arrive on the returned handle; the last one is always `Finished`.
pub async fn start(req: RunRequest, bins: &Binaries) -> Result<RunningAgent> {
    let (spec, parser) = command_for(&req, bins)?;
    process::spawn(spec, parser, &req, bins).await
}

/// Options are untyped JSON; these read them leniently.
pub(crate) fn option_str<'a>(agent: &'a AgentConfig, key: &str) -> Option<&'a str> {
    agent.options.get(key).and_then(Value::as_str)
}

pub(crate) fn option_bool(agent: &AgentConfig, key: &str) -> bool {
    agent
        .options
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}
