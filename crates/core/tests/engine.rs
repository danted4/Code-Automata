//! The run engine end to end, with the scripted mock agent playing every step.
//!
//! These are the Phase 3 acceptance tests: crash and resume, pause, context, checkpoints and the
//! pull request, failure, timeout, planning with approval, check and QA rework, one window per
//! project, skip, and a worktree moved by hand.
#![allow(clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use ca_core::agent::Binaries;
use std::sync::Arc;

use ca_core::engine::limits::{RateLimits, WakeTiming};
use ca_core::engine::settings::{CheckCommand, Settings};
use ca_core::engine::{Engine, EngineOptions};
use ca_core::task::{DecisionReason, FindingStatus, Task};
use ca_core::util::ROOT_REPO;
use ca_core::{
    AgentConfig, CoreError, Phase, PlanningStage, ProjectDir, Provider, RunKind, RunState,
    SubtaskStatus, TaskStore,
};
use common::{TempRepo, alive, git};
use serde_json::{Value, json};
use tempfile::TempDir;

const PLAN: &str = "# Pagination\n\n## Overview\nPage the list.\n\n## Implementation Steps\n1. cursor\n2. next field\n\nPLAN-MARKER";

struct Env {
    repo: TempRepo,
    project: ProjectDir,
    files: TempDir,
}

impl Env {
    async fn new() -> Env {
        let repo = TempRepo::new();
        let project = repo.project().await;
        let env = Env {
            repo,
            project,
            files: tempfile::tempdir().unwrap(),
        };
        env.settings(|_| {}).await;
        env
    }

