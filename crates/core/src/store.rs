//! The task store: the only code that writes task files.
//!
//! Layout: `.code-automata/tasks/<id>/task.json`, with the task's logs beside it in the same
//! directory, so deleting a task removes everything it owns.
//!
//! * Reads never write.
//! * Every change goes through [`TaskStore::update`], which holds a per-task lock across
//!   load → change → validate → write, so concurrent writers cannot lose each other's changes.
//! * Files are written to a temp file, flushed to disk, then renamed over the old one, so a crash
//!   leaves either the old file or the new one, never a half-written file.
//! * A file with another schema version, an unknown key or a bad value is refused, not guessed at.
//!
//! The locks are per process. Two app processes on one project are guarded separately, by the run
//! engine's project lock (Phase 3).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};

use serde::Serialize;
use serde_json::{Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

use crate::error::{CoreError, Result, io_at};
use crate::project::ProjectDir;
use crate::task::{Phase, SCHEMA, Task};
use crate::transitions::{Mover, apply_move, apply_patch};
use crate::util::ROOT_REPO;
use crate::util::{now_ms, unique_u64, validate_task_id};

const TASK_FILE: &str = "task.json";

/// A task directory that could not be read during [`TaskStore::list`].
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFile {
    /// The task's directory name, which is its id: enough to delete it.
    pub task_id: String,
    pub path: PathBuf,
    pub error: String,
}

#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(export))]
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskList {
    /// Newest first.
    pub tasks: Vec<Task>,
    /// Unreadable task files, reported instead of failing the whole list.
    pub skipped: Vec<SkippedFile>,
}

#[derive(Debug)]
pub struct TaskStore {
    project: ProjectDir,
    tasks_dir: PathBuf,
    locks: StdMutex<HashMap<String, Arc<Mutex<()>>>>,
}

impl TaskStore {
    pub fn new(project: &ProjectDir) -> Self {
        TaskStore {
            project: project.clone(),
            tasks_dir: project.tasks_dir(),
            locks: StdMutex::new(HashMap::new()),
        }
    }

    /// `.code-automata/tasks/<id>`: the task's file and its logs.
    pub fn task_dir(&self, id: &str) -> Result<PathBuf> {
        validate_task_id(id)?;
        Ok(self.tasks_dir.join(id))
    }

    fn file_for(&self, id: &str) -> Result<PathBuf> {
        Ok(self.task_dir(id)?.join(TASK_FILE))
    }

    fn lock_for(&self, id: &str) -> Arc<Mutex<()>> {
        let mut locks = self
            .locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        locks.entry(id.to_string()).or_default().clone()
    }

    /// Load one task. `Ok(None)` if there is no such task.
    pub async fn load(&self, id: &str) -> Result<Option<Task>> {
        read_task(&self.file_for(id)?, id).await
    }

    /// All tasks, newest first. Unreadable task files are listed in `skipped`, not fatal.
    pub async fn list(&self) -> Result<TaskList> {
        let mut out = TaskList::default();
        let mut entries = match tokio::fs::read_dir(&self.tasks_dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => {
                return Err(CoreError::Io {
                    path: self.tasks_dir.clone(),
                    source: e,
                });
            }
        };
        while let Some(entry) = entries.next_entry().await.map_err(io_at(&self.tasks_dir))? {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().await.is_ok_and(|t| t.is_dir());
            if !is_dir || validate_task_id(&name).is_err() {
                continue;
            }
            let path = entry.path().join(TASK_FILE);
            match read_task(&path, &name).await {
                Ok(Some(task)) => out.tasks.push(task),
                Ok(None) => {} // a directory without a task file, or deleted meanwhile
                Err(e) => out.skipped.push(SkippedFile {
                    task_id: name.clone(),
                    path,
                    error: e.to_string(),
                }),
            }
        }
        out.tasks.sort_by_key(|t| std::cmp::Reverse(t.created_at));
        Ok(out)
    }

    /// Store a new task. Fails if a task with that id exists.
    pub async fn create(&self, task: Task) -> Result<Task> {
        let path = self.file_for(&task.id)?;
        let lock = self.lock_for(&task.id);
        let _guard = lock.lock().await;
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Err(CoreError::TaskExists(task.id));
        }
        task.validate()?;
        self.project.ensure_git_exclude().await?;
        write_json_atomic(&path, &task).await?;
        Ok(task)
    }

    /// The single way to change a task: `change` runs under the task's lock on a fresh copy, and the
    /// result is validated and written atomically. If `change` or validation fails, nothing is
    /// written.
    pub async fn update<F>(&self, id: &str, change: F) -> Result<Task>
    where
        F: FnOnce(&mut Task) -> Result<()>,
    {
        let path = self.file_for(id)?;
        let lock = self.lock_for(id);
        let _guard = lock.lock().await;
        let mut task = read_task(&path, id)
            .await?
            .ok_or_else(|| CoreError::TaskNotFound(id.to_string()))?;
        change(&mut task)?;
        if task.id != id {
            return Err(CoreError::Invalid("a task's id cannot change".into()));
        }
        // Strictly increasing, even within one millisecond or across a clock step back, so a
        // client can keep whichever copy of a task is newest.
        task.updated_at = now_ms().max(task.updated_at.saturating_add(1));
        task.validate()?;
        write_json_atomic(&path, &task).await?;
        Ok(task)
    }

    /// Apply a UI edit. Only the fields in [`crate::transitions::EDITABLE_FIELDS`] are accepted.
    pub async fn apply_patch(&self, id: &str, patch: &Map<String, Value>) -> Result<Task> {
        self.update(id, |task| apply_patch(task, patch)).await
    }

    /// Move a task to another phase, subject to the phase table and its guards.
    pub async fn move_phase(&self, id: &str, to: Phase, mover: Mover) -> Result<Task> {
        self.update(id, |task| apply_move(task, to, mover)).await
    }

    /// Delete a task and everything in its directory (logs included). Its worktree is separate;
    /// see `git::Worktrees::delete`. Returns false if there was no such task.
    pub async fn delete(&self, id: &str) -> Result<bool> {
        let dir = self.task_dir(id)?;
        let lock = self.lock_for(id);
        let _guard = lock.lock().await;
        match tokio::fs::remove_dir_all(&dir).await {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(CoreError::Io {
                path: dir,
                source: e,
            }),
        }
    }
}

