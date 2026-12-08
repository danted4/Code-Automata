//! The run engine: drives tasks through planning, dev, checks, QA and human review, and keeps one
//! durable record of where each task is, so closing, crashing or pausing the app never loses the
//! place.
//!
//! * [`step::next_step`] decides what happens next from the task file alone.
//! * The driver ([`driver`]) executes one step at a time and writes each result, plus the next state,
//!   in a single store update.
//! * Opening a project takes an exclusive lock ([`lock`]) and reconciles runs left behind by a
//!   previous process ([`reconcile`]).
//! * Nothing starts on its own after a restart: interrupted tasks wait for the user's Resume. The
//!   one exception is a run waiting out its CLI's usage limit (`rate_limited`): it resumes at its
//!   reset time, also after a restart, once its project is open again ([`limits`]).

pub mod checks;
pub mod diagrams;
pub mod discussion;
pub mod driver;
pub mod extract;
pub mod limits;
pub mod lock;
pub mod memory;
pub mod node_pin;
pub mod output;
pub mod pr;
pub mod prompts;
pub mod reconcile;
pub mod runlog;
pub mod settings;
pub mod skills;
pub mod step;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};

use tokio::sync::{Semaphore, broadcast, watch};

use crate::agent::{AgentEvent, Binaries, Stopper};
use crate::error::{CoreError, Result};
use crate::git::{self, DeleteOptions, Worktrees};
use crate::project::ProjectDir;
use crate::store::TaskStore;
use crate::task::{Phase, PhaseAgents, PlanningStage, RunKind, RunState, SubtaskStatus, Task};
use crate::transitions::Mover;
use crate::util::{now_ms, random_base36};

use self::limits::{Limit, LimitScope, RateLimits, WakeTiming, model_family, now_secs};
use self::lock::ProjectLock;
use self::settings::Settings;

/// Something the UI may want to redraw.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// The task file changed.
    TaskChanged { task_id: String },
    /// An agent working on the task did something.
    Agent {
        task_id: String,
        run_id: String,
        /// The run log the event is written to (`RunLogInfo::name`): one run can write several
        /// (triage, the step, a repair turn), each numbering its events from 1.
        log: String,
        /// The event's number in its run log (1-based), the same as the log line's `seq`.
        seq: u64,
        event: AgentEvent,
    },
    /// The task's driver stopped on an error that has no run to record it on (for example an
    /// engine bug). Shown to the user; the task file is unchanged.
    Error { task_id: String, message: String },
}

/// Why a driver is being asked to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Halt {
    /// The user paused: the run becomes `paused`.
    Pause,
    /// The app is closing (or the task is being deleted): the run becomes `interrupted`.
    Shutdown,
}

/// What the engine keeps about a task whose driver is running.
pub(crate) struct Control {
    pub halt: watch::Sender<Option<Halt>>,
    pub stopper: StdMutex<Option<Stopper>>,
    pub finished: watch::Sender<bool>,
    /// A command arrived while the driver was on its way out; it must look again before leaving.
    pub rerun: AtomicBool,
}

impl Control {
    fn request(&self, halt: Halt) {
        // send_replace, not send: send drops the value when nobody has subscribed, and the
        // driver reads it through the sender.
        self.halt.send_replace(Some(halt));
        if let Some(s) = self
            .stopper
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            s.stop();
        }
    }

    /// Resolves once a halt has been requested.
    pub async fn halted(&self) {
        let mut rx = self.halt.subscribe();
        loop {
            if rx.borrow_and_update().is_some() {
                return;
            }
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    pub fn halt_requested(&self) -> Option<Halt> {
        *self.halt.borrow()
    }
}

pub(crate) struct Inner {
    pub project: ProjectDir,
    pub store: TaskStore,
    pub bins: Binaries,
    pub settings: StdMutex<Settings>,
    pub boot_id: String,
    pub agents: Arc<Semaphore>,
    pub drivers: StdMutex<HashMap<String, Arc<Control>>>,
    pub events: broadcast::Sender<EngineEvent>,
    /// Serialises pull-request creation per task.
    pub pr_locks: StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Which CLIs are rate-limited, shared with every other open project.
    pub limits: Arc<RateLimits>,
    pub timing: WakeTiming,
    /// Rate-limited tasks waiting to resume: the reset time each waits for, and its timer.
    wakeups: StdMutex<HashMap<String, (i64, tokio::task::AbortHandle)>>,
    /// The engine is shutting down: timers must not start anything.
    closing: AtomicBool,
    /// Serialises changes to the project memory.
    pub memory_lock: tokio::sync::Mutex<()>,
    /// Saved MCP servers and variables today's rules refuse, left out when the settings were read
    /// at open; cleared by the next save, which removes them from the file.
    pub mcp_dropped: StdMutex<Vec<crate::agent::mcp::McpDropped>>,
    _lock: ProjectLock,
}

impl Inner {
    pub fn settings(&self) -> Settings {
        self.settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn emit(&self, event: EngineEvent) {
        // Errors also go to the log (the desktop app's log file), since nobody may be watching.
        if let EngineEvent::Error { task_id, message } = &event {
            log::error!("task {task_id}: {message}");
        }
        let _ = self.events.send(event);
    }

    pub async fn update<F>(&self, id: &str, change: F) -> Result<Task>
    where
        F: FnOnce(&mut Task) -> Result<()>,
    {
        let task = self.store.update(id, change).await?;
        self.emit(EngineEvent::TaskChanged {
            task_id: id.to_string(),
        });
        Ok(task)
    }

    fn control(&self, id: &str) -> Option<Arc<Control>> {
        self.drivers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(id)
            .cloned()
    }

    /// The folder the task's agents run in (see [`git::task_dir`]).
    pub fn task_dir(&self, id: &str) -> Result<std::path::PathBuf> {
        git::task_dir(&self.project, id)
    }

    /// Worktree operations on one repository of the project.
    pub fn repo_worktrees(&self, repo: &str) -> Result<Worktrees> {
        Worktrees::for_repo(&self.project, repo)
    }

    /// The task's repositories with their worktree paths, in name order. Empty before the
    /// worktrees exist.
    pub fn task_worktrees(&self, task: &Task) -> Result<Vec<RepoWorktree>> {
        task.repos()
            .map(|repo| {
                Ok(RepoWorktree {
                    repo: repo.to_string(),
                    path: self.repo_worktrees(repo)?.path_for(&task.id)?,
                })
            })
            .collect()
    }

    /// The repositories a new task gets: every repository of the project.
    pub fn project_repos(&self) -> Vec<String> {
        self.project
            .repos()
            .iter()
            .map(|r| r.name.clone())
            .collect()
    }

    async fn load(&self, id: &str) -> Result<Task> {
        self.store
            .load(id)
            .await?
            .ok_or_else(|| CoreError::TaskNotFound(id.to_string()))
    }

    /// Make sure a driver will look at the task's current state. If one is running (possibly on
    /// its way out after deciding to wait), it is told to look again before it leaves; the check
    /// and the leaving happen under the same lock, so no request is lost.
    fn spawn_driver(self: &Arc<Self>, id: &str) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let mut drivers = self.drivers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = drivers.get(id) {
            existing.rerun.store(true, Ordering::SeqCst);
            return;
        }
        let (halt, _) = watch::channel(None);
        let (finished, _) = watch::channel(false);
        let control = Arc::new(Control {
            halt,
            stopper: StdMutex::new(None),
            finished,
            rerun: AtomicBool::new(false),
        });
        drivers.insert(id.to_string(), control.clone());
        drop(drivers);
        let inner = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            loop {
                // In its own task, so a panic is caught here instead of leaving the driver
                // registered forever with its run marked running.
                let run = tokio::spawn({
                    let inner = inner.clone();
                    let id = id.clone();
                    let control = control.clone();
                    async move { driver::drive(inner, &id, &control).await }
                });
                if let Err(e) = run.await {
                    let message = format!("the engine stopped unexpectedly: {e}");
                    driver::record_failure(&inner, &id, &message).await;
                    inner.emit(EngineEvent::Error {
                        task_id: id.clone(),
                        message,
                    });
                }
                // A run that stopped on its CLI's usage limit resumes on its own at the reset.
                if let Ok(Some(task)) = inner.store.load(&id).await
                    && let Some(run) = &task.run
                    && run.state == RunState::RateLimited
                    && let Some(at) = run.resets_at
                {
                    inner.schedule_wakeup(&id, at);
                }
                let mut drivers = inner.drivers.lock().unwrap_or_else(|p| p.into_inner());
                if control.rerun.swap(false, Ordering::SeqCst) && control.halt_requested().is_none()
                {
                    continue;
                }
                drivers.remove(&id);
                break;
            }
            control.finished.send_replace(true);
        });
    }

    /// Resume the task at `resets_at` (plus the grace), if its run is still the rate-limited one
    /// waiting for that time. Replaces any earlier timer for the task.
    fn schedule_wakeup(self: &Arc<Self>, id: &str, resets_at: i64) {
        let mut wakeups = self.wakeups.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((at, timer)) = wakeups.get(id) {
            if *at == resets_at && !timer.is_finished() {
                return;
            }
            timer.abort();
        }
        // The timer holds only a weak reference: a waiting task must never keep a closed
        // project's engine (and its lock) alive.
        let weak = Arc::downgrade(self);
        let task_id = id.to_string();
        let due_ms = resets_at * 1000 + i64::try_from(self.timing.grace.as_millis()).unwrap_or(0);
        let tick = self.timing.tick;
        let timer = tokio::spawn(async move {
            loop {
                let left = u64::try_from(due_ms - now_ms()).unwrap_or(0);
                if left == 0 {
                    break;
                }
                tokio::time::sleep(tick.min(std::time::Duration::from_millis(left))).await;
                if weak.strong_count() == 0 {
                    return;
                }
            }
            if let Some(inner) = weak.upgrade() {
                inner.wake(&task_id, resets_at).await;
            }
        });
        wakeups.insert(id.to_string(), (resets_at, timer.abort_handle()));
    }

    /// Stop waiting to resume the task on its own.
    fn cancel_wakeup(&self, id: &str) {
        if let Some((_, timer)) = self
            .wakeups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id)
        {
            timer.abort();
        }
    }

    /// The reset time came: resume the task if its run is still waiting for exactly that time (a
    /// pause, a manual resume or an edit in between leaves it alone). The check and the change
    /// are one update, so a pause cannot be undone by a timer that fired at the same moment.
    async fn wake(self: &Arc<Self>, id: &str, resets_at: i64) {
        {
            let mut wakeups = self.wakeups.lock().unwrap_or_else(|p| p.into_inner());
            if wakeups.get(id).is_some_and(|(at, _)| *at == resets_at) {
                wakeups.remove(id);
            }
        }
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let mut woke = false;
        let _ = self
            .update(id, |t| {
                if t.run.as_ref().is_some_and(|r| {
                    r.state == RunState::RateLimited && r.resets_at == Some(resets_at)
                }) {
                    resume_run(t);
                    woke = true;
                }
                Ok(())
            })
            .await;
        if woke {
            self.spawn_driver(id);
        }
    }
}