    /// Fast timeouts and no automatic checks unless a test sets them.
    async fn settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut s = Settings {
            checks: Some(vec![]),
            ..Settings::default()
        };
        s.timeouts.idle_minutes = 0.5;
        s.timeouts.total_minutes = 2.0;
        change(&mut s);
        s.save(&self.project).await.unwrap();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.files.path().join(name)
    }

    fn bins(&self) -> Binaries {
        Binaries::from_env()
            .with_override(Provider::Mock, env!("CARGO_BIN_EXE_mock-agent"))
            // Tests that move a step to Cursor expect it to fail at once: never this machine's own.
            .with_override(Provider::Cursor, self.path("no-cursor-here"))
    }

    async fn engine(&self) -> Engine {
        Engine::open(self.project.clone(), self.bins())
            .await
            .unwrap()
    }

    /// An engine sharing `limits`, waking rate-limited runs within milliseconds of their reset
    /// (and retrying an unknown reset after a second).
    async fn engine_with(&self, limits: &Arc<RateLimits>) -> Engine {
        let options = EngineOptions {
            limits: limits.clone(),
            timing: WakeTiming {
                grace: Duration::from_millis(200),
                unknown_reset_wait: Duration::from_secs(1),
                tick: Duration::from_millis(50),
            },
        };
        Engine::open_with(self.project.clone(), self.bins(), options)
            .await
            .unwrap()
    }

    /// A mock agent playing `extra` rules first, then the standard ones for `devs` dev subtasks.
    fn agent(&self, devs: usize, extra: Vec<Value>) -> AgentConfig {
        let mut rules = extra;
        rules.extend(standard_rules(devs, &self.path("once")));
        let scenario = self.path("scenario.json");
        std::fs::write(
            &scenario,
            json!({ "rules": rules, "steps": [
                { "result": { "isError": true, "text": "no rule matched this prompt" } }
            ]})
            .to_string(),
        )
        .unwrap();
        let mut agent = AgentConfig::new(Provider::Mock);
        agent
            .options
            .insert("scenario".into(), json!(scenario.to_str().unwrap()));
        agent.options.insert(
            "record".into(),
            json!(self.path("record.ndjson").to_str().unwrap()),
        );
        agent
    }

    fn once(&self, name: &str) -> String {
        self.path(&format!("once-{name}"))
            .to_string_lossy()
            .into_owned()
    }

    fn records(&self) -> Vec<Value> {
        std::fs::read_to_string(self.path("record.ndjson"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn prompts_with(&self, needle: &str) -> Vec<Value> {
        self.records()
            .into_iter()
            .filter(|r| r["prompt"].as_str().unwrap().contains(needle))
            .collect()
    }

    fn worktree(&self, id: &str) -> PathBuf {
        self.project.worktrees_dir().join(id)
    }
}

fn structured(v: Value) -> Value {
    json!({ "result": { "text": "done", "structured": v } })
}

fn dev_answer(id: &str) -> Value {
    structured(json!({ "summary": format!("did {id}"), "handoff": format!("note from {id}") }))
}

/// A QA answer with nothing new that closes whatever earlier rounds left open (rulings on findings
/// that do not exist are ignored).
fn qa_pass() -> Value {
    let rulings: Vec<Value> = (1..=6)
        .map(|n| json!({ "id": format!("F-{n}"), "status": "closed", "why": "fixed" }))
        .collect();
    json!({ "summary": "works", "findings": [], "rulings": rulings })
}

/// A discussion turn asking `text` as decision `id`.
fn turn_question(id: &str, text: &str) -> Value {
    json!({ "kind": "question", "message": format!("Before the plan: {text}"),
        "question": { "text": text, "options": ["cursor", "offset"], "recommendation": "cursor",
                      "why": "stable", "node": id },
        "nodes": [{ "id": id, "question": text, "recommendation": "cursor", "dependsOn": [], "status": "open" }] })
}

/// A discussion turn that ends it, with these (id, question, decision).
fn turn_done(decided: &[(&str, &str, &str)]) -> Value {
    let nodes: Vec<Value> = decided
        .iter()
        .map(|(id, q, d)| {
            json!({ "id": id, "question": q, "recommendation": "", "dependsOn": [],
                                   "status": "resolved", "decision": d })
        })
        .collect();
    json!({ "kind": "done", "message": "Decided:\n1. cursor", "nodes": nodes })
}

fn standard_rules(devs: usize, _once_dir: &Path) -> Vec<Value> {
    let mut subtasks: Vec<Value> = (1..=devs)
        .map(|i| json!({ "id": format!("dev-{i}"), "kind": "dev", "title": format!("Step {i}"), "detail": format!("Do step {i}") }))
        .collect();
    subtasks
        .push(json!({ "id": "qa-1", "kind": "qa", "title": "Verify", "detail": "Check it works" }));
    let mut rules = vec![
        json!({ "whenPrompt": "You were interrupted before finishing", "steps": [
            { "write": { "path": "resumed.txt", "content": "resumed" } },
            dev_answer("resumed")
        ]}),
        json!({ "whenPrompt": "# Planning: discussion turn 1", "steps": [
            structured(turn_question("D-1", "Cursor or offset?"))
        ]}),
        json!({ "whenPrompt": "# Planning: discussion turn 2", "steps": [
            structured(turn_done(&[("D-1", "Cursor or offset?", "cursor")]))
        ]}),
        json!({ "whenPrompt": "Revise the implementation plan", "steps": [
            structured(json!({ "plan": format!("{PLAN}\n\nREVISED") }))
        ]}),
        json!({ "whenPrompt": "# Planning: implementation plan", "steps": [
            structured(json!({ "plan": PLAN }))
        ]}),
        json!({ "whenPrompt": "Break the approved plan", "steps": [
            structured(json!({ "subtasks": subtasks }))
        ]}),
        json!({ "whenPrompt": "(rework-", "steps": [
            { "write": { "path": "fixed.txt", "content": "fixed" } },
            dev_answer("rework")
        ]}),
        json!({ "whenPrompt": "(qa-1)", "steps": [structured(qa_pass())] }),
        json!({ "whenPrompt": "(qa-review)", "steps": [structured(qa_pass())] }),
    ];
    for i in 1..=devs {
        rules.push(json!({ "whenPrompt": format!("(dev-{i})"), "steps": [
            { "write": { "path": format!("dev-{i}.txt"), "content": format!("dev {i}") } },
            dev_answer(&format!("dev-{i}"))
        ]}));
    }
    rules
}

async fn wait_for(store: &TaskStore, id: &str, what: &str, pred: impl Fn(&Task) -> bool) -> Task {
    for _ in 0..600 {
        if let Ok(Some(t)) = store.load(id).await
            && pred(&t)
        {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "timed out waiting for: {what}; task: {:?}",
        store.load(id).await
    );
}

async fn wait_dead(pid: u32) -> bool {
    for _ in 0..100 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

fn commits_since(wt: &Path, base: &str) -> usize {
    git(wt, &["rev-list", "--count", &format!("{base}..HEAD")])
        .parse()
        .unwrap()
}

async fn run_to_end(engine: &Engine, id: &str) -> Task {
    engine.start(id).await.unwrap();
    engine.wait_idle(id).await;
    engine.get_task(id).await.unwrap().unwrap()
}

fn hang_once(env: &Env, prompt: &str, before: Vec<Value>) -> Value {
    let mut steps = before;
    steps.push(json!({ "text": "working" }));
    steps.push(json!({ "hang": true }));
    json!({ "whenPrompt": prompt, "onceFile": env.once(prompt), "steps": steps })
}

// 1 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_mid_subtask_resumes_on_that_subtask_with_its_partial_work() {
    let env = Env::new().await;
    let agent = env.agent(
        3,
        vec![hang_once(
            &env,
            "(dev-2)",
            vec![json!({ "write": { "path": "dev-2-partial.txt", "content": "half" } })],
        )],
    );
    let store = TaskStore::new(&env.project);
    let task = store
        .create(Task::new("Crash me", "", agent))
        .await
        .unwrap();

    // The engine runs in another process, which is killed mid-subtask.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ca-engine"))
        .args([env.repo.path.to_str().unwrap(), "start", &task.id])
        .env("CODE_AUTOMATA_MOCK_AGENT", env!("CARGO_BIN_EXE_mock-agent"))
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let wt = env.worktree(&task.id);
    let running = wait_for(
        &store,
        &task.id,
        "dev-2 running with its partial file",
        |t| {
            t.run.as_ref().is_some_and(|r| {
                r.subtask_id.as_deref() == Some("dev-2")
                    && r.pid.is_some()
                    && (cfg!(windows) || r.process_started.is_some())
            }) && wt.join("dev-2-partial.txt").exists()
        },
    )
    .await;
    let agent_pid = running.run.unwrap().pid.unwrap();
    child.kill().unwrap(); // SIGKILL / TerminateProcess: no shutdown, no cleanup
    child.wait().unwrap();
    if cfg!(windows) {
        // The agent's Job Object closed with the engine, taking the agent with it.
        assert!(
            wait_dead(agent_pid).await,
            "the agent outlived its engine (job object not killed on close)"
        );
    } else {
        assert!(
            alive(agent_pid),
            "the agent should outlive its engine (own process group)"
        );
    }

    // Reopen: the orphan is stopped and the run is interrupted, on dev-2.
    let engine = env.engine().await;
    assert!(
        wait_dead(agent_pid).await,
        "reconcile did not stop the orphaned agent"
    );
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    let run = t.run.as_ref().unwrap();
    assert_eq!(run.state, RunState::Interrupted);
    assert_eq!(run.subtask_id.as_deref(), Some("dev-2"));
    assert_eq!(t.subtask("dev-1").unwrap().status, SubtaskStatus::Done);

    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    assert_eq!(env.prompts_with("(dev-1)").len(), 1, "dev-1 must not rerun");
    let resumed = env.prompts_with("You were interrupted");
    assert_eq!(resumed.len(), 1);
    assert_eq!(
        resumed[0]["resume"], true,
        "the same session must be continued"
    );
    assert!(
        resumed[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("dev-2-partial.txt"),
        "the resumed prompt must show the partial work"
    );
    assert_eq!(env.prompts_with("(dev-3)").len(), 1);
    let base = t.base_commit(ROOT_REPO).unwrap().to_string();
    assert_eq!(
        commits_since(&wt, &base),
        3,
        "one checkpoint per dev subtask"
    );
    assert!(wt.join("dev-2-partial.txt").exists(), "partial work kept");
}

// 2 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn pause_stops_now_and_resume_continues_the_same_subtask() {
    let env = Env::new().await;
    let agent = env.agent(2, vec![hang_once(&env, "(dev-1)", vec![])]);
    let engine = env.engine().await;
    let task = engine
        .create_task("Pause me", "", agent, false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    let running = wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "dev-1 running",
        |t| {
            t.run
                .as_ref()
                .is_some_and(|r| r.subtask_id.as_deref() == Some("dev-1") && r.pid.is_some())
        },
    )
    .await;
    let pid = running.run.unwrap().pid.unwrap();

    engine.pause(&task.id).await.unwrap();
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    let run = t.run.as_ref().unwrap();
    assert_eq!(run.state, RunState::Paused);
    assert_eq!(run.subtask_id.as_deref(), Some("dev-1"));
    assert_eq!(t.phase, Phase::InProgress, "the card stays where it is");
    assert!(wait_dead(pid).await, "the agent survived the pause");
    assert!(
        engine.start(&task.id).await.is_err(),
        "a paused task is resumed, not started"
    );

    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    assert_eq!(env.prompts_with("You were interrupted")[0]["resume"], true);
}

// 3 + 4 --------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake gh is a shell script
async fn later_subtasks_get_the_plan_and_handoffs_and_checkpoints_squash_into_the_pr() {
    let env = Env::new().await;
    let agent = env.agent(3, vec![]);

    // A remote to push to, and a fake gh that prints a PR URL.
    let remote = env.path("remote.git");
    git(
        env.files.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &env.repo.path,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    let gh = env.path("gh");
    // Like the real gh: `pr view` finds nothing until `pr create` has made the PR.
    let made = env.path("pr-made");
    common::write_script(
        &gh,
        &format!(
            "#!/bin/sh\n\
             case \"$1 $2\" in\n\
             \"pr view\") if [ -f {made} ]; then echo https://github.com/example/repo/pull/7; else echo 'no pull requests found' >&2; exit 1; fi ;;\n\
             \"pr create\") echo \"$@\" > {args}; touch {made}; echo https://github.com/example/repo/pull/7 ;;\n\
             \"pr edit\") echo \"$@\" > {edited} ;;\n\
             *) exit 2 ;;\n\
             esac\n",
            made = made.display(),
            args = env.path("gh-args").display(),
            edited = env.path("gh-edited").display()
        ),
    );
    let engine = Engine::open(env.project.clone(), env.bins().with_tool("gh", &gh))
        .await
        .unwrap();
    use_github(&engine).await;

    let task = engine
        .create_task("Paging", "Add paging", agent, false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);

    let p3 = env.prompts_with("(dev-3)");
    let prompt = p3[0]["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("PLAN-MARKER"),
        "plan missing from the dev prompt"
    );
    assert!(prompt.contains("note from dev-1") && prompt.contains("note from dev-2"));

    let wt = env.worktree(&task.id);
    let base = t.base_commit(ROOT_REPO).unwrap().to_string();
    assert_eq!(commits_since(&wt, &base), 3);
    assert!(
        t.subtasks
            .iter()
            .filter(|s| !s.checkpoints.is_empty())
            .count()
            == 3
    );

    // The repository's pre-push hook runs for the PR push.
    let hook_ran = env.path("pre-push-ran");
    let hook = env.repo.path.join(".git/hooks/pre-push");
    common::write_script(&hook, &format!("#!/bin/sh\ntouch {}\n", hook_ran.display()));

    let url = pr_url(&engine, &task.id).await;
    assert_eq!(url, "https://github.com/example/repo/pull/7");
    assert!(hook_ran.exists(), "the pre-push hook did not run");
    assert_eq!(commits_since(&wt, &base), 1, "checkpoints squashed");
    let branch = format!("code-automata/{}", task.id);
    let pushed = git(
        &remote,
        &["rev-list", "--count", &format!("{base}..{branch}")],
    );
    assert_eq!(pushed, "1");
    let args = std::fs::read_to_string(env.path("gh-args")).unwrap();
    assert!(
        args.contains("pr create") && args.contains(&branch),
        "{args}"
    );
    assert_eq!(
        pr_url(&engine, &task.id).await,
        url,
        "asking again returns the same PR"
    );
    // The PR records the newest checkpoint it holds; the UI calls it current while that is still
    // the task's newest.
    let current = |t: &ca_core::Task| {
        let pushed = t.pull_requests[ROOT_REPO].clone().pushed_checkpoint;
        pushed.is_some() && pushed.as_deref() == t.newest_dev_checkpoint(ROOT_REPO)
    };
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(current(&t), "the PR holds the newest checkpoint");

    // Rework after the PR is open: asking again pushes the new work to the same PR.
    engine
        .request_rework(&task.id, "Rename the endpoint")
        .await
        .unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    assert!(
        t.open_fixes().next().is_none(),
        "a passing review closes the user's request"
    );
    assert_eq!(t.finding("F-1").unwrap().raised_by, "you");
    assert!(!current(&t), "not pushed yet: the PR lacks the rework");
    std::fs::remove_file(env.path("gh-args")).unwrap();
    assert_eq!(pr_url(&engine, &task.id).await, url);
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(current(&t), "updated: the PR holds the rework too");
    assert_eq!(
        git(&remote, &["rev-parse", &branch]),
        git(&wt, &["rev-parse", "HEAD"])
    );
    assert_eq!(commits_since(&wt, &base), 1);
    assert!(!env.path("gh-args").exists(), "no second `gh pr create`");
    let edited = std::fs::read_to_string(env.path("gh-edited")).unwrap();
    assert!(
        edited.contains("pr edit") && edited.contains("--body"),
        "{edited}"
    );

    // Replan with the PR open: the new run's work is not in the PR, whatever its size, until the
    // next update force-pushes it over the old commit.
    engine.move_task(&task.id, Phase::Planning).await.unwrap();
    engine.approve_plan(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    assert!(
        t.pull_requests.contains_key(ROOT_REPO),
        "a replan keeps the PR"
    );
    assert!(!current(&t), "the replan's new work is not in the PR");
    assert_eq!(pr_url(&engine, &task.id).await, url);
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(current(&t), "updated after the replan");
    assert_eq!(
        git(&remote, &["rev-parse", &branch]),
        git(&wt, &["rev-parse", "HEAD"])
    );
    assert_eq!(commits_since(&wt, &base), 1);
}

/// Open (or update) the task's PR and return its link.
#[cfg(unix)]
async fn pr_url(engine: &Engine, id: &str) -> String {
    let pr = pushed(engine.create_pull_request(id).await.unwrap());
    pr.url.expect("the PR has a link")
}

/// The test remotes are local folders, which name no host: say it is GitHub, as a project
/// would for a GitHub Enterprise host whose name says nothing.
#[cfg(unix)]
async fn use_github(engine: &Engine) {
    engine
        .save_settings(Settings {
            pull_request_host: Some(ca_core::PrHost::Github),
            ..engine.settings()
        })
        .await
        .unwrap();
}

#[cfg(unix)]
fn fake_gh(env: &Env, create: &str) -> PathBuf {
    let gh = env.path("gh");
    let made = env.path("pr-made");
    common::write_script(
        &gh,
        &format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n\
             \"pr view\") if [ -f {made} ]; then echo https://github.com/example/repo/pull/9; else exit 1; fi ;;\n\
             \"pr create\") touch {made}; {create} ;;\n\
             esac\n",
            made = made.display()
        ),
    );
    gh
}

#[cfg(unix)]
async fn reviewed_task_with_remote(env: &Env, dev_writes: bool) -> (Engine, String) {
    reviewed_task_on(env, dev_writes, Some(ca_core::PrHost::Github)).await
}

/// A reviewed task whose project pushes to a local bare remote, with `host` as the pull request
/// setting (None: detect, which a local folder makes "other").
#[cfg(unix)]
async fn reviewed_task_on(
    env: &Env,
    dev_writes: bool,
    host: Option<ca_core::PrHost>,
) -> (Engine, String) {
    let remote = env.path("remote.git");
    git(
        env.files.path(),
        &["init", "-q", "--bare", remote.to_str().unwrap()],
    );
    git(
        &env.repo.path,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    let extra = if dev_writes {
        vec![]
    } else {
        vec![json!({ "whenPrompt": "(dev-1)", "steps": [dev_answer("dev-1")] })]
    };
    let agent = env.agent(1, extra);
    let gh = env.path("gh");
    let engine = Engine::open(env.project.clone(), env.bins().with_tool("gh", &gh))
        .await
        .unwrap();
    engine
        .save_settings(Settings {
            pull_request_host: host,
            ..engine.settings()
        })
        .await
        .unwrap();
    let task = engine.create_task("PR", "", agent, false).await.unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    (engine, task.id)
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake gh is a shell script
async fn a_task_that_changed_nothing_has_no_pull_request() {
    let env = Env::new().await;
    fake_gh(&env, "echo https://github.com/example/repo/pull/9");
    let (engine, id) = reviewed_task_with_remote(&env, false).await;
    let err = engine.create_pull_request(&id).await.unwrap_err();
    assert!(err.to_string().contains("nothing to open"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake gh is a shell script
async fn a_pr_that_gh_made_but_failed_to_report_is_still_found() {
    let env = Env::new().await;
    fake_gh(&env, "echo 'timeout talking to GitHub' >&2; exit 1");
    let (engine, id) = reviewed_task_with_remote(&env, true).await;
    let url = pr_url(&engine, &id).await;
    assert_eq!(url, "https://github.com/example/repo/pull/9");
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(
        t.pull_requests[ROOT_REPO].clone().url.as_deref(),
        Some(url.as_str())
    );
}

/// A remote hook that prints `lines` the way a host does (git shows them as `remote:` lines) and
/// records the push options it got, one per line, in `options-<n>` (n counts pushes).
#[cfg(unix)]
fn remote_says(env: &Env, lines: &str, push_options: bool) {
    let remote = env.path("remote.git");
    if push_options {
        git(&remote, &["config", "receive.advertisePushOptions", "true"]);
    }
    let hook = remote.join("hooks/pre-receive");
    common::write_script(
        &hook,
        &format!(
            "#!/bin/sh
             cat > /dev/null
             n=$(ls {dir} | grep -c '^options-')
             out={dir}/options-$n
             : > $out
             i=0
             while [ $i -lt ${{GIT_PUSH_OPTION_COUNT:-0}} ]; do eval \"echo \\$GIT_PUSH_OPTION_$i\" >> $out; i=$((i+1)); done
             printf '%s\\n' \"{lines}\" >&2
",
            dir = env.files.path().display(),
        ),
    );
}

/// The push options of push `n`; empty when that push never reached the hook (a re-squash in
/// the same second makes the same commit, and git sends nothing).
#[cfg(unix)]
fn push_options(env: &Env, n: usize) -> String {
    std::fs::read_to_string(env.path(&format!("options-{n}"))).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the remote hook is a shell script
async fn gitlab_merge_requests_are_opened_with_push_options_and_no_cli() {
    let env = Env::new().await;
    // gh would fail the test if it ran.
    fake_gh(&env, "echo should-not-run > /dev/null; exit 9");
    let (engine, id) = reviewed_task_on(&env, true, Some(ca_core::PrHost::Gitlab)).await;
    remote_says(
        &env,
        "View merge request for the branch:\n  https://gitlab.corp/g/r/-/merge_requests/12",
        true,
    );
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(pr.host, Some(ca_core::PrHost::Gitlab));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://gitlab.corp/g/r/-/merge_requests/12")
    );
    let first = push_options(&env, 0);
    assert!(first.contains("merge_request.create"), "{first}");
    assert!(first.contains("merge_request.target=main"), "{first}");
    assert!(first.contains("merge_request.title=PR"), "{first}");
    assert!(
        first.contains("merge_request.description=") && first.contains("Opened by Code-Automata"),
        "{first}"
    );
    assert!(!env.path("pr-made").exists(), "gh ran");

    // The next push (an update) sends the options again, so GitLab refreshes the description or
    // reopens a merge request that was closed; the link stays. (It may also send nothing at all:
    // a re-squash in the same second is the same commit.)
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(
        pr.url.as_deref(),
        Some("https://gitlab.corp/g/r/-/merge_requests/12")
    );
    let second = push_options(&env, 1);
    assert!(
        second.is_empty() || second.contains("merge_request.create"),
        "{second}"
    );
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(
        t.pull_requests[ROOT_REPO].clone().host,
        Some(ca_core::PrHost::Gitlab)
    );
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the remote hook is a shell script
async fn gitlab_that_reports_no_merge_request_is_an_error_not_up_to_date() {
    let env = Env::new().await;
    let (engine, id) = reviewed_task_on(&env, true, Some(ca_core::PrHost::Gitlab)).await;
    remote_says(&env, "thanks", true);
    let err = engine.create_pull_request(&id).await.unwrap_err();
    assert!(
        err.to_string().contains("printed no merge request"),
        "{err}"
    );
    assert!(
        engine
            .get_task(&id)
            .await
            .unwrap()
            .unwrap()
            .pull_requests
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake gh and the remote hook are shell scripts
async fn a_link_from_another_host_is_not_taken_for_a_github_pr() {
    let env = Env::new().await;
    fake_gh(&env, "echo https://github.com/example/repo/pull/9");
    let (engine, id) = reviewed_task_on(&env, true, None).await;
    remote_says(
        &env,
        "Create a pull request:\n  https://github.com/example/repo/pull/new/x",
        false,
    );
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(pr.host, Some(ca_core::PrHost::Other));
    // Then the project says GitHub: the kept page is not an open PR, so gh opens one.
    use_github(&engine).await;
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(pr.host, Some(ca_core::PrHost::Github));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://github.com/example/repo/pull/9")
    );
    assert!(env.path("pr-made").exists(), "gh pr create did not run");
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the remote hook is a shell script
async fn a_remote_without_push_options_is_named_when_set_to_gitlab() {
    let env = Env::new().await;
    let (engine, id) = reviewed_task_on(&env, true, Some(ca_core::PrHost::Gitlab)).await;
    remote_says(&env, "hello", false);
    let err = engine.create_pull_request(&id).await.unwrap_err();
    assert!(
        err.to_string().contains("set Pull requests to Other"),
        "{err}"
    );
    assert!(
        engine
            .get_task(&id)
            .await
            .unwrap()
            .unwrap()
            .pull_requests
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the remote hook is a shell script
async fn other_hosts_get_the_branch_pushed_and_their_own_link() {
    let env = Env::new().await;
    // A local remote names no host: detected as "other", gh is not needed.
    let (engine, id) = reviewed_task_on(&env, true, None).await;
    remote_says(
        &env,
        "Create pull request for code-automata/x:\n  https://bitbucket.org/o/r/pull-requests/new?source=x",
        false,
    );
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(pr.host, Some(ca_core::PrHost::Other));
    assert_eq!(
        pr.url.as_deref(),
        Some("https://bitbucket.org/o/r/pull-requests/new?source=x")
    );
    let branch = format!("code-automata/{id}");
    assert_eq!(
        git(&env.path("remote.git"), &["rev-parse", &branch]),
        git(&env.worktree(&id), &["rev-parse", "HEAD"])
    );
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the remote hook is a shell script
async fn a_host_that_prints_no_link_still_gets_the_branch() {
    let env = Env::new().await;
    let (engine, id) = reviewed_task_on(&env, true, Some(ca_core::PrHost::Other)).await;
    remote_says(&env, "thanks", false);
    let pr = pushed(engine.create_pull_request(&id).await.unwrap());
    assert_eq!(pr.url, None);
    let t = engine.get_task(&id).await.unwrap().unwrap();
    let recorded = t.pull_requests[ROOT_REPO].clone();
    assert_eq!(recorded.host, Some(ca_core::PrHost::Other));
    assert!(recorded.pushed_checkpoint.is_some());
}

// 5 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_subtask_stops_the_task_and_resume_reruns_only_it() {
    let env = Env::new().await;
    let agent = env.agent(
        3,
        vec![
            json!({ "whenPrompt": "(dev-2)", "onceFile": env.once("fail"), "steps": [
                { "result": { "isError": true, "text": "out of tokens" } }
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine.create_task("Fail", "", agent, false).await.unwrap();
    let t = run_to_end(&engine, &task.id).await;
    let run = t.run.as_ref().unwrap();
    assert_eq!(run.state, RunState::Failed);
    assert_eq!(run.subtask_id.as_deref(), Some("dev-2"));
    assert!(run.error.as_deref().unwrap().contains("out of tokens"));
    assert!(
        env.prompts_with("(dev-3)").is_empty(),
        "nothing after a failure runs"
    );

    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    assert_eq!(env.prompts_with("(dev-1)").len(), 1);
    assert_eq!(env.prompts_with("(dev-3)").len(), 1);
}

// 6 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_hanging_agent_fails_with_a_timeout() {
    let env = Env::new().await;
    env.settings(|s| s.timeouts.idle_minutes = 0.01).await; // 0.6 s
    let agent = env.agent(1, vec![hang_once(&env, "(dev-1)", vec![])]);
    let engine = env.engine().await;
    let task = engine.create_task("Hang", "", agent, false).await.unwrap();
    let t = run_to_end(&engine, &task.id).await;
    let run = t.run.as_ref().unwrap();
    assert_eq!(run.state, RunState::Failed);
    assert!(
        run.error.as_deref().unwrap().contains("timed out"),
        "{run:?}"
    );
}

// 7 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn planning_with_approval_discusses_waits_revises_and_leaves_no_files() {
    let env = Env::new().await;
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "# Planning: discussion turn 1", "steps": [
                { "spawnChild": { "command": "echo leak > leak.txt" } },
                { "sleepMs": 200 },
                structured(turn_question("D-1", "Cursor or offset?"))
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Plan me", "", agent, true)
        .await
        .unwrap();

    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.planning.stage, PlanningStage::Discussing);
    let d = &t.planning.discussion;
    assert_eq!(d.nodes.len(), 1);
    assert_eq!(d.question.as_ref().unwrap().text, "Cursor or offset?");
    assert!(d.pending.is_none() && d.session.is_some() && d.turns == 1);
    assert!(
        !env.worktree(&task.id).join("leak.txt").exists(),
        "a planning agent's file survived"
    );
    assert!(
        engine.reply(&task.id, "  ").await.is_err(),
        "a reply needs words"
    );

    engine.reply(&task.id, "cursor, please").await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(
        t.planning.stage,
        PlanningStage::PlanReady,
        "the discussion ended, and the plan waits for approval"
    );
    // The second turn resumed the first turn's session and carried the reply.
    let second = &env.prompts_with("# Planning: discussion turn 2")[0];
    assert_eq!(second["resume"], true);
    let second = second["prompt"].as_str().unwrap();
    assert!(second.contains("# The user says\n\ncursor, please"));
    assert!(
        second.contains("**Task:** Plan me"),
        "a resumed turn sees the task as it stands"
    );
    let words = engine.discussion(&task.id).await.unwrap();
    let said: Vec<_> = words.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[1] == "cursor, please" && said[2].starts_with("Decided"));
    assert!(
        env.prompts_with("# Planning: implementation plan")[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("**cursor**"),
        "the decision must reach the plan prompt"
    );

    engine.revise_plan(&task.id, "more detail").await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(t.planning.plan.as_deref().unwrap().contains("REVISED"));
    assert_eq!(t.planning.stage, PlanningStage::PlanReady);

    engine.approve_plan(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);

    // One planning session from the first question to the subtasks: the plan, the revision and the
    // subtasks resume the session the discussion started, so none of them needs the transcript.
    let arg = |r: &Value, flag: &str| -> Option<String> {
        let args: Vec<String> = serde_json::from_value(r["args"].clone()).unwrap();
        let i = args.iter().position(|a| a == flag)?;
        args.get(i + 1).cloned()
    };
    let first = &env.prompts_with("# Planning: discussion turn 1")[0];
    let started = arg(first, "--session-id").expect("the first turn starts the session");
    for needle in [
        "# Planning: discussion turn 2",
        "# Planning: implementation plan",
        "Revise the implementation plan",
        "Break the approved plan",
    ] {
        let r = &env.prompts_with(needle)[0];
        assert_eq!(
            arg(r, "--resume").as_deref(),
            Some(started.as_str()),
            "{needle} did not resume the planning session"
        );
        assert!(
            !r["prompt"].as_str().unwrap().contains("# The discussion\n"),
            "{needle}: a resumed step needs no transcript"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_run_log_starts_with_the_model_and_effort_its_command_carried() {
    let env = Env::new().await;
    let mut agent = env.agent(1, vec![]);
    agent.model = Some("mock-model".into());
    agent.mode = Some("high".into());
    let engine = env.engine().await;
    let task = engine
        .create_task("Logged", "", agent, false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    let mut starts = 0;
    for entry in std::fs::read_dir(&runs).unwrap().filter_map(|e| e.ok()) {
        if !entry
            .file_name()
            .to_string_lossy()
            .ends_with(".events.ndjson")
        {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let first = text.lines().next().unwrap();
        assert!(
            first.contains(r#""model":"mock-model""#) && first.contains(r#""mode":"high""#),
            "{first}"
        );
        starts += 1;
    }
    assert!(
        starts >= 3,
        "plan, subtasks, dev and QA each log a start line"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_tool_calls_are_logged_and_a_reviews_are_kept_for_human_review() {
    let env = Env::new().await;
    let refused = |mut step: Value, command: &str| {
        step["result"]["denials"] = json!([
            { "tool_name": "Bash", "tool_use_id": "t", "tool_input": { "command": command } }
        ]);
        step
    };
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "(qa-1)", "steps": [
                refused(structured(qa_pass()), "node tests/_qa2.js")
            ]}),
            json!({ "whenPrompt": "(dev-1)", "steps": [
                refused(dev_answer("dev-1"), "rm -rf node_modules")
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Denied", "", agent, false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    // Only the review run's refusal is kept on the task.
    assert_eq!(t.review.denials.len(), 1, "{:?}", t.review.denials);
    let d = &t.review.denials[0];
    assert_eq!(
        (d.subtask.as_str(), d.tool.as_str(), d.input.as_str()),
        ("qa-1", "Bash", "node tests/_qa2.js")
    );
    assert_eq!(d.round, t.review_round());
    // Both are in their run's log.
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    let logs: String = std::fs::read_dir(&runs)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".events.ndjson"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert!(logs.contains("Denied by the permission check: Bash `node tests/_qa2.js`"));
    assert!(logs.contains("Denied by the permission check: Bash `rm -rf node_modules`"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_session_counts_only_what_each_run_added() {
    let env = Env::new().await;
    // Like Claude Code, the mock reports the session's running total.
    let costing = |mut step: Value, total: f64| {
        step["result"]["costUsd"] = json!(total);
        step
    };
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "# Planning: discussion turn 1", "steps": [
                costing(structured(turn_question("D-1", "Cursor or offset?")), 1.0)
            ]}),
            json!({ "whenPrompt": "# Planning: discussion turn 2", "steps": [
                costing(structured(turn_done(&[("D-1", "Cursor or offset?", "cursor")])), 1.5)
            ]}),
            json!({ "whenPrompt": "# Planning: implementation plan", "steps": [
                costing(structured(json!({ "plan": PLAN })), 2.25)
            ]}),
            // A dev answer that cannot be read gets a repair turn in the same session.
            json!({ "whenPrompt": "Your answer could not be used", "steps": [
                costing(dev_answer("dev-1"), 0.6)
            ]}),
            json!({ "whenPrompt": "(dev-1)", "steps": [
                { "result": { "text": "not an answer", "costUsd": 0.4 } }
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine.create_task("Cost", "", agent, true).await.unwrap();
    run_to_end(&engine, &task.id).await;
    engine.reply(&task.id, "cursor").await.unwrap();
    engine.wait_idle(&task.id).await;
    engine.approve_plan(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;

    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    // Turns at 1.0 then 1.5, the plan at 2.25, the subtasks at 0 (below the total: nothing).
    assert!(
        (t.usage.planning.cost_usd - 2.25).abs() < 1e-9,
        "{:?}",
        t.usage
    );
    // The repair turn's 0.6 includes the first answer's 0.4.
    assert!((t.usage.dev.cost_usd - 0.6).abs() < 1e-9, "{:?}", t.usage);
    // Only sessions a later run may resume keep a total: the planning one and the last run's own,
    // not the finished development session.
    assert!(t.usage.sessions.len() <= 2, "{:?}", t.usage.sessions);
    assert!(
        t.usage.sessions.values().all(|v| (v - 0.6).abs() > 1e-9),
        "{:?}",
        t.usage.sessions
    );

    // A resumed run's log says what it cost itself, beside the session total.
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    let logs: String = std::fs::read_dir(&runs)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".events.ndjson"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert!(logs.contains(r#""costUsd":1.5,"ownCostUsd":0.5"#), "{logs}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_without_the_planning_session_gets_the_conversation_and_a_replan_starts_fresh() {
    let env = Env::new().await;
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "# Planning: discussion turn 1", "steps": [
                structured(turn_question("D-1", "Cursor or offset?"))
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Plan me", "", agent, true)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    // The session is lost (another CLI's, or expired and forgotten).
    TaskStore::new(&env.project)
        .update(&task.id, |t| {
            t.planning.discussion.session = None;
            Ok(())
        })
        .await
        .unwrap();
    engine.reply(&task.id, "cursor, please").await.unwrap();
    engine.wait_idle(&task.id).await;
    // Turn 2 ran fresh with the transcript and started a new session, which the plan resumes.
    let turn2 = &env.prompts_with("# Planning: discussion turn 2")[0];
    assert_eq!(turn2["resume"], false);
    assert_eq!(
        env.prompts_with("# Planning: implementation plan")[0]["resume"],
        true
    );
    // Without a session at all, the plan step gets the conversation.
    TaskStore::new(&env.project)
        .update(&task.id, |t| {
            t.planning.discussion.session = None;
            Ok(())
        })
        .await
        .unwrap();
    engine.revise_plan(&task.id, "more detail").await.unwrap();
    engine.wait_idle(&task.id).await;
    let revision = &env.prompts_with("Revise the implementation plan")[0];
    assert_eq!(revision["resume"], false);
    let text = revision["prompt"].as_str().unwrap();
    assert!(text.contains("# The discussion\n"), "{text}");
    assert!(text.contains("**The user:** cursor, please"), "{text}");

    engine.approve_plan(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    assert!(t.planning.discussion.session.is_some());
    // A replan forgets the session: development changed the code the planner remembers.
    engine.move_task(&task.id, Phase::Planning).await.unwrap();
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(t.planning.discussion.session.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_planning_session_the_cli_lost_is_replaced_within_the_same_step() {
    let env = Env::new().await;
    // Resumed, the plan fails as a CLI does for a session it no longer has; fresh, it works.
    let lost = json!({ "whenPrompt": "# Planning: implementation plan",
        "resumeSteps": [{ "result": { "isError": true, "text": "No conversation found with session ID" } }],
        "steps": [structured(json!({ "plan": PLAN }))] });
    let agent = env.agent(
        1,
        vec![
            lost,
            json!({ "whenPrompt": "# Planning: discussion turn 1", "steps": [
                structured(turn_question("D-1", "Cursor or offset?"))
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Plan me", "", agent, true)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    engine.reply(&task.id, "cursor, please").await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.planning.stage, PlanningStage::PlanReady, "{:?}", t.run);
    assert!(t.run.is_none(), "no failed run waits for the user");
    let plans = env.prompts_with("# Planning: implementation plan");
    assert_eq!(plans.len(), 2);
    assert_eq!(plans[0]["resume"], true);
    assert_eq!(plans[1]["resume"], false);
    assert!(
        plans[1]["prompt"]
            .as_str()
            .unwrap()
            .contains("**The user:** cursor, please"),
        "the fresh session gets the conversation"
    );
    // The new session is the planning session from now on.
    assert!(t.planning.discussion.session.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_plan_step_sends_missed_decisions_back_once_and_skip_goes_straight_to_the_plan() {
    let env = Env::new().await;
    let missed = json!({ "whenPrompt": "# Planning: implementation plan", "onceFile": env.once("missed"),
        "steps": [structured(json!({ "plan": "", "missed": [
            { "question": "What page size?", "recommendation": "50", "why": "the plan needs it" }
        ] }))] });
    let third = json!({ "whenPrompt": "# Planning: discussion turn 3", "steps": [
        structured(json!({ "kind": "done", "message": "Done", "nodes": [
            { "id": "D-1", "question": "Cursor or offset?", "recommendation": "", "dependsOn": [],
              "status": "resolved", "decision": "cursor" },
            { "id": "D-2", "question": "What page size?", "recommendation": "50", "dependsOn": [],
              "status": "resolved", "decision": "50" }
        ] }))
    ]});
    let engine = env.engine().await;
    let task = engine
        .create_task("Missed", "", env.agent(1, vec![missed, third]), true)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    engine.reply(&task.id, "cursor").await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    // The plan step found D-2 missing: the discussion took it up on its own and settled it.
    let d = &t.planning.discussion;
    assert!(d.missed_used, "{t:?}");
    assert_eq!(d.nodes.len(), 2);
    assert_eq!(t.planning.stage, PlanningStage::PlanReady, "{t:?}");
    let turn3 = &env.prompts_with("# Planning: discussion turn 3")[0];
    assert!(
        turn3["prompt"]
            .as_str()
            .unwrap()
            .contains("# The plan step found\n\nBefore writing the plan")
    );
    // The second plan prompt may not send anything back again.
    let plans = env.prompts_with("# Planning: implementation plan");
    assert_eq!(plans.len(), 2);
    assert!(
        plans[1]["prompt"]
            .as_str()
            .unwrap()
            .contains("`missed` stays empty")
    );

    // Skip: no turns at all, straight to the plan.
    let skip = engine
        .create_task("Skip", "", env.agent(1, vec![]), true)
        .await
        .unwrap();
    engine.skip_discussion(&skip.id).await.unwrap();
    engine.wait_idle(&skip.id).await;
    let t = engine.get_task(&skip.id).await.unwrap().unwrap();
    assert_eq!(t.planning.stage, PlanningStage::PlanReady);
    assert!(t.planning.discussion.skipped && t.planning.discussion.turns == 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_diagram_the_page_could_not_draw_is_fixed_once_in_place() {
    let env = Env::new().await;
    let plan = "# Plan\n\n## Overview\nPage the list.\n\n```mermaid\nflowchart LR\n  A(list (old)) --> B\n```\n\n## Implementation Steps\n1. one\n";
    let planned = json!({ "whenPrompt": "# Planning: implementation plan", "steps": [
        structured(json!({ "plan": plan }))
    ]});
    let fix = json!({ "whenPrompt": "# Planning: fix diagrams", "steps": [
        structured(json!({ "diagrams": [{ "index": 0, "code": "flowchart LR\n  A[\"list (old)\"] --> B" }] }))
    ]});
    let engine = env.engine().await;
    let task = engine
        .create_task("Diagram", "", env.agent(1, vec![planned, fix]), true)
        .await
        .unwrap();
    engine.skip_discussion(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let blocks = vec![ca_core::task::DiagramError {
        index: 0,
        error: "Parse error on line 2".into(),
    }];
    let t = engine.fix_diagrams(&task.id, &blocks).await.unwrap();
    assert_eq!(t.planning.diagrams_tried, [0]);
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    let plan_now = t.planning.plan.as_deref().unwrap();
    assert!(plan_now.contains("A[\"list (old)\"] --> B"), "{plan_now}");
    assert!(
        plan_now.contains("## Implementation Steps\n1. one"),
        "the rest is untouched"
    );
    assert!(t.planning.diagram_fix.is_empty() && t.run.is_none());
    let prompt = &env.prompts_with("# Planning: fix diagrams")[0];
    assert!(
        prompt["prompt"]
            .as_str()
            .unwrap()
            .contains("Parse error on line 2")
    );
    // Once per plan: asking again for the same diagram does nothing.
    engine.fix_diagrams(&task.id, &blocks).await.unwrap();
    engine.wait_idle(&task.id).await;
    assert_eq!(env.prompts_with("# Planning: fix diagrams").len(), 1);
    // The plan is still waiting for approval.
    assert_eq!(t.planning.stage, PlanningStage::PlanReady);
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_while_a_diagram_fix_is_halted_drops_the_fix_and_goes_on() {
    let env = Env::new().await;
    let plan = "# Plan\n\n## Overview\nPage it.\n\n```mermaid\nflowchart LR\n  A(x (y)) --> B\n```\n\n## Steps\n1. one\n";
    let planned = json!({ "whenPrompt": "# Planning: implementation plan", "steps": [
        structured(json!({ "plan": plan }))
    ]});
    let hang = json!({ "whenPrompt": "# Planning: fix diagrams", "steps": [{ "hang": true }] });
    let engine = env.engine().await;
    let task = engine
        .create_task("Halted fix", "", env.agent(1, vec![planned, hang]), true)
        .await
        .unwrap();
    engine.skip_discussion(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let broken = vec![ca_core::task::DiagramError {
        index: 0,
        error: "Parse error".into(),
    }];
    engine.fix_diagrams(&task.id, &broken).await.unwrap();
    for _ in 0..200 {
        if engine
            .get_task(&task.id)
            .await
            .unwrap()
            .unwrap()
            .has_active_run()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The user edits the plan while the fix runs: that drops the fix; the page reports the new
    // text's broken diagram, which waits for the run to end instead of being lost.
    let edited = plan.replace("Page it.", "Page it, edited.");
    engine.edit_plan(&task.id, &edited).await.unwrap();
    let t = engine.fix_diagrams(&task.id, &broken).await.unwrap();
    assert_eq!(
        t.planning.diagram_fix.len(),
        1,
        "queued behind the running fix"
    );
    assert!(t.has_active_run());
    engine.pause(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.run.as_ref().map(|r| r.state), Some(RunState::Paused));
    // Approving does not leave the task behind the paused fix.
    engine.approve_plan(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    assert_eq!(
        t.planning.plan.as_deref(),
        Some(edited.as_str()),
        "the fix's result is not applied"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_drops_a_decision_gets_a_repair_and_a_lost_session_starts_fresh() {
    let env = Env::new().await;
    // Turn 2 first answers without D-1 (refused: repair), then properly.
    let dropped = json!({ "whenPrompt": "# Planning: discussion turn 2", "onceFile": env.once("drop"),
        "steps": [structured(json!({ "kind": "question", "message": "Next",
            "question": { "text": "Size?", "options": [], "recommendation": "50", "why": "", "node": "D-2" },
            "nodes": [{ "id": "D-2", "question": "Size?", "recommendation": "50", "dependsOn": [], "status": "open" }] }))] });
    let repaired = json!({ "whenPrompt": "the tree lost D-1", "steps": [
        structured(json!({ "kind": "question", "message": "Next",
            "question": { "text": "Size?", "options": [], "recommendation": "50", "why": "", "node": "D-2" },
            "nodes": [
                { "id": "D-1", "question": "Cursor or offset?", "recommendation": "", "dependsOn": [],
                  "status": "resolved", "decision": "cursor" },
                { "id": "D-2", "question": "Size?", "recommendation": "50", "dependsOn": ["D-1"], "status": "open" }
            ] }))
    ]});
    let engine = env.engine().await;
    let task = engine
        .create_task("Tree", "", env.agent(1, vec![dropped, repaired]), true)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    engine.reply(&task.id, "cursor").await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    let ids: Vec<_> = t
        .planning
        .discussion
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ids, ["D-1", "D-2"], "{t:?}");
    assert_eq!(t.planning.stage, PlanningStage::Discussing);

    // The planning CLI changed: the next turn starts a fresh session with the transcript.
    TaskStore::new(&env.project)
        .update(&task.id, |t| {
            t.planning.discussion.session = Some(ca_core::task::DiscussionSession {
                id: "other".into(),
                provider: ca_core::Provider::Claude,
            });
            Ok(())
        })
        .await
        .unwrap();
    engine.reply(&task.id, "50").await.unwrap();
    engine.wait_idle(&task.id).await;
    let turn3 = env.prompts_with("# Planning: discussion turn 3");
    assert_eq!(
        turn3[0]["resume"], false,
        "a session from another CLI is not resumed"
    );
    let prompt = turn3[0]["prompt"].as_str().unwrap();
    assert!(prompt.contains("# The discussion so far") && prompt.contains("**The user:** cursor"));
    assert!(
        !prompt.contains("**The user:** 50"),
        "the reply this turn answers is not repeated from the transcript"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_no_turn_answered_reaches_the_plan_and_only_turning_approval_off_starts_it() {
    let env = Env::new().await;
    // Turn 2 hangs, so the reply is never answered.
    let hang =
        json!({ "whenPrompt": "# Planning: discussion turn 2", "steps": [{ "hang": true }] });
    let engine = env.engine().await;
    let task = engine
        .create_task("Offset", "", env.agent(1, vec![hang]), true)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    // A refused reply leaves no trace in the transcript.
    let before = engine.discussion(&task.id).await.unwrap().len();
    assert!(engine.reply(&task.id, " ").await.is_err());
    assert_eq!(engine.discussion(&task.id).await.unwrap().len(), before);
    engine.reply(&task.id, "Offset, not cursor").await.unwrap();
    for _ in 0..200 {
        if engine
            .get_task(&task.id)
            .await
            .unwrap()
            .unwrap()
            .has_active_run()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    engine.pause(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    // Paused mid-turn with the reply pending; drop the paused run, as if the user moved on.
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(t.planning.discussion.pending.is_some());
    TaskStore::new(&env.project)
        .update(&task.id, |t| {
            t.run = None;
            Ok(())
        })
        .await
        .unwrap();
    let mut title = serde_json::Map::new();
    title.insert("title".into(), json!("Offset paging"));
    engine.patch_task(&task.id, &title).await.unwrap();
    assert!(
        !engine.is_running(&task.id),
        "an edit that leaves approval alone starts nothing"
    );
    // Switching approval off writes the plan, with the reply as the user's last word.
    let mut off = serde_json::Map::new();
    off.insert("requirePlanApproval".into(), json!(false));
    engine.patch_task(&task.id, &off).await.unwrap();
    engine.wait_idle(&task.id).await;
    let plan_prompt = &env.prompts_with("# Planning: implementation plan")[0];
    assert!(
        plan_prompt["prompt"]
            .as_str()
            .unwrap()
            .contains("> Offset, not cursor")
    );
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert!(
        t.planning.discussion.pending.is_none(),
        "cleared with the plan"
    );
}

// 8 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn failing_checks_start_a_rework_round_with_the_output() {
    let env = Env::new().await;
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "fixed".into(),
            command: if cfg!(windows) {
                "if not exist fixed.txt (echo fixed.txt is missing&& exit 1)".into()
            } else {
                "test -f fixed.txt || (echo fixed.txt is missing; exit 1)".into()
            },
        }]);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Checks", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    let rework = t.subtask("rework-1").unwrap();
    assert_eq!(rework.rework_round, Some(1));
    assert_eq!(rework.title, "Rework round 1");
    assert!(
        env.prompts_with("(rework-1)")[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("fixed.txt is missing"),
        "the rework prompt must carry the check output"
    );
    assert!(t.review.checks[ROOT_REPO].passed);
    assert_eq!(t.subtask("qa-1").unwrap().status, SubtaskStatus::Done);
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_that_never_pass_wait_for_a_decision_after_the_limit() {
    let env = Env::new().await;
    // Each rework changes something and the check prints the new HEAD: a different failure each
    // round, so only the limit stops it.
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "always".into(),
            command: "git rev-parse HEAD&& exit 1".into(),
        }]);
        s.rework_limit = Some(2);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task(
            "Never",
            "",
            env.agent(
                1,
                vec![
                    json!({ "whenPrompt": "(rework-1)", "steps": [
                        { "write": { "path": "fixed.txt", "content": "one" } }, dev_answer("one")
                    ]}),
                    json!({ "whenPrompt": "(rework-2)", "steps": [
                        { "write": { "path": "fixed.txt", "content": "two" } }, dev_answer("two")
                    ]}),
                ],
            ),
            false,
        )
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::AiReview, "{t:?}");
    assert_eq!(t.review.rework_count, 2);
    assert_eq!(
        t.review.decision.as_ref().map(|d| d.reason),
        Some(DecisionReason::Limit)
    );
    assert!(
        engine
            .move_task(&task.id, Phase::HumanReview)
            .await
            .is_err(),
        "a drag cannot skip the decision"
    );
    engine
        .accept_findings(&task.id, "known flaky")
        .await
        .unwrap();
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview);
    let qa = t.subtask("qa-1").unwrap();
    assert_eq!(qa.status, SubtaskStatus::Skipped);
    assert!(qa.skipped_reason.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_cannot_run_waits_for_the_user_without_a_rework() {
    let env = Env::new().await;
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "missing".into(),
            command: "no-such-tool-for-code-automata --version".into(),
        }]);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Missing tool", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::AiReview, "{t:?}");
    assert_eq!(t.review.rework_count, 0, "no round spent on it");
    assert_eq!(
        t.review.decision.as_ref().map(|d| d.reason),
        Some(DecisionReason::ChecksCannotRun)
    );
    assert!(t.review.checks["."].cannot_run);
}

#[tokio::test(flavor = "multi_thread")]
async fn checks_failing_the_same_way_twice_stop_after_one_rework() {
    let env = Env::new().await;
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "same".into(),
            command: "echo broken&& exit 1".into(),
        }]);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Same failure", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::AiReview, "{t:?}");
    assert_eq!(t.review.rework_count, 1, "one round, then the user");
    assert_eq!(
        t.review.decision.as_ref().map(|d| d.reason),
        Some(DecisionReason::ChecksStuck)
    );
    let rework = t.subtask("rework-1").unwrap();
    assert!(
        rework
            .detail
            .contains("If it passes for you, the difference is the environment"),
        "{}",
        rework.detail
    );
}

/// The project's `.nvmrc` names an installed node (a fake nvm folder): the checks and the agents
/// both get it first on their PATH, and the check's output says so.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_node_version_a_project_pins_runs_its_checks_and_agents() {
    let env = Env::new().await;
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".nvm/versions/node/v20.11.1/bin");
    std::fs::create_dir_all(&bin).unwrap();
    common::write_script(&bin.join("node"), "#!/bin/sh\necho pinned-node\n");
    std::fs::write(env.repo.path.join(".nvmrc"), "20\n").unwrap();
    git(&env.repo.path, &["add", ".nvmrc"]);
    git(&env.repo.path, &["commit", "-q", "-m", "pin node"]);
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "which node".into(),
            command: "node; exit 1".into(),
        }]);
    })
    .await;
    let bins = env.bins().with_home(home.path());
    let engine = Engine::open(env.project.clone(), bins).await.unwrap();
    let task = engine
        .create_task("Pinned", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    let details = t.review.checks["."].details.clone().unwrap_or_default();
    assert!(
        details.contains("[Node v20.11.1, from .nvmrc]"),
        "{details}"
    );
    assert!(details.contains("pinned-node"), "{details}");
    let dev = &env.prompts_with("(dev-1)")[0];
    assert!(
        dev["path"]
            .as_str()
            .unwrap()
            .starts_with(bin.to_str().unwrap()),
        "{dev}"
    );
}

// 9 ------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_qa_verdict_starts_rework_and_qa_changes_are_discarded() {
    let env = Env::new().await;
    let agent = env.agent(
        1,
        vec![json!({ "whenPrompt": "(qa-1)", "onceFile": env.once("qa"), "steps": [
            { "spawnChild": { "command": "echo x > qa-leak.txt&& git add -A&& git -c user.email=q@q -c user.name=q commit -qm qa-commit" } },
            { "sleepMs": 300 },
            structured(json!({ "summary": "broken", "rulings": [], "findings": [
                { "kind": "fix", "title": "the cursor is ignored", "file": "src/api.rs", "line": 4,
                  "scenario": "GET /items?cursor=abc returns the first page" }
            ] }))
        ]})],
    );
    let engine = env.engine().await;
    let task = engine.create_task("QA", "", agent, false).await.unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    assert!(
        env.prompts_with("(rework-1)")[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("the cursor is ignored")
    );
    let f = t.finding("F-1").unwrap();
    assert_eq!(
        f.status,
        FindingStatus::Closed,
        "the second round closed it"
    );
    assert_eq!(t.subtask("rework-1").unwrap().fixes, ["F-1"]);
    let wt = env.worktree(&task.id);
    assert!(!wt.join("qa-leak.txt").exists());
    let log = git(&wt, &["log", "--format=%s"]);
    assert!(
        !log.contains("qa-commit"),
        "a QA agent's commit reached the branch: {log}"
    );
}

// 10 -----------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_second_engine_on_the_same_project_is_refused() {
    let env = Env::new().await;
    let _first = env.engine().await;
    let second = Engine::open(env.project.clone(), env.bins()).await;
    assert!(matches!(second, Err(CoreError::ProjectLocked { .. })));
}

// 11 -----------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn skipping_the_paused_subtask_moves_on_to_the_next() {
    let env = Env::new().await;
    let agent = env.agent(3, vec![hang_once(&env, "(dev-2)", vec![])]);
    let engine = env.engine().await;
    let task = engine.create_task("Skip", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "dev-2 running",
        |t| {
            t.run
                .as_ref()
                .is_some_and(|r| r.subtask_id.as_deref() == Some("dev-2") && r.pid.is_some())
        },
    )
    .await;
    engine.pause(&task.id).await.unwrap();
    let t = engine.skip_subtask(&task.id, "dev-2").await.unwrap();
    assert!(t.run.is_none(), "the skipped subtask's run is over");
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    assert_eq!(t.subtask("dev-2").unwrap().status, SubtaskStatus::Skipped);
    assert_eq!(t.subtask("dev-3").unwrap().status, SubtaskStatus::Done);
}

// P3-14 --------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_moved_by_hand_fails_checks_once_instead_of_looping() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Moved", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;

    // Back to AI review with checks due, and a commit made by hand in the worktree.
    let wt = env.worktree(&task.id);
    std::fs::write(wt.join("hand.txt"), "by hand").unwrap();
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-qm", "by hand"]);
    TaskStore::new(engine.project())
        .update(&task.id, |t| {
            t.phase = Phase::AiReview;
            t.review.checks.clear();
            if let Some(q) = t.subtask_mut("qa-1") {
                q.status = SubtaskStatus::Pending;
                q.verdict = None;
                q.finished_at = None;
            }
            Ok(())
        })
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    let run = t.run.as_ref().unwrap();
    assert_eq!(run.kind, RunKind::Checks);
    assert_eq!(run.state, RunState::Failed);
    assert!(
        run.error
            .as_deref()
            .unwrap()
            .contains("not at the last checkpoint"),
        "{run:?}"
    );
}

// Triage (setting, off by default) -----------------------------------------------------------

async fn paused_with_partial_work(env: &Env, verdict: &str) -> (Engine, String) {
    env.settings(|s| s.triage_on_resume = true).await;
    let agent = env.agent(
        2,
        vec![
            json!({ "whenPrompt": "A developer was interrupted", "steps": [
                structured(json!({ "verdict": verdict, "reason": "judged" }))
            ]}),
            hang_once(
                env,
                "(dev-1)",
                vec![json!({ "write": { "path": "partial.txt", "content": "half" } })],
            ),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Triage", "", agent, false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    let wt = env.worktree(&task.id);
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "dev-1 running with partial work",
        |t| t.run.as_ref().is_some_and(|r| r.pid.is_some()) && wt.join("partial.txt").exists(),
    )
    .await;
    engine.pause(&task.id).await.unwrap();
    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    (engine, task.id)
}

/// Triage shares the resumed step's run id and attempt; its log must still be its own, so the
/// run list shows each agent run with its own start and outcome.
#[tokio::test(flavor = "multi_thread")]
async fn triage_logs_apart_from_the_resumed_dev_run() {
    let env = Env::new().await;
    let (engine, id) = paused_with_partial_work(&env, "partial").await;
    let runs = engine.run_logs(&id).await.unwrap();
    let triage: Vec<_> = runs.iter().filter(|r| r.label == "triage").collect();
    assert_eq!(triage.len(), 1, "{runs:?}");
    assert_eq!(triage[0].subtask_id.as_deref(), Some("dev-1"));
    let resumed = runs
        .iter()
        .find(|r| {
            r.label == "run" && r.run_id == triage[0].run_id && r.attempt == triage[0].attempt
        })
        .expect("the resumed dev run has its own log");
    assert_ne!(resumed.name, triage[0].name);
    for run in &runs {
        let lines = engine.run_log(&id, &run.name).await.unwrap();
        let starts = lines
            .iter()
            .filter(|l| matches!(l, ca_core::engine::runlog::RunLogLine::Start { .. }))
            .count();
        assert_eq!(starts, 1, "{}: {lines:?}", run.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn triage_done_checkpoints_the_partial_work_and_moves_on() {
    let env = Env::new().await;
    let (engine, id) = paused_with_partial_work(&env, "done").await;
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    assert!(
        env.prompts_with("You were interrupted").is_empty(),
        "no resume run needed"
    );
    let wt = env.worktree(&id);
    let files = git(
        &wt,
        &[
            "show",
            "--name-only",
            "--format=",
            t.subtask("dev-1").unwrap().checkpoints[ROOT_REPO].as_str(),
        ],
    );
    assert!(
        files.contains("partial.txt"),
        "the partial work is dev-1's checkpoint: {files}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn triage_broken_discards_the_partial_work_and_redoes_the_subtask() {
    let env = Env::new().await;
    let (engine, id) = paused_with_partial_work(&env, "broken").await;
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    let wt = env.worktree(&id);
    assert!(
        !wt.join("partial.txt").exists(),
        "broken partial work was kept"
    );
    assert_eq!(
        env.prompts_with("# Your subtask: Step 1 (dev-1)").len(),
        2,
        "dev-1 redone from scratch"
    );
    assert_eq!(env.prompts_with("A developer was interrupted").len(), 1);
    assert!(env.prompts_with("You were interrupted").is_empty());
}

// Round-1 review regressions ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_session_resume_starts_fresh_next_time_and_a_halted_step_takes_agent_edits() {
    let env = Env::new().await;
    let agent = env.agent(
        1,
        vec![
            hang_once(&env, "(dev-1)", vec![json!({ "write": { "path": "half.txt", "content": "h" } })]),
            json!({ "whenPrompt": "You were interrupted", "onceFile": env.once("expired"), "steps": [
                { "result": { "isError": true, "text": "session not found" } }
            ]}),
        ],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Session", "", agent.clone(), false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "dev-1 running",
        |t| {
            t.run
                .as_ref()
                .is_some_and(|r| r.subtask_id.as_deref() == Some("dev-1") && r.pid.is_some())
        },
    )
    .await;
    // The pid is recorded at spawn, before the agent writes; a slow runner (Windows CI) could
    // pause it before the partial work exists, and then there is nothing for the prompt to show.
    let half = env.worktree(&task.id).join("half.txt");
    for _ in 0..200 {
        if half.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(half.exists(), "the agent never wrote its partial work");
    engine.pause(&task.id).await.unwrap();

    let mut patch = serde_json::Map::new();
    let cursor = json!({ "provider": "cursor" });
    patch.insert(
        "agents".into(),
        json!({ "planning": cursor, "dev": cursor, "qa": cursor }),
    );
    let moved = engine.patch_task(&task.id, &patch).await.unwrap();
    assert_eq!(moved.agents.dev.provider, Provider::Cursor);
    assert_eq!(
        moved.run.as_ref().map(|r| r.state),
        Some(RunState::Paused),
        "an edit does not resume a paused step"
    );
    // And back, for the rest of this test.
    patch.insert(
        "agents".into(),
        serde_json::to_value(ca_core::task::PhaseAgents::same(agent)).unwrap(),
    );
    engine.patch_task(&task.id, &patch).await.unwrap();

    // Resume on the stored session fails...
    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.run.as_ref().unwrap().state, RunState::Failed);
    assert!(
        t.run.as_ref().unwrap().session_id.is_none(),
        "the dead session was kept: {:?}",
        t.run
    );
    // ...so the next resume starts a fresh session that still sees the partial work.
    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    let fresh: Vec<_> = env
        .prompts_with("Resuming an interrupted attempt")
        .into_iter()
        .filter(|r| r["resume"] == false)
        .collect();
    assert_eq!(fresh.len(), 1);
    assert!(fresh[0]["prompt"].as_str().unwrap().contains("half.txt"));
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_during_checks_stops_them_promptly() {
    let env = Env::new().await;
    let flag = env.path("checked-once");
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "slow".into(),
            command: if cfg!(windows) {
                format!(
                    "if exist \"{f}\" (exit 0) else (type nul > \"{f}\" && ping -n 31 127.0.0.1 > nul)",
                    f = flag.display()
                )
            } else {
                format!(
                    "if [ -f {f} ]; then exit 0; fi; touch {f}; sleep 30",
                    f = flag.display()
                )
            },
        }]);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Slow checks", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "checks running",
        |t| t.run.as_ref().is_some_and(|r| r.kind == RunKind::Checks),
    )
    .await;
    let began = std::time::Instant::now();
    engine.pause(&task.id).await.unwrap();
    assert!(
        began.elapsed() < Duration::from_secs(10),
        "pause waited for the check: {:?}",
        began.elapsed()
    );
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.run.as_ref().unwrap().state, RunState::Paused);
    engine.resume(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
}

/// The check's shell starts a process of its own; pausing must kill that grandchild too (a
/// process group on Unix, the Job Object on Windows).
#[tokio::test(flavor = "multi_thread")]
async fn pausing_during_checks_kills_what_the_check_started() {
    let env = Env::new().await;
    let pid_file = env.path("grandchild.pid");
    // The command after it keeps the shell from exec-ing the sleeper in its own place.
    let line = format!(
        "\"{m}\" --sleep-ms 60000 --pid-file \"{f}\" {sep} exit 0",
        m = env!("CARGO_BIN_EXE_mock-agent"),
        f = pid_file.display(),
        sep = if cfg!(windows) { "&" } else { ";" },
    );
    env.settings(|s| {
        s.checks = Some(vec![CheckCommand {
            name: "spawns".into(),
            command: line,
        }]);
    })
    .await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Checks with a grandchild", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    let mut pid = None;
    for _ in 0..400 {
        if let Ok(t) = std::fs::read_to_string(&pid_file)
            && let Ok(p) = t.trim().parse::<u32>()
        {
            pid = Some(p);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let pid = pid.expect("the check never started its child");
    assert!(alive(pid));

    engine.pause(&task.id).await.unwrap();
    let mut dead = false;
    for _ in 0..100 {
        if !alive(pid) {
            dead = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(dead, "the check's grandchild {pid} outlived the pause");
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.run.as_ref().unwrap().state, RunState::Paused);
}

#[tokio::test(flavor = "multi_thread")]
async fn skipping_a_halted_subtask_drops_its_partial_work() {
    let env = Env::new().await;
    let agent = env.agent(
        2,
        vec![hang_once(
            &env,
            "(dev-1)",
            vec![json!({ "write": { "path": "abandoned.txt", "content": "x" } })],
        )],
    );
    let engine = env.engine().await;
    let task = engine
        .create_task("Skip partial", "", agent, false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    let wt = env.worktree(&task.id);
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "partial work written",
        |_| wt.join("abandoned.txt").exists(),
    )
    .await;
    engine.pause(&task.id).await.unwrap();
    engine.skip_subtask(&task.id, "dev-1").await.unwrap();
    assert!(!wt.join("abandoned.txt").exists());
    let t = run_to_end(&engine, &task.id).await;
    let files = git(
        &wt,
        &[
            "show",
            "--name-only",
            "--format=",
            t.subtask("dev-2").unwrap().checkpoints[ROOT_REPO].as_str(),
        ],
    );
    assert!(
        !files.contains("abandoned.txt"),
        "dev-1's partial work landed in dev-2: {files}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn replying_right_as_the_driver_stops_is_not_lost() {
    for _ in 0..5 {
        let env = Env::new().await;
        let engine = env.engine().await;
        let task = engine
            .create_task("Race", "", env.agent(1, vec![]), true)
            .await
            .unwrap();
        let mut events = engine.subscribe();
        engine.start(&task.id).await.unwrap();
        // Reply the moment the first turn is written, while the driver is still leaving.
        loop {
            let _ = events.recv().await;
            let t = engine.get_task(&task.id).await.unwrap().unwrap();
            if t.planning.stage == PlanningStage::Discussing {
                break;
            }
        }
        engine.reply(&task.id, "cursor").await.unwrap();
        engine.wait_idle(&task.id).await;
        let t = engine.get_task(&task.id).await.unwrap().unwrap();
        assert_eq!(
            t.planning.stage,
            PlanningStage::PlanReady,
            "the reply was dropped"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_bad_task_does_not_stop_the_project_opening() {
    let env = Env::new().await;
    let store = TaskStore::new(&env.project);
    let task = store
        .create(Task::new("Bad", "", env.agent(1, vec![])))
        .await
        .unwrap();
    // Running under some other boot, and invalid: a finished dev subtask with no finish time.
    let path = env.project.tasks_dir().join(&task.id).join("task.json");
    let mut json: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["phase"] = "in_progress".into();
    json["subtasks"] = json!([
        { "id": "dev-1", "kind": "dev", "title": "a", "detail": "a", "status": "done" },
        { "id": "dev-2", "kind": "dev", "title": "b", "detail": "b", "status": "pending" },
        { "id": "qa-1", "kind": "qa", "title": "q", "detail": "q", "status": "pending" }
    ]);
    json["run"] = json!({ "id": "run-x", "kind": "dev", "state": "running", "subtaskId": "dev-2",
        "attempt": 1, "bootId": "boot-gone", "startedAt": 1, "updatedAt": 1 });
    std::fs::write(&path, json.to_string()).unwrap();

    let engine = env.engine().await;
    assert_eq!(
        engine.reconcile_problems().len(),
        1,
        "{:?}",
        engine.reconcile_problems()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_during_a_running_task_answer_promptly() {
    let env = Env::new().await;
    let agent = env.agent(3, vec![hang_once(&env, "(dev-2)", vec![])]);
    let engine = env.engine().await;
    let task = engine.create_task("Busy", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();
    // Hit it repeatedly while it moves from planning through dev-1 to dev-2, between-step gaps
    // included: every call must answer within the settle bound, never wait for the task.
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        let began = std::time::Instant::now();
        let r = engine.skip_subtask(&task.id, "dev-3").await;
        assert!(
            began.elapsed() < Duration::from_secs(8),
            "a command waited {:?}",
            began.elapsed()
        );
        match r {
            Err(e) if e.to_string().contains("pause the task") => {}
            Err(e) if e.to_string().contains("no subtask") => {} // still planning
            Err(e) => panic!("unexpected error: {e}"),
            Ok(_) => break,
        }
    }
    engine.pause(&task.id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake gh is a shell script
async fn a_done_tasks_worktree_can_be_removed_and_comes_back_on_reopen() {
    let env = Env::new().await;
    fake_gh(&env, "echo https://github.com/example/repo/pull/9");
    let (engine, id) = reviewed_task_with_remote(&env, true).await;
    let wt = env.worktree(&id);
    let branch = format!("code-automata/{id}");
    let tip = git(&wt, &["rev-parse", "HEAD"]);

    // Not before the task is done.
    let err = engine.delete_worktree(&id, false).await.unwrap_err();
    assert!(err.to_string().contains("not done"), "{err}");
    assert!(wt.exists());
    let listed = engine.worktrees().await.unwrap();
    assert!(!listed[0].task_done && !listed[0].orphan);

    engine.move_task(&id, Phase::Done).await.unwrap();
    assert!(engine.worktrees().await.unwrap()[0].task_done);
    engine.delete_worktree(&id, false).await.unwrap();
    assert!(!wt.exists(), "the folder is gone");
    assert_eq!(
        git(&env.repo.path, &["rev-parse", &branch]),
        tip,
        "the branch keeps the work"
    );
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::Done, "the task stays");
    assert!(engine.worktrees().await.unwrap().is_empty());
    let err = engine.create_pull_request(&id).await.unwrap_err();
    assert!(err.to_string().contains("reopen"), "{err}");

    // Reopening brings the worktree back on the same branch.
    engine.move_task(&id, Phase::HumanReview).await.unwrap();
    assert!(wt.exists());
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), tip);
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), branch);
    assert_eq!(
        pr_url(&engine, &id).await,
        "https://github.com/example/repo/pull/9"
    );

    // Done again, removed again, then the task deleted: the branch goes with it.
    engine.move_task(&id, Phase::Done).await.unwrap();
    engine.delete_worktree(&id, false).await.unwrap();
    engine.delete_task(&id).await.unwrap();
    assert!(engine.get_task(&id).await.unwrap().is_none());
    let branches = git(&env.repo.path, &["branch", "--list", &branch]);
    assert!(branches.is_empty(), "{branches}");
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_and_restoring_a_done_worktree_guards_the_users_work() {
    let env = Env::new().await;
    let agent = env.agent(1, vec![]);
    let engine = Engine::open(env.project.clone(), env.bins()).await.unwrap();
    let id = engine
        .create_task("Guarded", "", agent, false)
        .await
        .unwrap()
        .id;
    let t = run_to_end(&engine, &id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    engine.move_task(&id, Phase::Done).await.unwrap();
    let wt = env.worktree(&id);
    let branch = format!("code-automata/{id}");

    // Uncommitted changes are not on the branch: refused unless forced.
    std::fs::write(wt.join("hand-edit.txt"), "mine").unwrap();
    let err = engine.delete_worktree(&id, false).await.unwrap_err();
    assert!(err.to_string().contains("uncommitted"), "{err}");
    assert!(wt.exists());
    engine.delete_worktree(&id, true).await.unwrap();
    assert!(!wt.exists());

    // Moving a done task to Done again does not bring the worktree back.
    engine.move_task(&id, Phase::Done).await.unwrap();
    assert!(!wt.exists());

    // A leftover plain folder (a removal that failed partway) is not taken for the worktree:
    // git run in it would act on the main checkout.
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join("leftover.txt"), "x").unwrap();
    engine.move_task(&id, Phase::HumanReview).await.unwrap();
    assert_eq!(git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), branch);
    // Compared as paths: git prints forward slashes on Windows.
    let resolved =
        |p: &std::path::Path| ca_core::util::plain_path(std::fs::canonicalize(p).unwrap());
    assert_eq!(
        resolved(std::path::Path::new(&git(
            &wt,
            &["rev-parse", "--show-toplevel"]
        ))),
        resolved(&wt),
        "the folder is the task's own worktree now"
    );
    assert!(!wt.join("leftover.txt").exists());

    // The branch checked out in the main checkout: reopening says where, instead of git's error.
    engine.move_task(&id, Phase::Done).await.unwrap();
    engine.delete_worktree(&id, false).await.unwrap();
    git(&env.repo.path, &["checkout", "-q", &branch]);
    let err = engine.move_task(&id, Phase::HumanReview).await.unwrap_err();
    assert!(err.to_string().contains("is checked out in"), "{err}");
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(
        t.phase,
        Phase::Done,
        "the refused reopen did not move the task"
    );
    git(&env.repo.path, &["checkout", "-q", "main"]);
    engine.move_task(&id, Phase::HumanReview).await.unwrap();
    assert!(wt.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn reopening_never_removes_a_worktree_that_may_hold_the_users_work() {
    let env = Env::new().await;
    let agent = env.agent(1, vec![]);
    let engine = Engine::open(env.project.clone(), env.bins()).await.unwrap();
    let id = engine
        .create_task("Kept", "", agent, false)
        .await
        .unwrap()
        .id;
    assert_eq!(run_to_end(&engine, &id).await.phase, Phase::HumanReview);
    engine.move_task(&id, Phase::Done).await.unwrap();
    let wt = env.worktree(&id);
    let branch = format!("code-automata/{id}");

    // The user switched the done task's worktree to another branch and has work in it.
    git(&wt, &["checkout", "-q", "-b", "my-experiment"]);
    std::fs::write(wt.join("my-work.txt"), "mine").unwrap();
    let err = engine.move_task(&id, Phase::HumanReview).await.unwrap_err();
    assert!(
        err.to_string().contains("is on my-experiment") && err.to_string().contains(&branch),
        "{err}"
    );
    assert!(wt.join("my-work.txt").exists(), "the user's work is kept");
    assert_eq!(
        engine.get_task(&id).await.unwrap().unwrap().phase,
        Phase::Done
    );
    git(&wt, &["checkout", "-q", &branch]);
    std::fs::remove_file(wt.join("my-work.txt")).unwrap();
    engine.move_task(&id, Phase::HumanReview).await.unwrap();

    // A worktree git cannot read (its admin entry gone, a `.git` file pointing nowhere).
    engine.move_task(&id, Phase::Done).await.unwrap();
    engine.delete_worktree(&id, false).await.unwrap();
    std::fs::create_dir_all(&wt).unwrap();
    std::fs::write(wt.join(".git"), "gitdir: /nonexistent/worktrees/x\n").unwrap();
    std::fs::write(wt.join("my-work.txt"), "mine").unwrap();
    let err = engine.move_task(&id, Phase::HumanReview).await.unwrap_err();
    assert!(err.to_string().contains("could not be read"), "{err}");
    assert!(wt.join("my-work.txt").exists(), "the user's work is kept");
    assert_eq!(
        engine.get_task(&id).await.unwrap().unwrap().phase,
        Phase::Done
    );
}

/// The one repository's pull request of a one-repository task's report.
#[cfg(unix)]
fn pushed(report: ca_core::engine::pr::PrReport) -> ca_core::task::PullRequest {
    match report.rows.into_iter().next().map(|r| r.result) {
        Some(ca_core::engine::pr::PrResult::Pushed { pull_request, .. }) => pull_request,
        other => panic!("expected a pushed pull request, got {other:?}"),
    }
}

/// Plan A is done; a replan's first subtask is paused mid-run. Returns the engine, the task id and
/// plan A's last commit.
async fn replan_paused_on_dev_1(env: &Env) -> (Engine, String, String) {
    let engine = env.engine().await;
    let task = engine
        .create_task("Replan", "", env.agent(2, vec![]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview);
    let wt = env.worktree(&task.id);
    let plan_a = git(&wt, &["rev-parse", "HEAD"]);
    assert_eq!(commits_since(&wt, t.base_commit(ROOT_REPO).unwrap()), 2);

    // The new plan's dev-1 hangs once, after writing something.
    env.agent(
        2,
        vec![hang_once(
            env,
            "(dev-1)",
            vec![json!({ "write": { "path": "new.txt", "content": "new" } })],
        )],
    );
    engine.move_task(&task.id, Phase::Planning).await.unwrap();
    engine.approve_plan(&task.id).await.unwrap();
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "the new dev-1 running",
        |t| {
            t.run
                .as_ref()
                .is_some_and(|r| r.subtask_id.as_deref() == Some("dev-1") && r.pid.is_some())
                && wt.join("new.txt").exists()
        },
    )
    .await;
    engine.pause(&task.id).await.unwrap();
    engine.wait_idle(&task.id).await;
    (engine, task.id, plan_a)
}

#[tokio::test(flavor = "multi_thread")]
async fn resuming_after_a_replan_keeps_the_earlier_plans_commits() {
    let env = Env::new().await;
    let (engine, id, plan_a) = replan_paused_on_dev_1(&env).await;
    let wt = env.worktree(&id);
    engine.resume(&id).await.unwrap();
    engine.wait_idle(&id).await;
    let t = engine.get_task(&id).await.unwrap().unwrap();
    assert_eq!(t.phase, Phase::HumanReview, "{:?}", t.run);
    assert!(
        std::process::Command::new("git")
            .args(["merge-base", "--is-ancestor", &plan_a, "HEAD"])
            .current_dir(&wt)
            .status()
            .unwrap()
            .success(),
        "plan A's commits were rewound"
    );
    assert!(wt.join("new.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn skipping_a_halted_subtask_after_a_replan_drops_only_its_own_work() {
    let env = Env::new().await;
    let (engine, id, plan_a) = replan_paused_on_dev_1(&env).await;
    let wt = env.worktree(&id);
    engine.skip_subtask(&id, "dev-1").await.unwrap();
    assert_eq!(
        git(&wt, &["rev-parse", "HEAD"]),
        plan_a,
        "plan A is still the branch"
    );
    assert!(
        !wt.join("new.txt").exists(),
        "the dropped run's work is gone"
    );
    assert!(wt.join("dev-1.txt").exists(), "plan A's work is not");
}

// Rate limits ---------------------------------------------------------------------------------

/// The first time `prompt` plays, the agent says a little, then hits its usage limit, resetting in
/// `secs` seconds (no reset time when `None`).
fn limit_once(env: &Env, prompt: &str, secs: Option<i64>) -> Value {
    let limit = match secs {
        Some(s) => json!({ "inSecs": s }),
        None => json!({}),
    };
    json!({ "whenPrompt": prompt, "onceFile": env.once(&format!("limit{prompt}")), "steps": [
        { "text": "working" },
        { "rateLimit": limit }
    ]})
}

fn now_secs() -> i64 {
    ca_core::util::now_ms() / 1000
}

async fn wait_state(engine: &Engine, id: &str, state: RunState) -> Task {
    let store = TaskStore::new(engine.project());
    wait_for(&store, id, &format!("run {state:?}"), |t| {
        t.run.as_ref().is_some_and(|r| r.state == state)
    })
    .await
}

async fn wait_phase(engine: &Engine, id: &str, phase: Phase) -> Task {
    let store = TaskStore::new(engine.project());
    wait_for(&store, id, &format!("phase {phase:?}"), |t| {
        t.phase == phase
    })
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_usage_limit_holds_every_task_on_that_cli_until_the_reset_then_resumes_them() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let agent = env.agent(1, vec![limit_once(&env, "(dev-1)", Some(3))]);
    let a = engine
        .create_task("Alpha", "", agent.clone(), false)
        .await
        .unwrap();
    engine.start(&a.id).await.unwrap();

    let limited = wait_state(&engine, &a.id, RunState::RateLimited).await;
    let run = limited.run.as_ref().unwrap();
    let resets_at = run.resets_at.unwrap();
    assert!(
        (now_secs()..=now_secs() + 3).contains(&resets_at),
        "{run:?}"
    );
    assert!(!run.reset_estimated);
    assert_eq!(run.kind, RunKind::Dev);
    assert!(
        run.error
            .as_deref()
            .unwrap()
            .contains("Mock hit its usage limit"),
        "{run:?}"
    );
    assert!(
        limited.run.as_ref().unwrap().session_id.is_some(),
        "the session is kept"
    );

    // A second task on the same CLI waits instead of starting an agent.
    let b = engine.create_task("Bravo", "", agent, false).await.unwrap();
    engine.start(&b.id).await.unwrap();
    let waiting = wait_state(&engine, &b.id, RunState::RateLimited).await;
    assert_eq!(waiting.run.as_ref().unwrap().resets_at, Some(resets_at));
    assert!(
        env.prompts_with("Bravo").is_empty(),
        "an agent started for Bravo"
    );

    // At the reset both resume on their own and finish.
    for id in [&a.id, &b.id] {
        let done = wait_phase(&engine, id, Phase::HumanReview).await;
        assert!(done.run.is_none(), "{:?}", done.run);
    }
    // Alpha's subtask continued in the same session.
    assert!(
        env.records().iter().any(|r| r["resume"] == json!(true)
            && r["prompt"].as_str().unwrap().contains("Alpha")
            || r["args"].to_string().contains("--resume")),
        "no resumed invocation"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_amp_planning_session_goes_when_its_model_changes_while_waiting_for_a_reply() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let mut amp = AgentConfig::new(Provider::Amp);
    amp.model = Some("a".into());
    let task = engine
        .create_task(
            "Thread",
            "",
            ca_core::task::PhaseAgents::same(amp.clone()),
            true,
        )
        .await
        .unwrap();
    // Waiting for a reply: no run, the discussion's session held.
    TaskStore::new(engine.project())
        .update(&task.id, |t| {
            t.planning.discussion.session = Some(ca_core::task::DiscussionSession {
                id: "T-1".into(),
                provider: Provider::Amp,
            });
            Ok(())
        })
        .await
        .unwrap();
    let patch = |agents: ca_core::task::PhaseAgents| {
        let mut p = serde_json::Map::new();
        p.insert("agents".into(), serde_json::to_value(agents).unwrap());
        p
    };
    // Another phase's change keeps it.
    let mut other = ca_core::task::PhaseAgents::same(amp.clone());
    other.qa = AgentConfig::new(Provider::Claude);
    let kept = engine
        .patch_task(&task.id, &patch(other.clone()))
        .await
        .unwrap();
    assert!(kept.planning.discussion.session.is_some());
    // A new model for planning on Amp, which takes none on resume: a fresh thread.
    other.planning.model = Some("b".into());
    let fresh = engine.patch_task(&task.id, &patch(other)).await.unwrap();
    assert_eq!(fresh.planning.discussion.session, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_edit_does_not_resume_a_logged_out_task() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("out"), "steps": [
                { "loggedOut": {} }
            ]}),
        ],
    );
    let task = engine.create_task("Waits", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();
    wait_state(&engine, &task.id, RunState::LoggedOut).await;
    let mut title = serde_json::Map::new();
    title.insert("title".into(), json!("Still waits"));
    let edited = engine.patch_task(&task.id, &title).await.unwrap();
    assert_eq!(
        edited.run.as_ref().map(|r| r.state),
        Some(RunState::LoggedOut)
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(t.run.as_ref().map(|r| r.state), Some(RunState::LoggedOut));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_on_its_own_api_key_fails_on_a_refused_key_instead_of_waiting_for_a_login() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let mut agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("key"), "steps": [
                { "loggedOut": { "text": "Invalid API key · Please run /login" } }
            ]}),
        ],
    );
    agent
        .options
        .insert("useApiKeyFromEnv".into(), serde_json::Value::Bool(true));
    let task = engine.create_task("Keyed", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();
    let failed = wait_state(&engine, &task.id, RunState::Failed).await;
    let error = failed.run.as_ref().unwrap().error.clone().unwrap();
    assert!(error.contains("Invalid API key"), "{error}");
    assert_eq!(failed.attention(), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_working_phase_keeps_its_agent_and_a_logged_out_step_moves_at_once() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let agent = env.agent(
        1,
        vec![
            hang_once(&env, "(dev-1)", vec![]),
            json!({ "whenPrompt": "You were interrupted", "onceFile": env.once("out"), "steps": [
                { "loggedOut": {} }
            ]}),
        ],
    );
    let task = engine
        .create_task("Phases", "", agent.clone(), false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "dev-1 running",
        |t| {
            t.run
                .as_ref()
                .is_some_and(|r| r.kind == RunKind::Dev && r.pid.is_some())
        },
    )
    .await;

    let patch = |agents: ca_core::task::PhaseAgents| {
        let mut p = serde_json::Map::new();
        p.insert("agents".into(), serde_json::to_value(agents).unwrap());
        p
    };
    let mut reviewer = agent.clone();
    reviewer.model = Some("mock-review".into());
    let mut qa_only = ca_core::task::PhaseAgents::same(agent.clone());
    qa_only.qa = reviewer.clone();
    let edited = engine
        .patch_task(&task.id, &patch(qa_only.clone()))
        .await
        .unwrap();
    assert_eq!(edited.agents.qa.model.as_deref(), Some("mock-review"));
    assert_eq!(
        edited.run.as_ref().map(|r| r.state),
        Some(RunState::Running)
    );

    let mut dev_too = qa_only.clone();
    dev_too.dev = reviewer;
    let refused = engine
        .patch_task(&task.id, &patch(dev_too))
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("development agent cannot change"),
        "{refused}"
    );

    // The hung run is stopped; the resumed one finds the CLI logged out.
    engine.pause(&task.id).await.unwrap();
    engine.resume(&task.id).await.unwrap();
    wait_state(&engine, &task.id, RunState::LoggedOut).await;
    // Moving development to another CLI goes on at once (here one that is not installed).
    let mut other = qa_only;
    other.dev = AgentConfig::new(Provider::Cursor);
    engine.patch_task(&task.id, &patch(other)).await.unwrap();
    let moved = wait_for(
        &TaskStore::new(engine.project()),
        &task.id,
        "the step to move",
        |t| {
            t.run.as_ref().is_some_and(|r| {
                r.state == RunState::Failed && r.provider == Some(Provider::Cursor)
            })
        },
    )
    .await;
    assert!(
        moved.run.as_ref().unwrap().session_id.is_none(),
        "another CLI got the old session"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_logged_out_run_waits_for_the_user_then_resumes_its_session() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let agent = env.agent(
        1,
        vec![
            json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("logged-out"), "steps": [
                { "text": "working" },
                { "loggedOut": {} }
            ]}),
        ],
    );
    let task = engine.create_task("Alpha", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();

    let halted = wait_state(&engine, &task.id, RunState::LoggedOut).await;
    let runs = env.records().len();
    let run = halted.run.as_ref().unwrap();
    assert_eq!(run.kind, RunKind::Dev);
    assert!(run.session_id.is_some(), "the session is kept: {run:?}");
    assert!(
        run.error
            .as_deref()
            .unwrap()
            .starts_with("Mock is logged out: Not logged in"),
        "{run:?}"
    );
    assert_eq!(
        halted.attention(),
        Some(ca_core::task::Attention::Login(ca_core::Provider::Mock))
    );
    assert_eq!(
        ca_core::task::Attention::Login(ca_core::Provider::Claude).text(),
        "Claude Code is logged out"
    );
    // Nothing retries on its own, and the resumed session is not thrown away for a fresh one.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let still = TaskStore::new(engine.project())
        .load(&task.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        still.run.as_ref().map(|r| r.state),
        Some(RunState::LoggedOut)
    );
    assert_eq!(env.records().len(), runs, "another run started");

    engine.resume(&task.id).await.unwrap();
    let done = wait_phase(&engine, &task.id, Phase::HumanReview).await;
    assert!(done.run.is_none(), "{:?}", done.run);
    assert!(
        env.records()
            .iter()
            .skip(runs)
            .any(|r| r["resume"] == json!(true) || r["args"].to_string().contains("--resume")),
        "the subtask did not continue its session"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_rate_limited_task_stops_it_resuming_on_its_own() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let agent = env.agent(1, vec![limit_once(&env, "(dev-1)", Some(1))]);
    let task = engine.create_task("Pause", "", agent, false).await.unwrap();
    engine.start(&task.id).await.unwrap();
    wait_state(&engine, &task.id, RunState::RateLimited).await;

    engine.pause(&task.id).await.unwrap();
    let paused = engine.get_task(&task.id).await.unwrap().unwrap();
    let run = paused.run.unwrap();
    assert_eq!(run.state, RunState::Paused);
    assert_eq!(run.resets_at, None);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let still = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(still.run.unwrap().state, RunState::Paused);
    assert_eq!(env.prompts_with("(dev-1)").len(), 1, "it ran again");

    // A paused task resumes as usual.
    engine.resume(&task.id).await.unwrap();
    wait_phase(&engine, &task.id, Phase::HumanReview).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_now_tries_at_once_and_a_limited_task_can_move_to_another_cli() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let agent = env.agent(1, vec![limit_once(&env, "(dev-1)", Some(3600))]);
    let a = engine
        .create_task("Alpha", "", agent.clone(), false)
        .await
        .unwrap();
    engine.start(&a.id).await.unwrap();
    wait_state(&engine, &a.id, RunState::RateLimited).await;
    let b = engine
        .create_task("Bravo", "", agent.clone(), false)
        .await
        .unwrap();
    engine.start(&b.id).await.unwrap();
    wait_state(&engine, &b.id, RunState::RateLimited).await;

    // A limited task's agents may change (it has no session with the new CLI to lose).
    let mut patch = serde_json::Map::new();
    let mock = serde_json::to_value(&agent).unwrap();
    patch.insert(
        "agents".into(),
        json!({ "planning": mock, "dev": mock, "qa": mock }),
    );
    engine.patch_task(&b.id, &patch).await.unwrap();

    // "Resume now" forgets the limit and runs.
    engine.resume(&a.id).await.unwrap();
    wait_phase(&engine, &a.id, Phase::HumanReview).await;
    // Bravo still waits for its own reset an hour away.
    let b_now = engine.get_task(&b.id).await.unwrap().unwrap();
    assert_eq!(b_now.run.unwrap().state, RunState::RateLimited);
    assert!(limits.active(&agent, now_secs()).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_reset_is_retried_after_a_wait() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let agent = env.agent(1, vec![limit_once(&env, "(dev-1)", None)]);
    let task = engine
        .create_task("Unknown", "", agent, false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    let limited = wait_state(&engine, &task.id, RunState::RateLimited).await;
    assert!(limited.run.unwrap().reset_estimated);
    wait_phase(&engine, &task.id, Phase::HumanReview).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_task_survives_a_restart_and_resumes_when_its_reset_has_passed() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let agent = env.agent(1, vec![limit_once(&env, "(dev-1)", Some(2))]);
    let task = engine
        .create_task("Restart", "", agent, false)
        .await
        .unwrap();
    engine.start(&task.id).await.unwrap();
    wait_state(&engine, &task.id, RunState::RateLimited).await;

    // Closing the app leaves it waiting (no timer outlives the engine).
    engine.shutdown().await;
    drop(engine);
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let store = TaskStore::new(&env.project);
    let closed = store.load(&task.id).await.unwrap().unwrap();
    assert_eq!(closed.run.unwrap().state, RunState::RateLimited);

    // Its reset passed while the app was closed: opening the project resumes it.
    let fresh = Arc::new(RateLimits::default());
    let engine = env.engine_with(&fresh).await;
    wait_phase(&engine, &task.id, Phase::HumanReview).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_before_the_reset_keeps_waiting_and_relearns_the_limit() {
    let env = Env::new().await;
    let store = TaskStore::new(&env.project);
    let agent = env.agent(1, vec![]);
    let engine = env.engine().await;
    let task = engine
        .create_task("Later", "", agent.clone(), false)
        .await
        .unwrap();
    drop(engine);
    // A planning run left waiting for a reset an hour away.
    let resets_at = now_secs() + 3600;
    store
        .update(&task.id, |t| {
            let mut run = ca_core::Run::new(RunKind::Plan, RunState::RateLimited, None);
            run.provider = Some(Provider::Mock);
            run.resets_at = Some(resets_at);
            t.run = Some(run);
            Ok(())
        })
        .await
        .unwrap();

    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    assert_eq!(
        limits.active(&agent, now_secs()).map(|l| l.until),
        Some(resets_at)
    );
    // Another task on that CLI waits too.
    let other = engine.create_task("Other", "", agent, false).await.unwrap();
    engine.start(&other.id).await.unwrap();
    wait_state(&engine, &other.id, RunState::RateLimited).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let waiting = engine.get_task(&task.id).await.unwrap().unwrap();
    assert_eq!(waiting.run.unwrap().state, RunState::RateLimited);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_limit_holds_only_that_model_and_moving_off_it_resumes() {
    let env = Env::new().await;
    let limits = Arc::new(RateLimits::default());
    let engine = env.engine_with(&limits).await;
    let opus_limit = json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("opus"), "steps": [
        { "text": "working" },
        { "rateLimit": { "inSecs": 3600, "type": "seven_day_opus", "text": "You've hit your Opus limit" } }
    ]});
    let base = env.agent(1, vec![opus_limit]);
    let with_model = |m: &str| {
        let mut a = base.clone();
        a.model = Some(m.into());
        a
    };
    let a = engine
        .create_task("Alpha", "", with_model("opus"), false)
        .await
        .unwrap();
    engine.start(&a.id).await.unwrap();
    let limited = wait_state(&engine, &a.id, RunState::RateLimited).await;
    assert_eq!(
        limited.run.unwrap().limit_scope,
        Some(ca_core::engine::limits::LimitScope::Model(Some(
            "opus".into()
        )))
    );

    // Another model on the same CLI is not held back; the same model is.
    let b = engine
        .create_task("Bravo", "", with_model("sonnet"), false)
        .await
        .unwrap();
    engine.start(&b.id).await.unwrap();
    wait_phase(&engine, &b.id, Phase::HumanReview).await;
    let c = engine
        .create_task("Charlie", "", with_model("claude-opus-5-5"), false)
        .await
        .unwrap();
    engine.start(&c.id).await.unwrap();
    wait_state(&engine, &c.id, RunState::RateLimited).await;

    // Moving Alpha's development to a free model resumes it at once.
    let mut patch = serde_json::Map::new();
    let sonnet = serde_json::to_value(with_model("sonnet")).unwrap();
    let opus = serde_json::to_value(with_model("opus")).unwrap();
    patch.insert(
        "agents".into(),
        json!({ "planning": opus, "dev": sonnet, "qa": sonnet }),
    );
    engine.patch_task(&a.id, &patch).await.unwrap();
    wait_phase(&engine, &a.id, Phase::HumanReview).await;
    // The Opus limit still holds Charlie.
    let charlie = engine.get_task(&c.id).await.unwrap().unwrap();
    assert_eq!(charlie.run.unwrap().state, RunState::RateLimited);
}

// MCP servers and run files ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[cfg(unix)] // the fake CLI is a shell script
async fn planning_runs_get_no_mcp_servers_and_dev_and_qa_do() {
    use ca_core::agent::mcp::McpServer;
    let env = Env::new().await;
    env.settings(|s| {
        s.mcp_servers.insert(
            "browser".into(),
            McpServer::Stdio {
                command: "npx".into(),
                args: vec![],
                env: Default::default(),
            },
        );
    })
    .await;
    let record = env.path("claude-args.txt");
    let fake = env.path("claude");
    common::write_script(
        &fake,
        &format!(
            r##"#!/bin/sh
prompt=$(cat)
echo "$*" >> '{}'
case "$prompt" in
  *"Break the approved plan"*) out='{{"subtasks":[{{"id":"dev-1","kind":"dev","title":"a","detail":"d"}},{{"id":"qa-1","kind":"qa","title":"q","detail":"d"}}]}}' ;;
  *"(qa-1)"*|*"(qa-review)"*) out='{{"summary":"ok","findings":[],"rulings":[]}}' ;;
  *"(dev-1)"*) out='{{"summary":"did it","handoff":""}}' ;;
  *) out='{{"plan":"# Plan\n\n## Steps\n1. do the thing, well enough to act on"}}' ;;
esac
printf '{{"type":"result","subtype":"success","is_error":false,"result":"ok","session_id":"s","structured_output":%s}}\n' "$out"
"##,
            record.display()
        ),
    );
    let bins = env.bins().with_override(Provider::Claude, &fake);
    let engine = Engine::open(env.project.clone(), bins).await.unwrap();
    let task = engine
        .create_task("Mcp", "", AgentConfig::new(Provider::Claude), false)
        .await
        .unwrap();
    let done = run_to_end(&engine, &task.id).await;
    assert_eq!(done.phase, Phase::HumanReview, "{:?}", done.run);

    let calls = std::fs::read_to_string(&record).unwrap();
    let (planning, rest): (Vec<&str>, Vec<&str>) =
        calls.lines().partition(|l| l.contains("--tools"));
    assert!(planning.len() >= 2, "{calls}");
    assert!(
        planning.iter().all(|l| !l.contains("--mcp-config")),
        "a planning run got MCP servers: {calls}"
    );
    assert!(rest.len() >= 2, "{calls}");
    assert!(
        rest.iter().all(|l| l.contains("--mcp-config")),
        "a dev or QA run went without them: {calls}"
    );
    // Their files are gone once the runs end.
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    let leftovers: Vec<_> = std::fs::read_dir(runs)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".mcp.json"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_a_project_sweeps_run_files_a_crash_left() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let task = engine
        .create_task("Sweep", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    drop(engine);
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    std::fs::create_dir_all(&runs).unwrap();
    for name in [
        "r-1-run.mcp.json",
        "r-1-run.schema.json",
        "r-1-run.gemini-settings.json",
    ] {
        std::fs::write(runs.join(name), "secret").unwrap();
    }
    std::fs::write(runs.join("r-1-run.events.ndjson"), "{}\n").unwrap();
    // A crashed run's scratch folder, and a marker naming a folder that is not one.
    // A crashed run's folder (the name a scratch folder has: ca- and 8 characters).
    let scratch = tempfile::Builder::new()
        .prefix("ca-")
        .rand_bytes(8)
        .tempdir_in(std::env::temp_dir())
        .unwrap()
        .keep();
    std::fs::create_dir_all(scratch.join("sub")).unwrap();
    std::fs::write(scratch.join("sub/f"), "x").unwrap();
    std::fs::write(
        runs.join("r-1-run.scratch"),
        scratch.to_string_lossy().as_bytes(),
    )
    .unwrap();
    let not_ours = env.path("keep-me");
    std::fs::create_dir_all(&not_ours).unwrap();
    std::fs::write(
        runs.join("r-2-run.scratch"),
        not_ours.to_string_lossy().as_bytes(),
    )
    .unwrap();
    let _engine = env.engine().await;
    assert!(!scratch.exists(), "the crash's scratch folder is removed");
    assert!(
        not_ours.exists(),
        "only a scratch folder in the temp folder is ever removed"
    );
    let left: Vec<String> = std::fs::read_dir(&runs)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["r-1-run.events.ndjson"]);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn each_agent_run_gets_its_own_scratch_folder_which_goes_with_it() {
    let env = Env::new().await;
    let seen = env.path("scratch.txt");
    let record = json!({ "whenPrompt": "(dev-1)", "steps": [
        { "spawnChild": { "command": format!(
            "echo \"$CODE_AUTOMATA_SCRATCH ${{TMPDIR:-unset}}\" >> '{}'", seen.display()) } },
        { "sleepMs": 200 },
        { "write": { "path": "dev-1.txt", "content": "1" } },
        dev_answer("dev-1")
    ]});
    let engine = env.engine().await;
    let task = engine
        .create_task("Tmp", "", env.agent(1, vec![record]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &task.id).await;
    assert_eq!(t.phase, Phase::HumanReview, "{t:?}");
    let line = std::fs::read_to_string(&seen).unwrap();
    let words: Vec<&str> = line.split_whitespace().collect();
    assert_eq!(words.len(), 2, "{line}");
    let dir = std::path::Path::new(words[0]);
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ca-"),
        "{line}"
    );
    // The temp folder tools use is left alone: a daemon the run starts may outlive it.
    assert_ne!(
        words[1], words[0],
        "TMPDIR is not the scratch folder: {line}"
    );
    // Removed after the run (off the async runtime, so give it a moment).
    for _ in 0..100 {
        if !dir.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!dir.exists(), "removed after the run");
    let runs = env.project.tasks_dir().join(&task.id).join("runs");
    for _ in 0..100 {
        let left = std::fs::read_dir(&runs)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".scratch"));
        if !left {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("a marker was left");
}

// Project memory -----------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn learnings_go_into_the_project_memory_and_later_prompts() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let learn = json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("learn"), "steps": [
        { "write": { "path": "dev-1.txt", "content": "1" } },
        structured(json!({ "summary": "did dev-1", "handoff": "",
            "learnings": ["Tests need DATABASE_URL set", "  ", "The dev box runs Node 24", "a", "b"] }))
    ]});
    let first = engine
        .create_task("First", "", env.agent(1, vec![learn]), false)
        .await
        .unwrap();
    let done = run_to_end(&engine, &first.id).await;
    assert_eq!(done.phase, Phase::HumanReview, "{:?}", done.run);
    // Held on the task, at most three from one run, until the task is done.
    let held: Vec<&str> = done.learnings.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        held,
        [
            "Tests need DATABASE_URL set",
            "The dev box runs Node 24",
            "a"
        ]
    );
    assert_eq!(engine.memory().await.unwrap().text, "");
    // The user drops the machine-specific one and the trivia, then marks it done.
    assert!(
        engine
            .choose_learnings(&first.id, &[("Not one of them".into(), false)])
            .await
            .is_err(),
        "a choice names a learning the task holds"
    );
    engine
        .choose_learnings(
            &first.id,
            &[
                ("The dev box runs Node 24".into(), false),
                ("a".into(), false),
            ],
        )
        .await
        .unwrap();
    let t = engine.move_task(&first.id, Phase::Done).await.unwrap();
    assert!(t.learnings[0].written && !t.learnings[1].written);
    let memory = engine.memory().await.unwrap();
    assert!(!memory.text.contains("Node 24"), "{}", memory.text);
    // Reopened and done again: nothing is written twice.
    engine
        .move_task(&first.id, Phase::HumanReview)
        .await
        .unwrap();
    engine.move_task(&first.id, Phase::Done).await.unwrap();
    let memory = engine.memory().await.unwrap();
    assert!(
        memory
            .text
            .contains(&format!("{}: Tests need DATABASE_URL set", first.id)),
        "{}",
        memory.text
    );
    assert_eq!(memory.text.matches("DATABASE_URL").count(), 1);

    // The next task's prompts carry it.
    let second = engine
        .create_task("Second", "", env.agent(1, vec![]), false)
        .await
        .unwrap();
    run_to_end(&engine, &second.id).await;
    let prompts = env.prompts_with("Second");
    assert!(!prompts.is_empty());
    assert!(prompts.iter().all(|r| {
        r["prompt"]
            .as_str()
            .unwrap()
            .contains("Tests need DATABASE_URL set")
    }));

    // The user's edit replaces it; with memory off, prompts go without it.
    let current = engine.memory().await.unwrap().text;
    engine.save_memory("", &current).await.unwrap();
    env.settings(|s| s.use_project_memory = false).await;
    let engine = {
        drop(engine);
        env.engine().await
    };
    let note = json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("off"), "steps": [
        structured(json!({ "summary": "did", "handoff": "", "learnings": ["Not kept"] }))
    ]});
    let third = engine
        .create_task("Third", "", env.agent(1, vec![note]), false)
        .await
        .unwrap();
    let t = run_to_end(&engine, &third.id).await;
    assert!(t.learnings.is_empty(), "with memory off nothing is held");
    engine.move_task(&third.id, Phase::Done).await.unwrap();
    assert_eq!(engine.memory().await.unwrap().text, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_of_the_memory_from_before_a_learning_is_refused() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let file = env.repo.path.join(".code-automata/memory.md");
    let start = "- 2026-11-01 · t: First\n";
    engine.save_memory(start, "").await.unwrap();

    // An agent adds a learning while the user edits from `start`.
    let learn = json!({ "whenPrompt": "(dev-1)", "onceFile": env.once("learn"), "steps": [
        structured(json!({ "summary": "did dev-1", "handoff": "",
            "learnings": ["Agent line"] }))
    ]});
    let task = engine
        .create_task("Learner", "", env.agent(1, vec![learn]), false)
        .await
        .unwrap();
    run_to_end(&engine, &task.id).await;
    engine.move_task(&task.id, Phase::Done).await.unwrap();
    let now = std::fs::read_to_string(&file).unwrap();
    assert!(
        now.starts_with(start) && now.contains("Agent line"),
        "{now}"
    );

    // Saving over the old base is refused and leaves the file alone.
    let refused = engine.save_memory("- mine: keep me\n", start).await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), now);

    // Over the file as it is now, it is saved.
    let saved = engine.save_memory("- mine: keep me\n", &now).await.unwrap();
    assert_eq!(saved.text, "- mine: keep me\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "- mine: keep me\n");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_run_names_the_model_it_used() {
    let env = Env::new().await;
    let engine = env.engine().await;
    let fail = json!({ "whenPrompt": "# Planning: implementation plan", "steps": [
        { "result": { "isError": true, "text": "API Error: 404 model not found" } }
    ]});
    let mut agent = env.agent(1, vec![fail]);
    agent.model = Some("claude-gone-1".into());
    let task = engine.create_task("Model", "", agent, false).await.unwrap();
    let t = run_to_end(&engine, &task.id).await;
    let error = t.run.unwrap().error.unwrap();
    assert!(error.contains("claude-gone-1"), "{error}");
}