/// Read and strictly parse a task file, which must carry the id of its directory.
async fn read_task(path: &Path, expected_id: &str) -> Result<Option<Task>> {
    let bytes = match tokio::fs::read(path).await {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(CoreError::Io {
                path: path.to_path_buf(),
                source: e,
            });
        }
    };
    let corrupt = |source| CoreError::Corrupt {
        path: path.to_path_buf(),
        source,
    };
    // Check the version before the strict parse, so a file in another format gets a clear error
    // rather than "unknown field".
    let mut value: Value = serde_json::from_slice(&bytes).map_err(corrupt)?;
    match value.get("schema") {
        Some(Value::Number(n)) if n.as_u64() == Some(u64::from(SCHEMA)) => {}
        // Older formats are converted in memory, oldest first; the file is rewritten in the
        // current format on the task's next update (reads never write). 3.0's (1): one
        // repository. 3.1's (2): one agent for every phase. 3.2's (3): QA findings as text.
        Some(Value::Number(n)) if n.as_u64() == Some(1) => {
            upgrade_v1(&mut value);
            upgrade_v2(&mut value);
            upgrade_v3(&mut value);
        }
        Some(Value::Number(n)) if n.as_u64() == Some(2) => {
            upgrade_v2(&mut value);
            upgrade_v3(&mut value);
        }
        Some(Value::Number(n)) if n.as_u64() == Some(3) => upgrade_v3(&mut value),
        other => {
            return Err(CoreError::UnsupportedSchema {
                path: path.to_path_buf(),
                found: other.map_or_else(|| "none".to_string(), Value::to_string),
                supported: SCHEMA,
            });
        }
    }
    let task: Task = serde_json::from_value(value).map_err(corrupt)?;
    if task.id != expected_id {
        return Err(CoreError::IdMismatch {
            path: path.to_path_buf(),
            found: task.id,
        });
    }
    Ok(Some(task))
}