/// Why a logged-out step cannot resume yet: its CLI still says it is not logged in. A login state
/// that could not be read is let through (the run says soon enough).
fn still_logged_out(provider: crate::task::Provider, logged_in: Option<bool>) -> Option<String> {
    (logged_in == Some(false)).then(|| {
        format!(
            "{} is still logged out: log in first",
            crate::agent::short_label(provider)
        )
    })
}

/// Whether the task still has the logged-out run whose CLI was checked (`checked`; none checked:
/// nothing to compare).
fn still_the_checked_run(task: &Task, checked: Option<&str>) -> bool {
    checked.is_none_or(|id| {
        task.run
            .as_ref()
            .is_some_and(|r| r.id == id && r.state == RunState::LoggedOut)
    })
}

/// Which phase's agent cannot change now: `Some(Some(kind))` while a step of `kind` works,
/// `Some(None)` while the driver is between steps (the next one may start with any agent), `None`
/// when nothing works or the checks run (no agent).
fn locked_phase(task: &Task, driving: bool) -> Option<Option<RunKind>> {
    match task.run.as_ref() {
        // The checks run no agent, and the driver reads the task again before the next step.
        Some(run) if run.kind == RunKind::Checks => None,
        Some(run) if run.state.is_active() || run.state == RunState::Done => Some(Some(run.kind)),
        Some(_) => None,
        None if driving => Some(None),
        None => None,
    }
}

/// After an agent edit (`old`: the agents before it), forget each session the CLI that made it
/// cannot resume as the task now asks: the halted run's (decided by the CLI that ran it) and the
/// planning discussion's, with or without a run (planning waits for a reply or an approval with
/// none). Another CLI never resumes a session anyway (the driver filters by provider).
fn drop_unresumable_sessions(t: &mut Task, old: &PhaseAgents) {
    if let Some(run) = t.run.as_mut().filter(|r| r.state.is_resumable())
        && let Some(made_by) = run.provider
    {
        let kind = run.kind;
        if drops_session(made_by, old.for_kind(kind), t.agents.for_kind(kind)) {
            run.session_id = None;
        }
    }
    if let Some(session) = &t.planning.discussion.session
        && drops_session(session.provider, &old.planning, &t.agents.planning)
    {
        t.planning.discussion.session = None;
    }
}

/// Whether a session `made_by` a CLI must go when the agent changes from `old` to `new`: the agent
/// changed, it is still that CLI, and that CLI takes no model on resume (Amp).
fn drops_session(
    made_by: crate::task::Provider,
    old: &crate::task::AgentConfig,
    new: &crate::task::AgentConfig,
) -> bool {
    old != new && new.provider == made_by && !crate::agent::capabilities(made_by).model_on_resume
}

fn phase_word(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Plan | RunKind::SubtaskGen => "planning",
        RunKind::Dev => "development",
        RunKind::Qa | RunKind::Checks => "QA",
    }
}

/// A halted run continues: a dev subtask from its partial work (queued, in the same agent session
/// when there is one); any other step starts again.
fn resume_run(t: &mut Task) {
    let Some(run) = t.run.as_mut() else {
        return; // nothing halted: just continue
    };
    if run.state.is_active() {
        // Left by a crash in this same process; treat it as interrupted.
        run.state = RunState::Interrupted;
    }
    if !run.state.is_resumable() && run.state != RunState::Done {
        return;
    }
    if run.kind == RunKind::Dev {
        run.state = RunState::Queued;
        run.attempt += 1;
        run.error = None;
        run.resets_at = None;
        run.reset_estimated = false;
        run.limit_scope = None;
        run.updated_at = now_ms();
    } else {
        t.run = None;
    }
}

