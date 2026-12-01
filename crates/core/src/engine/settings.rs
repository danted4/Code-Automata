//! Per-project engine settings: `.code-automata/settings.json`.
//!
//! A missing file means defaults. The file is strict like task files: unknown keys and any schema
//! other than 2 are refused, so a typo cannot silently fall back to a default (schema 1, from 3.0 to
//! 3.2, is converted on read).

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};
use crate::project::ProjectDir;
use crate::task::PrHost;

pub const SETTINGS_SCHEMA: u32 = 2;

/// One automated check: a shell command run in the task worktree.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckCommand {
    pub name: String,
    pub command: String,
}

/// Each field falls back to its default on its own, so setting one timeout leaves the rest.
/// Minutes may be fractional (`0.5` is 30 seconds).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Timeouts {
    /// No output for this long ends a run.
    pub idle_minutes: f64,
    /// A tool call open with no output for this long ends a run.
    pub tool_minutes: f64,
    /// Any single agent run longer than this is ended.
    pub total_minutes: f64,
    /// Any single check command longer than this fails.
    pub check_minutes: f64,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            idle_minutes: 10.0,
            tool_minutes: 30.0,
            total_minutes: 120.0,
            check_minutes: 10.0,
        }
    }
}

impl Timeouts {
    pub fn idle(&self) -> Duration {
        minutes(self.idle_minutes)
    }
    pub fn tool(&self) -> Duration {
        minutes(self.tool_minutes)
    }
    pub fn total(&self) -> Duration {
        minutes(self.total_minutes)
    }
    pub fn check(&self) -> Duration {
        minutes(self.check_minutes)
    }
}

fn minutes(m: f64) -> Duration {
    Duration::from_secs_f64(m * 60.0)
}

/// Replacements for the editable part of four prompts: the plan and subtasks templates, and the
/// methods the planning discussion and the engine review follow (the bundled grill and review
/// methods by default). The engine always adds its own answer rules and output instructions, so a
/// custom text cannot break parsing.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PromptOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtasks: Option<String>,
    /// How the planning discussion questions the user (`prompts::GRILL_METHOD` when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<String>,
    /// How the engine's own code review works (`prompts::REVIEW_METHOD` when unset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<String>,
}

/// A workspace's settings for one of its repositories.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepoSettings {
    /// Check commands run in this repository's worktree. `None`: the repository's own saved
    /// commands (from opening it on its own), else detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<CheckCommand>>,
    /// How this repository's pull requests are opened; `None` detects it from its `origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request_host: Option<PrHost>,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub schema: u32,
    /// Check commands. `None` means detect them from the worktree (see `checks::detect`); an empty
    /// list means run no checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<CheckCommand>>,
    #[serde(default = "default_concurrency")]
    pub max_concurrent_agents: u32,
    #[serde(default)]
    pub timeouts: Timeouts,
    /// Automatic rework rounds before the user is asked what to do with the open findings. `None`
    /// is the default ([`DEFAULT_REWORK_LIMIT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_limit: Option<u32>,
    /// Before resuming an interrupted dev subtask that left changes, ask a read-only agent whether
    /// the work is done, partial or broken.
    #[serde(default)]
    pub triage_on_resume: bool,
    #[serde(default, skip_serializing_if = "is_default_prompts")]
    pub prompts: PromptOverrides,
    /// How pull requests are opened. `None` means detect it from the `origin` remote; set it for
    /// a self-hosted GitLab whose address does not say "gitlab".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request_host: Option<PrHost>,
    /// A workspace's settings per repository, by folder name. `checks` and `pullRequestHost`
    /// above apply to a one-repository project only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repos: BTreeMap<String, RepoSettings>,
    /// The MCP servers this project's agents may use, by name; none by default. Claude Code,
    /// Codex and Gemini CLI get exactly these (the user's own servers stay out).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mcp_servers: crate::agent::mcp::McpServers,
    /// Give every prompt what earlier tasks learned about the project, and keep what this one
    /// learns (`.code-automata/memory.md`).
    #[serde(default = "yes")]
    pub use_project_memory: bool,
}

fn yes() -> bool {
    true
}

fn default_concurrency() -> u32 {
    12
}
/// Rework rounds when the project has not chosen a number.
pub const DEFAULT_REWORK_LIMIT: u32 = 5;

/// Turn a schema-1 file (3.0 to 3.2) into schema 2: its `reworkLimit` was always written, so a 2
/// (that version's default) is read as "not chosen" and gets today's default.
fn upgrade_v1(value: &mut serde_json::Value) {
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    if obj.get("schema").and_then(serde_json::Value::as_u64) != Some(1) {
        return;
    }
    obj.insert("schema".into(), SETTINGS_SCHEMA.into());
    if obj.get("reworkLimit").and_then(serde_json::Value::as_u64) == Some(2) {
        obj.remove("reworkLimit");
    }
}