/// Turn a schema-1 task (3.0: one repository, no repository keys) into schema 2, where every
/// per-repository value is keyed by repository: here the project itself, [`ROOT_REPO`]. Only the
/// keys that moved are touched; anything else malformed is left for the strict parse to refuse.
fn upgrade_v1(task: &mut Value) {
    let Some(obj) = task.as_object_mut() else {
        return;
    };
    let keyed = |v: Value| Value::Object(Map::from_iter([(ROOT_REPO.to_string(), v)]));
    obj.insert("schema".into(), Value::from(2));
    for (from, to) in [
        ("baseCommit", "baseCommits"),
        ("pullRequest", "pullRequests"),
    ] {
        match obj.remove(from) {
            Some(Value::Null) | None => {}
            Some(v) => {
                obj.insert(to.into(), keyed(v));
            }
        }
    }
    if let Some(Value::Array(subtasks)) = obj.get_mut("subtasks") {
        for sub in subtasks.iter_mut().filter_map(Value::as_object_mut) {
            match sub.remove("checkpoint") {
                Some(Value::Null) | None => {}
                Some(v) => {
                    sub.insert("checkpoints".into(), keyed(v));
                }
            }
        }
    }
    if let Some(Value::Object(review)) = obj.get_mut("review") {
        match review.remove("checks") {
            Some(Value::Null) | None => {}
            Some(v) => {
                review.insert("checks".into(), keyed(v));
            }
        }
    }
}

/// Turn a schema-2 task (3.1: one agent) into schema 3, where each phase names its agent: the
/// task's one agent becomes every phase's.
fn upgrade_v2(task: &mut Value) {
    let Some(obj) = task.as_object_mut() else {
        return;
    };
    obj.insert("schema".into(), Value::from(3));
    if let Some(agent) = obj.remove("agent") {
        let agents = Map::from_iter(
            ["planning", "dev", "qa"].map(|phase| (phase.to_string(), agent.clone())),
        );
        obj.insert("agents".into(), Value::Object(agents));
    }
}

/// Turn a schema-3 task (3.2: each QA verdict passed or failed with findings as text) into schema
/// 4, where findings are a ledger on the review. A failed verdict's findings become findings to
/// fix, a passed one's notes; the review's free-text feedback (a copy of them) goes.
fn upgrade_v3(task: &mut Value) {
    let Some(obj) = task.as_object_mut() else {
        return;
    };
    obj.insert("schema".into(), Value::from(SCHEMA));
    upgrade_questions(obj);
    let round = obj
        .get("subtasks")
        .and_then(Value::as_array)
        .map_or(0, |subs| {
            subs.iter()
                .filter(|s| s.get("reworkRound").is_some_and(|r| !r.is_null()))
                .count()
        })
        + 1;
    let mut ledger = Vec::new();
    // `qa-review` is now the engine's own review: a 3.2 planner subtask of that name is renamed.
    let renamed = "qa-review-planned";
    if let Some(Value::Array(subtasks)) = obj.get_mut("subtasks") {
        for sub in subtasks.iter_mut().filter_map(Value::as_object_mut) {
            if sub.get("id").and_then(Value::as_str) == Some(crate::task::ENGINE_REVIEW_ID) {
                sub.insert("id".into(), Value::from(renamed));
            }
        }
    }
    if let Some(Value::Object(run)) = obj.get_mut("run")
        && run.get("subtaskId").and_then(Value::as_str) == Some(crate::task::ENGINE_REVIEW_ID)
    {
        run.insert("subtaskId".into(), Value::from(renamed));
    }
    if let Some(Value::Array(subtasks)) = obj.get_mut("subtasks") {
        for sub in subtasks.iter_mut().filter_map(Value::as_object_mut) {
            let by = sub.get("id").cloned().unwrap_or(Value::Null);
            let Some(Value::Object(verdict)) = sub.get_mut("verdict") else {
                continue;
            };
            let passed = verdict.remove("passed").and_then(|p| p.as_bool()) != Some(false);
            if let Some(Value::Array(findings)) = verdict.remove("findings") {
                // 3.2 allowed blank findings beside real ones; a finding needs words.
                for text in findings
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                {
                    let id = format!("F-{}", ledger.len() + 1);
                    let title: String = text
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(120)
                        .collect();
                    ledger.push(serde_json::json!({
                        "id": id,
                        "kind": if passed { "note" } else { "fix" },
                        "title": title,
                        "scenario": text,
                        "raisedBy": by,
                        "round": round,
                        "status": "open",
                    }));
                }
            }
        }
    }
    if let Some(Value::Object(review)) = obj.get_mut("review") {
        review.remove("feedback");
    }
    if !ledger.is_empty() {
        let review = obj
            .entry("review")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(review) = review.as_object_mut() {
            review.insert("findings".into(), Value::Array(ledger));
        }
    }
}