/// The suffixes of the files a run writes beside its log (`CommandSpec::files`).
const RUN_FILE_SUFFIXES: [&str; 3] = [".mcp.json", ".schema.json", ".gemini-settings.json"];

/// Delete run files left in `tasks/*/runs/`, and the scratch folders their markers name. A marker
/// left by a crash is the only record of the value what that run left running carries, so that is
/// stopped first, inside the task's worktree (`proc::stop_escaped`).
async fn sweep_run_files(tasks_dir: &std::path::Path, worktrees_dir: &std::path::Path) {
    let Ok(mut tasks) = tokio::fs::read_dir(tasks_dir).await else {
        return;
    };
    while let Ok(Some(task)) = tasks.next_entry().await {
        let Ok(mut runs) = tokio::fs::read_dir(task.path().join("runs")).await else {
            continue;
        };
        while let Ok(Some(file)) = runs.next_entry().await {
            let name = file.file_name().to_string_lossy().into_owned();
            if RUN_FILE_SUFFIXES.iter().any(|s| name.ends_with(s)) {
                let _ = tokio::fs::remove_file(file.path()).await;
            } else if name.ends_with(crate::proc::SCRATCH_MARKER_SUFFIX) {
                if let Ok(folder) = tokio::fs::read_to_string(file.path()).await {
                    let within = worktrees_dir.join(task.file_name());
                    let stopped = crate::proc::stop_escaped(
                        std::path::Path::new(folder.trim()),
                        None,
                        &within,
                        std::time::Duration::from_secs(2),
                    )
                    .await;
                    if !stopped.is_empty() {
                        log::info!(
                            "stopped what a run cut short left running: {}",
                            stopped.join(", ")
                        );
                    }
                }
                crate::proc::sweep_scratch(&file.path());
            }
        }
    }
}

/// How an engine is opened (see [`Engine::open_with`]).
#[derive(Debug, Clone, Default)]
pub struct EngineOptions {
    /// Shared with the other open projects' engines (a usage limit is per account).
    pub limits: Arc<RateLimits>,
    pub timing: WakeTiming,
}

/// The files a task changed in one repository (see [`Engine::changes`]).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoChanges {
    pub repo: String,
    /// At most [`git::MAX_CHANGED_FILES`], by path.
    pub files: Vec<git::ChangedFile>,
    /// How many files changed in all.
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub total: usize,
    /// Whether the repository has an `origin` remote: without one its work cannot be pushed, and
    /// Human Review says so instead of offering a pull request.
    pub has_remote: bool,
}

/// A repository's check commands and where they come from (see [`Engine::repo_checks`]).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoChecks {
    pub repo: String,
    pub source: checks::CheckSource,
    pub commands: Vec<settings::CheckCommand>,
}

/// The project memory (`.code-automata/memory.md`).
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryView {
    pub text: String,
    #[cfg_attr(feature = "ts", ts(as = "f64"))]
    pub bytes: usize,
    /// Prompts get only the newest entries: older ones are left out (prune it).
    pub truncated: bool,
}

/// One repository's worktree for a task.
pub(crate) struct RepoWorktree {
    pub repo: String,
    pub path: std::path::PathBuf,
}

/// One project's engine. Cheap to clone; all clones share the same state.
///
/// Tasks are read and changed only through the engine, so its guards (nothing changes under a
/// running agent) and its change events always apply.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
    reconcile_problems: Arc<Vec<String>>,
}

impl Engine {
    /// Open a project: take its lock, load settings, and mark runs left by a previous process as
    /// interrupted (stopping their orphaned agents). A task file that cannot be reconciled is
    /// skipped and reported in [`Engine::reconcile_problems`], not fatal.
    pub async fn open(project: ProjectDir, bins: Binaries) -> Result<Engine> {
        Engine::open_with(project, bins, EngineOptions::default()).await
    }

    /// [`Engine::open`], sharing rate limits with other engines. Runs that were waiting out a
    /// usage limit are scheduled to resume at their reset time (at once if it has passed).
    pub async fn open_with(
        project: ProjectDir,
        bins: Binaries,
        options: EngineOptions,
    ) -> Result<Engine> {
        let boot_id = format!("boot-{}-{}", now_ms(), random_base36(6));
        let lock = ProjectLock::acquire(&project, &boot_id).await?;
        let (settings, mcp_dropped) = Settings::load_reporting(&project).await?;
        let store = TaskStore::new(&project);
        let report = reconcile::reconcile(&store, &boot_id).await?;
        let (events, _) = broadcast::channel(1024);
        let inner = Inner {
            store,
            bins,
            // Fixed for the engine's lifetime; a changed maxConcurrentAgents applies on reopen.
            agents: Arc::new(Semaphore::new(settings.max_concurrent_agents as usize)),
            settings: StdMutex::new(settings),
            boot_id,
            drivers: StdMutex::new(HashMap::new()),
            events,
            pr_locks: StdMutex::new(HashMap::new()),
            limits: options.limits,
            timing: options.timing,
            wakeups: StdMutex::new(HashMap::new()),
            closing: AtomicBool::new(false),
            memory_lock: tokio::sync::Mutex::new(()),
            mcp_dropped: StdMutex::new(mcp_dropped),
            project,
            _lock: lock,
        };
        let inner = Arc::new(inner);
        // The lock is ours, so no run of this project is going: files a crash or a forced quit
        // left beside the run logs (MCP configs with their secrets, schemas) go now.
        sweep_run_files(&inner.project.tasks_dir(), &inner.project.worktrees_dir()).await;
        if let Ok(list) = inner.store.list().await {
            for task in &list.tasks {
                if let Some(run) = &task.run
                    && run.state == RunState::RateLimited
                    && let Some(at) = run.resets_at
                {
                    if let Some(provider) = run.provider {
                        let scope = run.limit_scope.clone().unwrap_or(LimitScope::Account);
                        inner.limits.record(
                            provider,
                            &scope,
                            Limit {
                                until: at,
                                estimated: run.reset_estimated,
                            },
                        );
                    }
                    inner.schedule_wakeup(&task.id, at);
                }
            }
        }
        Ok(Engine {
            inner,
            reconcile_problems: Arc::new(report.problems),
        })
    }

    /// Tasks that could not be reconciled when the project was opened, with why.
    pub fn reconcile_problems(&self) -> &[String] {
        &self.reconcile_problems
    }

    pub fn project(&self) -> &ProjectDir {
        &self.inner.project
    }

    pub async fn get_task(&self, id: &str) -> Result<Option<Task>> {
        self.inner.store.load(id).await
    }

    pub async fn list_tasks(&self) -> Result<crate::store::TaskList> {
        self.inner.store.list().await
    }