impl Settings {
    /// The rework rounds allowed before the user decides.
    pub fn rework_limit(&self) -> u32 {
        self.rework_limit.unwrap_or(DEFAULT_REWORK_LIMIT)
    }
}
fn is_default_prompts(p: &PromptOverrides) -> bool {
    *p == PromptOverrides::default()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema: SETTINGS_SCHEMA,
            checks: None,
            max_concurrent_agents: default_concurrency(),
            timeouts: Timeouts::default(),
            rework_limit: None,
            triage_on_resume: false,
            prompts: PromptOverrides::default(),
            pull_request_host: None,
            mcp_servers: BTreeMap::new(),
            use_project_memory: true,
            repos: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn path(project: &ProjectDir) -> std::path::PathBuf {
        project.state_dir().join("settings.json")
    }

    /// The project's settings, or defaults when there is no file.
    pub async fn load(project: &ProjectDir) -> Result<Settings> {
        Ok(Self::load_reporting(project).await?.0)
    }

    /// [`Settings::load`], also returning the saved MCP servers and variables today's rules refuse
    /// and that were left out (still in the file until the next save).
    pub async fn load_reporting(
        project: &ProjectDir,
    ) -> Result<(Settings, Vec<crate::agent::mcp::McpDropped>)> {
        Self::load_file(Self::path(project)).await
    }

    /// The settings saved in a repository's own `.code-automata/` (from opening it on its own),
    /// for a workspace's fallback check commands. A missing or unreadable file gives `None`.
    pub async fn load_repo_own(main_checkout: &std::path::Path) -> Option<Settings> {
        let path = main_checkout.join(".code-automata").join("settings.json");
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return None;
        }
        match Self::load_file(path).await {
            Ok((s, _)) => Some(s),
            Err(e) => {
                log::warn!("ignoring a repository's own settings: {e}");
                None
            }
        }
    }

    /// The pull request host setting for `repo` (a task file's repository key).
    pub fn pull_request_host_for(&self, repo: &str) -> Option<PrHost> {
        if repo == crate::util::ROOT_REPO {
            self.pull_request_host
        } else {
            self.repos.get(repo).and_then(|r| r.pull_request_host)
        }
    }

    async fn load_file(
        path: std::path::PathBuf,
    ) -> Result<(Settings, Vec<crate::agent::mcp::McpDropped>)> {
        let bytes = match tokio::fs::read(&path).await {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Settings::default(), Vec::new()));
            }
            Err(e) => return Err(CoreError::Io { path, source: e }),
        };
        let corrupt = |source| CoreError::Corrupt {
            path: path.clone(),
            source,
        };
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(corrupt)?;
        upgrade_v1(&mut value);
        let mut settings: Settings = serde_json::from_value(value).map_err(corrupt)?;
        // Rules stricter than when the file was saved must not lock the project out: what they
        // refuse is left out (and dropped from the file at the next save).
        let dropped = crate::agent::mcp::drop_unusable(&mut settings.mcp_servers);
        if !dropped.is_empty() {
            log::warn!(
                "{}: MCP settings no longer allowed were left out: {}",
                path.display(),
                dropped
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        settings.validate()?;
        Ok((settings, dropped))
    }

    pub async fn save(&self, project: &ProjectDir) -> Result<()> {
        self.validate()?;
        project.ensure_git_exclude().await?;
        crate::store::write_json_atomic(&Self::path(project), self).await
    }

    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(CoreError::Invalid(format!("settings: {m}")));
        if self.schema != SETTINGS_SCHEMA {
            return bad(&format!("schema must be {SETTINGS_SCHEMA}"));
        }
        if self.max_concurrent_agents == 0 {
            return bad("maxConcurrentAgents must be at least 1");
        }
        let t = self.timeouts;
        let ok = |m: f64| m.is_finite() && m > 0.0 && m <= 24.0 * 60.0;
        if ![
            t.idle_minutes,
            t.tool_minutes,
            t.total_minutes,
            t.check_minutes,
        ]
        .into_iter()
        .all(ok)
        {
            return bad("timeouts must be more than 0 and at most 24 hours");
        }
        let incomplete = |checks: &Option<Vec<CheckCommand>>| {
            checks.as_ref().is_some_and(|checks| {
                checks
                    .iter()
                    .any(|c| c.name.trim().is_empty() || c.command.trim().is_empty())
            })
        };
        if incomplete(&self.checks) || self.repos.values().any(|r| incomplete(&r.checks)) {
            return bad("every check needs a name and a command");
        }
        for name in self.repos.keys() {
            if name == crate::util::ROOT_REPO || crate::util::validate_repo_name(name).is_err() {
                return bad(&format!("{name:?} is not a repository folder name"));
            }
        }
        if let Err(e) = crate::agent::mcp::validate_servers(&self.mcp_servers) {
            return bad(&e);
        }
        Ok(())
    }
}