/// 3.2's planning asked its questions in one batch. Each becomes a decision in the planning
/// discussion: an answered one resolved (its choice and note as the decision), an unanswered one
/// open. Questions waiting for answers leave the task discussing (the user's next reply starts a
/// turn); answered ones leave it decided, with the plan next.
fn upgrade_questions(task: &mut Map<String, Value>) {
    let Some(Value::Object(planning)) = task.get_mut("planning") else {
        return;
    };
    let questions = match planning.remove("questions") {
        Some(Value::Array(q)) => q,
        _ => Vec::new(),
    };
    let nodes: Vec<Value> = questions
        .iter()
        .enumerate()
        .filter_map(|(i, q)| {
            let text = q.get("text")?.as_str()?.trim();
            if text.is_empty() {
                return None;
            }
            let answer = q.get("answer");
            let pick = |k: &str| {
                answer
                    .and_then(|a| a.get(k))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
            };
            let decision = match (pick("choice"), pick("note")) {
                (Some(c), Some(n)) => Some(format!("{c} ({n})")),
                (Some(c), None) => Some(c.to_string()),
                (None, Some(n)) => Some(n.to_string()),
                (None, None) => None,
            };
            let mut node = serde_json::json!({
                "id": format!("D-{}", i + 1),
                "question": text,
                "status": if decision.is_some() { "resolved" } else { "open" },
            });
            if let Some(d) = decision {
                node["decision"] = Value::from(d);
            }
            Some(node)
        })
        .collect();
    if !nodes.is_empty() {
        planning.insert("discussion".into(), serde_json::json!({ "nodes": nodes }));
    }
    let stage = planning.get("stage").and_then(Value::as_str);
    let renamed = match stage {
        Some("questions") => Some("discussing"),
        Some("answered") => Some("decided"),
        _ => None,
    };
    if let Some(r) = renamed {
        planning.insert("stage".into(), Value::from(r));
    }
}

/// Rename `from` over `to`. On Windows the rename is refused while another program (a virus
/// scanner, a search indexer, an editor) has either file open without delete sharing; those hold
/// it for moments, so the rename is retried for up to about 2.5 seconds before giving up.
async fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut wait = std::time::Duration::from_millis(10);
    let mut tries = 0;
    loop {
        match tokio::fs::rename(from, to).await {
            Err(e) if cfg!(windows) && held_by_another_program(&e) && tries < 8 => {
                tries += 1;
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            other => return other,
        }
    }
}

/// Access denied (5), sharing violation (32) or lock violation (33): what Windows reports while
/// another program has the file open.
fn held_by_another_program(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(32 | 33))
}

/// Write pretty JSON to a hidden temp file next to `path`, flush it to disk, then rename it over
/// `path`. The temp name starts with '.', so it is never read as a task file.
pub async fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| CoreError::Invalid(format!("could not serialise: {e}")))?;
    bytes.push(b'\n');
    write_bytes_atomic(path, &bytes).await
}

/// [`write_json_atomic`] for text.
pub async fn write_text_atomic(path: &Path, text: &str) -> Result<()> {
    write_bytes_atomic(path, text.as_bytes()).await
}

async fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| CoreError::Invalid(format!("{} has no parent", path.display())))?;
    tokio::fs::create_dir_all(dir).await.map_err(io_at(dir))?;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{file_name}.{}-{}.tmp",
        std::process::id(),
        unique_u64()
    ));

    let result = async {
        let mut file = tokio::fs::File::create(&tmp).await.map_err(io_at(&tmp))?;
        file.write_all(bytes).await.map_err(io_at(&tmp))?;
        file.sync_all().await.map_err(io_at(&tmp))?;
        drop(file);
        replace_file(&tmp, path).await.map_err(io_at(path))
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&tmp).await;
    }
    result
}