    /// A user edit (title, description, agents, plan approval). Only the agent of the phase whose
    /// step is working (queued, running, or its result being recorded) cannot change: that run
    /// goes on with the agent that started it. Every other phase's agent can, and so can a halted
    /// step's (paused, interrupted, failed, rate-limited, logged out): it resumes with the new
    /// agent, in a fresh session when the CLI changed (a session is only resumed by the CLI that
    /// made it) or the CLI cannot take a model on resume (Amp). A rate-limited or logged-out step
    /// moved to another CLI goes on at once.
    pub async fn patch_task(
        &self,
        id: &str,
        patch: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<Task> {
        let before = self.inner.load(id).await?;
        let next: Option<PhaseAgents> = patch
            .get("agents")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if next.is_some() && self.is_running(id) && !before.has_active_run() {
            // A driver on its way out (it just wrote `rate_limited` or `paused`) is given a few
            // seconds, as other commands give it, instead of refusing the edit.
            let _ = tokio::time::timeout(SETTLE_WAIT, self.wait_idle(id)).await;
        }
        let driving = self.is_running(id);
        // The lock is checked, the patch applied and any session the new agent cannot resume
        // dropped in one update, so no step can start in between.
        let task = self
            .inner
            .store
            .update(id, |t| {
                let old = t.agents.clone();
                if let Some(next) = &next
                    && let Some(phase) = locked_phase(t, driving)
                {
                    let changed = match phase {
                        Some(kind) => old.for_kind(kind) != next.for_kind(kind),
                        // Between two steps: the next one may start with either agent.
                        None => old != *next,
                    };
                    if changed {
                        return Err(CoreError::Invalid(match phase {
                            Some(kind) => format!(
                                "the {} agent cannot change while it is working on this task",
                                phase_word(kind)
                            ),
                            None => {
                                "a step is starting; change the agents again in a moment".into()
                            }
                        }));
                    }
                }
                crate::transitions::apply_patch(t, patch)?;
                drop_unresumable_sessions(t, &old);
                Ok(())
            })
            .await?;
        let approval_before = before.require_plan_approval;
        self.inner.emit(EngineEvent::TaskChanged {
            task_id: id.to_string(),
        });
        // Plan approval switched off (by this edit) mid-discussion: the plan is written from the
        // decisions so far, now (nothing else would start it).
        if approval_before
            && task.phase == Phase::Planning
            && task.planning.stage == PlanningStage::Discussing
            && !task.require_plan_approval
            && task.run.is_none()
            && !self.is_running(id)
        {
            self.spawn_driver(id);
            return Ok(task);
        }
        // Moved off the limited CLI (or model) onto one that is free, or off a CLI that is logged
        // out onto another: go on now.
        if let Some(run) = task
            .run
            .as_ref()
            .filter(|r| matches!(r.state, RunState::RateLimited | RunState::LoggedOut))
        {
            let agent = task.agents.for_kind(run.kind);
            let moved = match run.state {
                RunState::LoggedOut => run.provider.is_some_and(|p| p != agent.provider),
                _ => {
                    let same_model = match &run.limit_scope {
                        Some(LimitScope::Model(Some(family))) => model_family(agent) == *family,
                        _ => true,
                    };
                    (run.provider != Some(agent.provider) || !same_model)
                        && self.inner.limits.active(agent, now_secs()).is_none()
                }
            };
            if moved {
                let state = run.state;
                self.inner.cancel_wakeup(id);
                let task = self
                    .inner
                    .update(id, |t| {
                        if t.run.as_ref().is_some_and(|r| r.state == state) {
                            resume_run(t);
                        }
                        Ok(())
                    })
                    .await?;
                self.spawn_driver(id);
                return Ok(task);
            }
        }
        Ok(task)
    }

    /// The task's logged agent runs, oldest first.
    pub async fn run_logs(&self, id: &str) -> Result<Vec<runlog::RunLogInfo>> {
        self.inner.load(id).await?;
        runlog::list(&self.inner.store.task_dir(id)?.join("runs")).await
    }

    /// One logged run's lines, by the name [`Engine::run_logs`] gave it.
    pub async fn run_log(&self, id: &str, name: &str) -> Result<Vec<runlog::RunLogLine>> {
        self.inner.load(id).await?;
        runlog::read(&self.inner.store.task_dir(id)?.join("runs"), name).await
    }

    /// Every worktree under `.code-automata/worktrees/`, with its task's title. A worktree whose
    /// task file exists but cannot be read is not an orphan.
    ///
    /// The repositories looked in are the project's as they are now (a workspace may have gained
    /// one since it was opened) plus every one a task file names; one that is gone or cannot be
    /// read is skipped (and logged), so it cannot hide the others.
    pub async fn worktrees(&self) -> Result<Vec<WorktreeEntry>> {
        let tasks = self.inner.store.list().await?;
        let mut repos: Vec<String> = match ProjectDir::open(self.inner.project.root()).await {
            Ok(now) => now.repos().iter().map(|r| r.name.clone()).collect(),
            Err(_) => self.inner.project_repos(),
        };
        for t in &tasks.tasks {
            for r in t.repos() {
                if !repos.iter().any(|x| x == r) {
                    repos.push(r.to_string());
                }
            }
        }
        repos.sort();
        let mut list = Vec::new();
        for repo in repos {
            let listed = match self.inner.repo_worktrees(&repo) {
                // A one-repository project lists (or fails) as before.
                Ok(w) if !self.inner.project.is_workspace() => w.list().await,
                Ok(w)
                    if tokio::fs::try_exists(w.main_checkout())
                        .await
                        .unwrap_or(false) =>
                {
                    w.list().await
                }
                Ok(_) => {
                    log::warn!(
                        "worktrees: the repository {repo} is gone; its worktrees are not listed"
                    );
                    continue;
                }
                Err(e) => Err(e),
            };
            match listed {
                Ok(found) => list.extend(found),
                // A one-repository project has nothing else to show: say why.
                Err(e) if !self.inner.project.is_workspace() => return Err(e),
                Err(e) => log::warn!("worktrees: could not list {repo}: {e}"),
            }
        }
        let unreadable: Vec<String> = tasks
            .skipped
            .iter()
            .filter_map(|s| s.path.parent()?.file_name()?.to_str().map(String::from))
            .collect();
        Ok(list
            .into_iter()
            .map(|worktree| {
                let task = tasks.tasks.iter().find(|t| t.id == worktree.task_id);
                let task_title = task.map(|t| t.title.clone());
                let task_done = task.is_some_and(|t| t.phase == Phase::Done);
                let orphan = task_title.is_none() && !unreadable.contains(&worktree.task_id);
                WorktreeEntry {
                    worktree,
                    task_title,
                    orphan,
                    task_done,
                }
            })
            .collect())
    }

    /// The files the task changed in each of its repositories, against each base commit: from the
    /// worktree (uncommitted work included) when it exists, else from the task branch. Only
    /// repositories with changes are listed.
    pub async fn changes(&self, id: &str) -> Result<Vec<RepoChanges>> {
        let task = self.inner.load(id).await?;
        let mut out = Vec::new();
        for w in self.inner.task_worktrees(&task)? {
            let Some(base) = task.base_commit(&w.repo) else {
                continue;
            };
            // Only a readable worktree: a leftover folder (no `.git`, or one git cannot read)
            // would fail or diff the wrong repository, so the branch is read instead.
            let status = git::status_at(&w.path).await;
            let (files, total) = if status.exists && status.error.is_none() {
                git::changed_files(&w.path, base, None).await?
            } else {
                let main = self.inner.repo_worktrees(&w.repo)?;
                let branch = Worktrees::branch_for(id);
                git::changed_files(main.main_checkout(), base, Some(&branch)).await?
            };
            if total > 0 {
                let main = self.inner.repo_worktrees(&w.repo)?;
                let has_remote =
                    git::run_git(main.main_checkout(), &["remote", "get-url", "origin"])
                        .await
                        .is_ok();
                out.push(RepoChanges {
                    repo: w.repo,
                    files,
                    total,
                    has_remote,
                });
            }
        }
        Ok(out)
    }

    /// Remove a worktree on its own:
    ///
    /// * an orphan (its task is gone): the folder and its local branch;
    /// * a done task's: the folder only, to free its space. The task and its branch (which holds
    ///   the work and the PR's commit) stay; reopening the task brings the worktree back.
    ///
    /// Any other task's worktree, readable or not, goes only with the task, through
    /// [`Engine::delete_task`].
    ///
    /// A done task's worktree with uncommitted changes is refused unless `force`: those changes
    /// are not on the branch and would be lost.
    pub async fn delete_worktree(
        &self,
        task_id: &str,
        force: bool,
    ) -> Result<crate::git::DeleteReport> {
        crate::util::validate_task_id(task_id)?;
        // The phase is read under the lock that reopening and pull requests hold, so a reopen
        // cannot slip between the check and the removal.
        let lock = self.pr_lock(task_id);
        let guard = lock.lock().await;
        let done_task = match self.inner.store.load(task_id).await {
            Ok(None) => false,
            Ok(Some(t)) if t.phase == Phase::Done => true,
            Ok(Some(_)) => {
                return Err(CoreError::Invalid(format!(
                    "task {task_id} is not done; its worktree goes with the task, or once it is done"
                )));
            }
            Err(CoreError::InvalidTaskId(id)) => return Err(CoreError::InvalidTaskId(id)),
            Err(e) => {
                return Err(CoreError::Invalid(format!(
                    "task {task_id} uses this worktree but cannot be read ({e}); delete the task instead"
                )));
            }
        };
        let named = self.task_repo_names(task_id).await;
        let status = git::task_status(&self.inner.project, task_id, &named).await?;
        if !status.exists {
            return Err(CoreError::NotFound(format!("worktree {task_id}")));
        }
        if done_task && !force && status.has_changes != Some(false) {
            return Err(CoreError::Invalid(
                "the worktree has uncommitted changes that are not on the task's branch; remove \
                 it anyway to discard them"
                    .into(),
            ));
        }
        let report = git::delete_task_worktrees(
            &self.inner.project,
            task_id,
            &named,
            DeleteOptions {
                force: true,
                delete_branch: !done_task,
                ..DeleteOptions::default()
            },
        )
        .await?;
        drop(guard);
        if done_task {
            self.inner.emit(EngineEvent::TaskChanged {
                task_id: task_id.to_string(),
            });
        } else {
            self.drop_pr_lock(task_id);
        }
        Ok(report)
    }

    /// The repositories a task file names, or none when it has no readable file.
    async fn task_repo_names(&self, id: &str) -> Vec<String> {
        match self.inner.store.load(id).await {
            Ok(Some(t)) => t.repos().map(String::from).collect(),
            _ => Vec::new(),
        }
    }

    fn pr_lock(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.inner
            .pr_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    /// Forget a task's lock once the task (or orphan) is gone.
    fn drop_pr_lock(&self, id: &str) {
        self.inner
            .pr_locks
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(id);
    }

    pub async fn worktree_usage(&self) -> Result<crate::git::DiskUsage> {
        Worktrees::new(self.inner.project.clone())
            .disk_usage()
            .await
    }

    pub fn settings(&self) -> Settings {
        self.inner.settings()
    }

    /// Each repository of the project as it is now, with the check commands a task would run in
    /// it and where they come from (detected from its main checkout's files).
    pub async fn repo_checks(&self) -> Vec<RepoChecks> {
        let settings = self.inner.settings();
        let project = match ProjectDir::open(self.inner.project.root()).await {
            Ok(now) => now,
            Err(_) => self.inner.project.clone(),
        };
        let mut out = Vec::new();
        for repo in project.repos() {
            let resolved = checks::commands_for(&project, &settings, &repo.name, &repo.path).await;
            out.push(RepoChecks {
                repo: repo.name.clone(),
                source: resolved.source,
                commands: resolved.commands,
            });
        }
        out
    }

    /// Save settings. `maxConcurrentAgents` takes effect the next time the project is opened.
    pub async fn save_settings(&self, settings: Settings) -> Result<()> {
        settings.save(&self.inner.project).await?;
        *self
            .inner
            .settings
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = settings;
        // The file no longer holds what was left out.
        self.inner
            .mcp_dropped
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        Ok(())
    }

    /// The saved MCP servers and variables left out when the project was opened (today's rules
    /// refuse them), until the settings are saved.
    pub fn mcp_dropped(&self) -> Vec<crate::agent::mcp::McpDropped> {
        self.inner
            .mcp_dropped
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The project memory as Settings shows it.
    pub async fn memory(&self) -> Result<MemoryView> {
        let text = memory::read(&self.inner.project).await?;
        let (_, truncated) = memory::for_prompt(&text);
        Ok(MemoryView {
            bytes: text.len(),
            truncated,
            text,
        })
    }

    /// Replace the project memory with the user's text. `base` is the text the edit started
    /// from: if the file changed since (an agent added a learning), nothing is written and the
    /// edit is refused, so a learning is never lost unseen.
    pub async fn save_memory(&self, text: &str, base: &str) -> Result<MemoryView> {
        memory::validate(text)?;
        {
            let _guard = self.inner.memory_lock.lock().await;
            if memory::read(&self.inner.project).await? != base {
                return Err(CoreError::Invalid(
                    "the project memory changed since you opened it (a task marked done added \
                     to it); your edit was not saved."
                        .into(),
                ));
            }
            memory::write(&self.inner.project, text).await?;
        }
        self.memory().await
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.inner.events.subscribe()
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.inner.control(id).is_some()
    }

    /// How many tasks have a step in progress (an agent, checks or git work).
    pub fn running_count(&self) -> usize {
        self.inner
            .drivers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .len()
    }

    pub async fn create_task(
        &self,
        title: &str,
        description: &str,
        agents: impl Into<PhaseAgents>,
        require_plan_approval: bool,
    ) -> Result<Task> {
        let mut task = Task::new(title, description, agents);
        task.require_plan_approval = require_plan_approval;
        let task = self.inner.store.create(task).await?;
        self.inner.emit(EngineEvent::TaskChanged {
            task_id: task.id.clone(),
        });
        Ok(task)
    }

    /// Create a task and start its planning at once. Returns the task as created.
    pub async fn create_and_start(
        &self,
        title: &str,
        description: &str,
        agents: impl Into<PhaseAgents>,
        require_plan_approval: bool,
    ) -> Result<Task> {
        let task = self
            .create_task(title, description, agents, require_plan_approval)
            .await?;
        // A new task has no run to resume, so starting it cannot be refused.
        self.spawn_driver(&task.id);
        Ok(task)
    }

    /// Run the task until it needs the user, finishes, fails or is paused. Does nothing if its
    /// driver is already running.
    pub async fn start(&self, id: &str) -> Result<()> {
        let task = self.inner.load(id).await?;
        if task.run.as_ref().is_some_and(|r| r.state.is_resumable()) {
            return Err(CoreError::Invalid(
                "this task is paused, interrupted, failed, rate-limited or logged out; resume it instead"
                    .into(),
            ));
        }
        self.spawn_driver(id);
        Ok(())
    }

    fn spawn_driver(&self, id: &str) {
        self.inner.spawn_driver(id);
    }

    /// Wait until the task's driver (if any) has stopped.
    pub async fn wait_idle(&self, id: &str) {
        let Some(control) = self.inner.control(id) else {
            return;
        };
        let mut rx = control.finished.subscribe();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                return;
            }
        }
    }

    /// For commands that must not change a task under a working agent. A driver that is only
    /// passing through (leaving after deciding to wait) is given a few seconds to finish; a task
    /// that is still running after that, or has an agent or checks working, is refused rather
    /// than waited for (that could be the rest of the task).
    async fn settle(&self, id: &str, action: &str) -> Result<Task> {
        if self.is_running(id) {
            let task = self.inner.load(id).await?;
            if task.has_active_run() {
                return Err(CoreError::Invalid(format!(
                    "pause the task before {action}"
                )));
            }
            let _ = tokio::time::timeout(SETTLE_WAIT, self.wait_idle(id)).await;
        }
        let task = self.inner.load(id).await?;
        if self.is_running(id) || task.has_active_run() {
            return Err(CoreError::Invalid(format!(
                "pause the task before {action}"
            )));
        }
        Ok(task)
    }

    /// The user's reply in the planning discussion: written to the transcript, and the next turn
    /// answers it.
    pub async fn reply(&self, id: &str, text: &str) -> Result<()> {
        let mut task = self.settle(id, "replying").await?;
        // Refused replies leave no trace; an accepted one is in the transcript before the update
        // whose event makes the page read it.
        step::apply_reply(&mut task, text)?;
        self.append_discussion(id, discussion::Speaker::User, text.trim())
            .await;
        self.inner
            .update(id, |t| step::apply_reply(t, text))
            .await?;
        self.spawn_driver(id);
        Ok(())
    }

    async fn append_discussion(&self, id: &str, by: discussion::Speaker, text: &str) {
        let entry = discussion::DiscussionEntry {
            at: now_ms(),
            by,
            kind: None,
            text: text.to_string(),
            question: None,
        };
        let written = match self.inner.store.task_dir(id) {
            Ok(dir) => discussion::append(&dir, &entry).await,
            Err(e) => Err(e),
        };
        if let Err(e) = written {
            log::warn!("task {id}: could not write the discussion: {e}");
        }
    }

    /// "Skip to plan": the plan is written from the decisions so far.
    pub async fn skip_discussion(&self, id: &str) -> Result<()> {
        let mut task = self.settle(id, "skipping to the plan").await?;
        step::apply_skip(&mut task)?;
        self.append_discussion(id, discussion::Speaker::User, "Skipped to the plan.")
            .await;
        self.inner.update(id, step::apply_skip).await?;
        self.spawn_driver(id);
        Ok(())
    }

    /// The planning discussion's transcript, oldest first.
    pub async fn discussion(&self, id: &str) -> Result<Vec<discussion::DiscussionEntry>> {
        self.inner.load(id).await?;
        discussion::read(&self.inner.store.task_dir(id)?).await
    }

    /// Diagrams of the plan the page could not draw: one narrow planning turn fixes them, each at
    /// most once per plan text. Already tried ones are left as they are (shown as code).
    pub async fn fix_diagrams(
        &self,
        id: &str,
        blocks: &[crate::task::DiagramError],
    ) -> Result<Task> {
        let task = self
            .inner
            .update(id, |t| {
                if t.phase != Phase::Planning
                    || t.planning.stage != PlanningStage::PlanReady
                    || t.planning.revision.is_some()
                {
                    // Nothing to fix now (the plan moved on): not an error for the page, which
                    // only reports what it could not draw. While a fix runs, these queue up and
                    // run after it.
                    return Ok(());
                }
                let count =
                    u32::try_from(diagrams::blocks(t.planning.plan.as_deref().unwrap_or("")).len())
                        .unwrap_or(u32::MAX);
                for b in blocks {
                    if b.index < count && !t.planning.diagrams_tried.contains(&b.index) {
                        t.planning.diagrams_tried.push(b.index);
                        let error: String = b.error.trim().chars().take(2000).collect();
                        t.planning.diagram_fix.push(crate::task::DiagramError {
                            index: b.index,
                            error,
                        });
                    }
                }
                Ok(())
            })
            .await?;
        if !task.planning.diagram_fix.is_empty() {
            self.spawn_driver(id);
        }
        Ok(task)
    }

    /// Ask for a revised plan from the user's feedback.
    pub async fn revise_plan(&self, id: &str, feedback: &str) -> Result<()> {
        if feedback.trim().is_empty() {
            return Err(CoreError::Invalid("the feedback is empty".into()));
        }
        self.inner
            .update(id, |t| {
                require_plan_ready(t)?;
                t.planning.revision = Some(feedback.trim().to_string());
                Ok(())
            })
            .await?;
        self.spawn_driver(id);
        Ok(())
    }

    /// Replace the plan with the user's own text.
    pub async fn edit_plan(&self, id: &str, plan: &str) -> Result<Task> {
        output::check_plan_text(plan).map_err(CoreError::Invalid)?;
        self.inner
            .update(id, |t| {
                require_plan_ready(t)?;
                t.planning.set_plan(plan.to_string());
                Ok(())
            })
            .await
    }

    pub async fn approve_plan(&self, id: &str) -> Result<()> {
        self.inner
            .update(id, |t| {
                require_plan_ready(t)?;
                if t.planning.revision.is_some() {
                    return Err(CoreError::Invalid("a revision is still pending".into()));
                }
                t.planning.stage = PlanningStage::Approved;
                t.planning.hold = false;
                Ok(())
            })
            .await?;
        self.spawn_driver(id);
        Ok(())
    }

    /// Send a task in review back for rework, saying what to fix. Starts a fresh budget of
    /// automatic rework rounds.
    pub async fn request_rework(&self, id: &str, feedback: &str) -> Result<()> {
        self.settle(id, "requesting rework").await?;
        let settings = self.inner.settings();
        self.inner
            .update(id, |t| {
                step::apply_user_rework(t, feedback, &settings).map(drop)
            })
            .await?;
        self.spawn_driver(id);
        Ok(())
    }

    /// The user's "one more round" at a review decision: the findings in `accept` (id, note) are
    /// accepted as they are, the other open ones (and failing checks) go back to dev for exactly
    /// one round, after which the user is asked again. With nothing left to send, the task goes on
    /// to human review.
    pub async fn decide_round(
        &self,
        id: &str,
        accept: &[(String, String)],
        note: &str,
    ) -> Result<()> {
        self.settle(id, "deciding").await?;
        let settings = self.inner.settings();
        self.inner
            .update(id, |t| {
                step::apply_decision_round(t, accept, note, &settings).map(drop)
            })
            .await?;
        self.spawn_driver(id);
        Ok(())
    }

    /// The user's "accept as is" at a review decision: every open finding to fix is accepted
    /// with `note`, and the task moves to human review.
    pub async fn accept_findings(&self, id: &str, note: &str) -> Result<()> {
        self.settle(id, "accepting the findings").await?;
        self.inner
            .update(id, |t| step::apply_accept_all(t, note))
            .await?;
        Ok(())
    }

    /// Stop the task's agent now; its run becomes `paused` and the card stays where it is.
    ///
    /// A pause that arrives just after a step finished finds no run to mark: the task then simply
    /// stops before its next step, with no `paused` run, and `start` or `resume` continues it.
    ///
    /// A task waiting out its CLI's usage limit has no driver: pausing it stops it from resuming on
    /// its own.
    pub async fn pause(&self, id: &str) -> Result<()> {
        let Some(control) = self.inner.control(id) else {
            if !self.pause_waiting(id).await? {
                return Err(CoreError::Invalid("the task is not running".into()));
            }
            return Ok(());
        };
        control.request(Halt::Pause);
        self.wait_idle(id).await;
        // The driver may have been on its way out after writing `rate_limited`.
        self.pause_waiting(id).await?;
        Ok(())
    }

    /// A run waiting out a usage limit becomes `paused` and stops waiting. Whether there was one.
    async fn pause_waiting(&self, id: &str) -> Result<bool> {
        let mut paused = false;
        self.inner
            .update(id, |t| {
                if let Some(run) = t.run.as_mut()
                    && run.state == RunState::RateLimited
                {
                    run.state = RunState::Paused;
                    run.resets_at = None;
                    run.reset_estimated = false;
                    run.limit_scope = None;
                    run.updated_at = now_ms();
                    paused = true;
                }
                Ok(())
            })
            .await?;
        if paused {
            self.inner.cancel_wakeup(id);
        }
        Ok(paused)
    }

    /// Continue a paused, interrupted, failed, rate-limited or logged-out task. A dev subtask
    /// continues from its partial work (in the same agent session when there is one); any other
    /// step starts again.
    ///
    /// Resuming a rate-limited task ("Resume now") forgets its CLI's limit, so the next run really
    /// tries instead of waiting again; only when the task still uses that CLI (one moved to another
    /// CLI must not free the limited one for everyone else). A logged-out task's CLI is checked
    /// first: one still logged out is refused, rather than a run that would fail at once.
    pub async fn resume(&self, id: &str) -> Result<()> {
        if self.is_running(id) {
            let task = self.inner.load(id).await?;
            if task.has_active_run() {
                return Ok(()); // already running
            }
            // A driver on its way out (for example after a pause): let it finish, then resume.
            self.settle(id, "resuming").await?;
        }
        let task = self.inner.load(id).await?;
        // The logged-out run that was checked; the check may take seconds, so the run is looked
        // at again before it resumes (a move or a delete meanwhile wins).
        let mut checked = None;
        if let Some(run) = task.run.as_ref().filter(|r| r.state == RunState::LoggedOut) {
            let agent = task.agents.for_kind(run.kind);
            let check = crate::agent::preflight::check_agent(agent, &self.inner.bins).await;
            if let Some(refusal) = still_logged_out(agent.provider, check.logged_in) {
                return Err(CoreError::Invalid(refusal));
            }
            checked = Some(run.id.clone());
        }
        // Set when the checked run was moved, deleted or changed meanwhile: nothing resumes.
        let gone = std::sync::atomic::AtomicBool::new(false);
        self.inner.cancel_wakeup(id);
        self.inner
            .update(id, |t| {
                if !still_the_checked_run(t, checked.as_deref()) {
                    gone.store(true, Ordering::Relaxed);
                    return Ok(());
                }
                if let Some(run) = &t.run
                    && run.state == RunState::RateLimited
                {
                    let agent = t.agents.for_kind(run.kind);
                    if run.provider == Some(agent.provider) {
                        self.inner.limits.clear(agent);
                    }
                }
                resume_run(t);
                Ok(())
            })
            .await?;
        if gone.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.spawn_driver(id);
        Ok(())
    }

    /// A halted dev run is being dropped (skip, replan): put the worktree back at the last
    /// checkpoint so its half-done edits (or work parked by a triage) cannot end up in another
    /// subtask's checkpoint.
    ///
    /// Only the dropped run's work goes: back to each repository's HEAD when the run started
    /// (`Run::heads`), never further (after a replan the last checkpoint is the base commit, and an
    /// earlier plan's commits are still on the branch). A run from before 3.1 has no heads: only
    /// its uncommitted work is discarded.
    async fn discard_dropped_dev_work(&self, task: &Task) -> Result<()> {
        let Some(run) = task.run.as_ref().filter(|r| r.kind == RunKind::Dev) else {
            return Ok(());
        };
        for w in self.inner.task_worktrees(task)? {
            git::unpark_changes(&w.path).await?;
            match run.heads.get(&w.repo) {
                Some(start) => git::discard_to(&w.path, start).await?,
                None => git::discard_changes(&w.path).await?,
            }
        }
        Ok(())
    }

    /// Skip a pending subtask. Not while an agent is working on the task. Skipping the subtask a
    /// halted run was on drops that run and its partial work.
    pub async fn skip_subtask(&self, id: &str, subtask_id: &str) -> Result<Task> {
        let task = self.settle(id, "skipping a subtask").await?;
        let drops_run = task.run.as_ref().and_then(|r| r.subtask_id.as_deref()) == Some(subtask_id);
        if drops_run {
            self.discard_dropped_dev_work(&task).await?;
        }
        self.inner
            .update(id, |t| {
                let sub = t
                    .subtask_mut(subtask_id)
                    .ok_or_else(|| CoreError::Invalid(format!("no subtask {subtask_id:?}")))?;
                if sub.status != SubtaskStatus::Pending {
                    return Err(CoreError::Invalid(
                        "only a pending subtask can be skipped".into(),
                    ));
                }
                sub.status = SubtaskStatus::Skipped;
                sub.finished_at = Some(now_ms());
                // The run pointed at it: it is over, and the next start picks the next subtask.
                if t.run.as_ref().and_then(|r| r.subtask_id.as_deref()) == Some(subtask_id) {
                    t.run = None;
                }
                Ok(())
            })
            .await
    }

    /// The user dragging a card. Replanning drops a halted dev run and its partial work.
    pub async fn move_task(&self, id: &str, to: Phase) -> Result<Task> {
        let task = self.settle(id, "moving it").await?;
        crate::transitions::check_move(&task, to, Mover::User)?;
        if to == Phase::Planning && task.phase != Phase::Planning {
            self.discard_dropped_dev_work(&task).await?;
        }
        // Reopening a done task whose worktree was removed brings it back from the branch. The
        // lock (which removal and pull requests hold) covers the restore and the move together.
        let reopening = task.phase == Phase::Done && to != Phase::Done;
        let lock = reopening.then(|| self.pr_lock(id));
        let _guard = match &lock {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        if reopening {
            let repos: Vec<String> = task.repos().map(String::from).collect();
            git::restore_task_worktrees(&self.inner.project, id, &repos).await?;
        }
        let task = self.inner.store.move_phase(id, to, Mover::User).await?;
        self.inner.emit(EngineEvent::TaskChanged {
            task_id: id.to_string(),
        });
        if to == Phase::Done {
            return Ok(self.write_learnings(task).await);
        }
        Ok(task)
    }

    /// A done task's kept learnings go into the project memory (outside the task's lock, under the
    /// memory's), then are marked written. A memory that cannot be written is logged, and the
    /// learnings stay for the next time the task is done.
    async fn write_learnings(&self, task: Task) -> Task {
        let settings = self.inner.settings();
        let kept: Vec<String> = task
            .learnings
            .iter()
            .filter(|l| l.keep && !l.written)
            .map(|l| l.text.clone())
            .collect();
        if kept.is_empty() || !settings.use_project_memory {
            return task;
        }
        let id = task.id.clone();
        if let Err(e) =
            memory::append(&self.inner.project, &self.inner.memory_lock, &kept, &id).await
        {
            log::warn!("task {id}: could not update the project memory: {e}");
            return task;
        }
        match self
            .inner
            .update(&id, |t| {
                for l in t
                    .learnings
                    .iter_mut()
                    .filter(|l| l.keep && kept.contains(&l.text))
                {
                    l.written = true;
                }
                Ok(())
            })
            .await
        {
            Ok(t) => t,
            Err(e) => {
                log::warn!("task {id}: could not mark its learnings written: {e}");
                task
            }
        }
    }

    /// Keep or drop the task's learnings before it is done, each named by its text (a learning
    /// the agent added since the page loaded is not changed by mistake).
    pub async fn choose_learnings(&self, id: &str, choices: &[(String, bool)]) -> Result<Task> {
        self.inner
            .update(id, |t| {
                for (text, keep) in choices {
                    let l = t
                        .learnings
                        .iter_mut()
                        .find(|l| !l.written && &l.text == text)
                        .ok_or_else(|| {
                            CoreError::Invalid(
                                "the task's learnings changed; reload and choose again".into(),
                            )
                        })?;
                    l.keep = *keep;
                }
                Ok(())
            })
            .await
    }

    /// Open the task's pull request, or push new work to the one already open.
    pub async fn create_pull_request(&self, id: &str) -> Result<pr::PrReport> {
        let lock = self.pr_lock(id);
        let _guard = lock.lock().await;
        self.settle(id, "opening a pull request").await?;
        pr::create(&self.inner, id).await
    }

    /// Stop the task, remove its worktree and branch, and delete it.
    pub async fn delete_task(&self, id: &str) -> Result<()> {
        self.inner.cancel_wakeup(id);
        if let Some(control) = self.inner.control(id) {
            control.request(Halt::Shutdown);
            self.wait_idle(id).await;
        }
        let named = self.task_repo_names(id).await;
        let _ = git::delete_task_worktrees(
            &self.inner.project,
            id,
            &named,
            DeleteOptions {
                force: true,
                delete_branch: true,
                ..DeleteOptions::default()
            },
        )
        .await?;
        self.inner.store.delete(id).await?;
        self.drop_pr_lock(id);
        self.inner.emit(EngineEvent::TaskChanged {
            task_id: id.to_string(),
        });
        Ok(())
    }

    /// Stop every running task; their runs become `interrupted`, ready to resume next time. Tasks
    /// waiting out a usage limit stay that way and are woken by the next open.
    pub async fn shutdown(&self) {
        self.inner.closing.store(true, Ordering::SeqCst);
        for (_, (_, timer)) in self
            .inner
            .wakeups
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
        {
            timer.abort();
        }
        let controls: Vec<(String, Arc<Control>)> = self
            .inner
            .drivers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (_, c) in &controls {
            c.request(Halt::Shutdown);
        }
        for (id, _) in &controls {
            self.wait_idle(id).await;
        }
    }
}

/// A worktree as the worktrees page shows it.
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeEntry {
    #[serde(flatten)]
    #[cfg_attr(feature = "ts", ts(flatten))]
    pub worktree: crate::git::WorktreeInfo,
    /// The task's title; none when the task is gone or cannot be read.
    pub task_title: Option<String>,
    /// No task file at all: the worktree can be deleted on its own.
    pub orphan: bool,
    /// The task is done: its worktree can be removed on its own (the task and branch stay).
    pub task_done: bool,
}

/// How long a command waits for a driver that is between steps or on its way out.
const SETTLE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The plan waits for the user. A diagram fix running meanwhile does not count as work on the
/// plan: what the user does now wins, and the fix's result is dropped (`diagram_fix` cleared).
fn require_plan_ready(t: &mut Task) -> Result<()> {
    if t.phase != Phase::Planning || t.planning.stage != PlanningStage::PlanReady {
        return Err(CoreError::Invalid(
            "there is no plan waiting for review".into(),
        ));
    }
    let fixing = !t.planning.diagram_fix.is_empty();
    if t.has_active_run() && !fixing {
        return Err(CoreError::Invalid("an agent is working on the plan".into()));
    }
    // A fix that stopped (paused, interrupted, waiting out a usage limit) goes with it, so the
    // user's command is not left behind a halted run. An active one finishes and is dropped.
    if fixing && t.run.as_ref().is_some_and(|r| !r.state.is_active()) {
        t.run = None;
    }
    t.planning.diagram_fix.clear();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{AgentConfig, Provider, Run};

    fn task_with(run: Option<Run>) -> Task {
        let mut t = Task::new("T", "", PhaseAgents::same(AgentConfig::new(Provider::Mock)));
        t.run = run;
        t
    }

    #[test]
    fn only_a_working_step_locks_its_phase() {
        let run = |kind, state| Some(Run::new(kind, state, None));
        assert_eq!(locked_phase(&task_with(None), false), None);
        assert_eq!(locked_phase(&task_with(None), true), Some(None));
        let dev = task_with(run(RunKind::Dev, RunState::Running));
        assert_eq!(locked_phase(&dev, true), Some(Some(RunKind::Dev)));
        let checks = task_with(run(RunKind::Checks, RunState::Running));
        assert_eq!(locked_phase(&checks, true), None);
        for halted in [
            RunState::Paused,
            RunState::Interrupted,
            RunState::Failed,
            RunState::RateLimited,
            RunState::LoggedOut,
        ] {
            assert_eq!(
                locked_phase(&task_with(run(RunKind::Dev, halted)), false),
                None
            );
        }
        assert_eq!(phase_word(RunKind::SubtaskGen), "planning");
    }

    #[test]
    fn a_resume_is_refused_only_while_the_cli_says_logged_out() {
        assert_eq!(
            still_logged_out(Provider::Gemini, Some(false)).as_deref(),
            Some("Gemini is still logged out: log in first")
        );
        assert_eq!(still_logged_out(Provider::Claude, Some(true)), None);
        assert_eq!(still_logged_out(Provider::Claude, None), None);
    }

    #[test]
    fn a_resume_goes_on_only_with_the_run_it_checked() {
        let mut out = Run::new(RunKind::Dev, RunState::LoggedOut, None);
        out.id = "run-1".into();
        let t = task_with(Some(out.clone()));
        assert!(still_the_checked_run(&t, Some("run-1")));
        assert!(still_the_checked_run(&task_with(None), None));
        // Moved (the run dropped), replaced, or resumed meanwhile.
        assert!(!still_the_checked_run(&task_with(None), Some("run-1")));
        let mut other = out.clone();
        other.id = "run-2".into();
        assert!(!still_the_checked_run(
            &task_with(Some(other)),
            Some("run-1")
        ));
        out.state = RunState::Queued;
        assert!(!still_the_checked_run(&task_with(Some(out)), Some("run-1")));
    }

    #[test]
    fn only_amp_drops_its_session_for_a_new_model() {
        let with = |provider, model: &str| {
            let mut a = AgentConfig::new(provider);
            a.model = Some(model.into());
            a
        };
        let amp = Provider::Amp;
        assert!(drops_session(amp, &with(amp, "a"), &with(amp, "b")));
        assert!(!drops_session(amp, &with(amp, "a"), &with(amp, "a")));
        assert!(!drops_session(
            Provider::Claude,
            &with(Provider::Claude, "a"),
            &with(Provider::Claude, "b")
        ));
        // Another CLI never resumes the session at all.
        assert!(!drops_session(
            amp,
            &with(amp, "a"),
            &with(Provider::Claude, "a")
        ));
        // Decided by the CLI that made the session: Amp, edited to Claude, then back to Amp.
        assert!(drops_session(
            amp,
            &with(Provider::Claude, "a"),
            &with(amp, "high")
        ));
    }
}
