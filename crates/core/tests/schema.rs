#![allow(clippy::unwrap_used)]

mod common;

use ca_core::task::{FindingKind, FindingStatus, SCHEMA, SubtaskStatus};
use ca_core::{CoreError, Phase, PlanningStage, Provider, RunKind, RunState, SubtaskKind};
use common::{fixture_json, read_task_json, store_with_example, write_task_json};
use serde_json::json;

#[tokio::test]
async fn example_file_loads_with_every_field() {
    let (_repo, _project, store, id) = store_with_example().await;
    let task = store.load(&id).await.unwrap().unwrap();

    assert_eq!(task.schema, SCHEMA);
    assert_eq!(task.phase, Phase::InProgress);
    assert_eq!(task.agents.planning.provider, Provider::Claude);
    assert_eq!(
        task.agents.planning.model.as_deref(),
        Some("claude-fable-5-2")
    );
    assert_eq!(task.agents.dev.model.as_deref(), Some("sonnet"));
    assert_eq!(task.agents.dev.options["maxTurns"], 40);
    assert_eq!(task.agents.qa.provider, Provider::Cursor);
    assert_eq!(
        task.agents.for_kind(RunKind::SubtaskGen).provider,
        Provider::Claude
    );
    assert!(task.require_plan_approval);
    assert_eq!(task.planning.stage, PlanningStage::Approved);
    let d = &task.planning.discussion;
    assert_eq!(d.nodes[0].decision.as_deref(), Some("cursor"));
    assert_eq!(d.nodes[1].depends_on, ["D-1"]);
    assert_eq!(d.session.as_ref().unwrap().provider, Provider::Claude);
    assert!(d.missed_used && d.turns == 3);
    assert_eq!(task.subtasks.len(), 4);
    assert_eq!(task.subtasks[0].status, SubtaskStatus::Done);
    assert_eq!(task.subtasks[0].unverified.len(), 1);
    assert_eq!(task.subtasks[2].fixes, ["F-1"]);
    assert_eq!(task.subtasks[3].kind, SubtaskKind::Qa);
    assert_eq!(task.review.rework_count, 1);
    assert!(task.review.granted);
    assert_eq!(task.review.findings.len(), 4);
    assert_eq!(
        task.open_fixes().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["F-1"]
    );
    assert_eq!(task.finding("F-1").unwrap().history.len(), 2);
    assert_eq!(
        task.finding("F-3").unwrap().duplicate_of.as_deref(),
        Some("F-1")
    );
    assert_eq!(task.finding("F-4").unwrap().status, FindingStatus::Accepted);
    assert_eq!(task.planning.previous_findings.len(), 1);
    assert_eq!(task.review_round(), 2);
    assert_eq!(task.next_finding_id(), "F-5");
    assert_eq!(task.usage.dev.runs_without_cost, 1);
    assert_eq!(
        task.usage.sessions.len(),
        1,
        "the last total of a resumable session"
    );
    assert_eq!(task.review.denials[0].subtask, "qa-1");
    assert_eq!(task.review.denials[0].times, 2);
    assert_eq!(task.learnings.len(), 2);
    assert!(task.learnings[0].written && !task.learnings[1].keep);
    assert!(!task.review.checks["api"].passed);
    assert_eq!(task.repos().collect::<Vec<_>>(), ["api", "web"]);
    assert!(task.base_commit("api").unwrap().starts_with("9d8c"));
    assert_eq!(task.subtasks[0].checkpoints.len(), 2);
    assert_eq!(task.subtasks[1].repos, ["web"]);
    assert_eq!(task.changed_repos(), ["api", "web"]);
    assert!(task.pull_requests.contains_key("api"));

    let run = task.run.as_ref().unwrap();
    assert_eq!(run.kind, RunKind::Dev);
    assert_eq!(run.state, RunState::Interrupted);
    assert_eq!(run.subtask_id.as_deref(), Some("dev-2"));
    assert_eq!(run.attempt, 2);
}

#[tokio::test]
async fn saving_changes_nothing_but_updated_at() {
    let (_repo, project, store, id) = store_with_example().await;
    let before = fixture_json("task-example.json");
    store.update(&id, |_| Ok(())).await.unwrap();
    let mut after = read_task_json(&project, &id);
    assert_ne!(after["updatedAt"], before["updatedAt"]);
    after["updatedAt"] = before["updatedAt"].clone();
    assert_eq!(after, before);
}

#[tokio::test]
async fn reads_never_write() {
    let (_repo, project, store, id) = store_with_example().await;
    let path = common::task_file(&project, &id);
    let before = std::fs::read(&path).unwrap();
    store.load(&id).await.unwrap();
    store.list().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[tokio::test]
async fn unknown_keys_are_refused_at_every_level() {
    let (_repo, project, store, id) = store_with_example().await;
    let base = fixture_json("task-example.json");
    let cases = [
        ("/extra", json!(1)),
        ("/agents/review", json!({ "provider": "claude" })),
        ("/agents/dev/temperature", json!(0.2)),
        ("/planning/notes", json!("x")),
        ("/planning/discussion/nodes/0/weight", json!(1)),
        ("/subtasks/0/owner", json!("me")),
        ("/review/score", json!(3)),
        ("/review/findings/0/severity", json!("high")),
        ("/review/findings/0/history/0/mood", json!("calm")),
        ("/usage/qa/tokens", json!(9)),
        ("/learnings/0/source", json!("x")),
        ("/run/thread", json!("t")),
    ];
    for (pointer, value) in cases {
        let mut bad = base.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        bad.pointer_mut(if parent.is_empty() { "" } else { parent })
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(key.to_string(), value);
        write_task_json(&project, &id, &bad);
        assert!(
            matches!(store.load(&id).await, Err(CoreError::Corrupt { .. })),
            "{pointer} was accepted"
        );
    }
}

#[tokio::test]
async fn other_schema_versions_are_refused() {
    let (_repo, project, store, id) = store_with_example().await;
    for schema in [json!(0), json!(5), json!("4"), json!(null)] {
        let mut bad = fixture_json("task-example.json");
        bad["schema"] = schema.clone();
        write_task_json(&project, &id, &bad);
        assert!(
            matches!(
                store.load(&id).await,
                Err(CoreError::UnsupportedSchema { .. })
            ),
            "schema {schema} was accepted"
        );
    }
    let mut missing = fixture_json("task-example.json");
    missing.as_object_mut().unwrap().remove("schema");
    write_task_json(&project, &id, &missing);
    assert!(matches!(
        store.load(&id).await,
        Err(CoreError::UnsupportedSchema { .. })
    ));
}

#[test]
fn a_new_task_is_minimal_on_disk() {
    let task = ca_core::Task::new("  Title  ", "", ca_core::AgentConfig::new(Provider::Cursor));
    let json = serde_json::to_value(&task).unwrap();
    let keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        [
            "schema",
            "id",
            "title",
            "createdAt",
            "updatedAt",
            "phase",
            "agents",
            "requirePlanApproval",
            "planning"
        ]
    );
    assert_eq!(json["title"], "Title");
    assert_eq!(json["planning"], json!({ "stage": "not_started" }));
    let cursor = json!({ "provider": "cursor" });
    assert_eq!(
        json["agents"],
        json!({ "planning": cursor, "dev": cursor, "qa": cursor })
    );
    assert!(task.id.starts_with("task-"));

    let blank = ca_core::Task::new(" ", "", ca_core::AgentConfig::new(Provider::Mock));
    assert_eq!(blank.title, blank.id);
}

/// Load the example, apply `change`, and expect validation (via `update`) to refuse it.
async fn assert_refused(change: impl FnOnce(&mut ca_core::Task), why: &str) {
    let (_repo, project, store, id) = store_with_example().await;
    let before = read_task_json(&project, &id);
    let err = store
        .update(&id, |t| {
            change(t);
            Ok(())
        })
        .await;
    assert!(matches!(err, Err(CoreError::Invalid(_))), "{why}: {err:?}");
    assert_eq!(read_task_json(&project, &id), before, "{why}: wrote anyway");
}

#[tokio::test]
async fn validate_keeps_run_phase_and_subtasks_consistent() {
    assert_refused(|t| t.phase = Phase::Planning, "dev run on a planning task").await;
    assert_refused(
        |t| t.run.as_mut().unwrap().kind = RunKind::Plan,
        "plan run on an in_progress task",
    )
    .await;
    assert_refused(
        |t| t.run.as_mut().unwrap().subtask_id = Some("qa-1".into()),
        "dev run on a QA subtask",
    )
    .await;
    assert_refused(
        |t| t.run.as_mut().unwrap().subtask_id = None,
        "dev run without a subtask",
    )
    .await;
    assert_refused(
        |t| t.run.as_mut().unwrap().subtask_id = Some("dev-1".into()),
        "unfinished run on a done subtask",
    )
    .await;
    assert_refused(
        |t| {
            t.phase = Phase::AiReview;
            let run = t.run.as_mut().unwrap();
            run.kind = RunKind::Checks;
        },
        "checks run pointing at a subtask",
    )
    .await;
    assert_refused(
        |t| t.subtasks[1].finished_at = Some(1),
        "pending subtask with a finish time",
    )
    .await;
    assert_refused(
        |t| t.subtasks[0].finished_at = None,
        "done subtask without a finish time",
    )
    .await;
    assert_refused(
        |t| {
            t.subtasks[2].status = SubtaskStatus::Skipped;
            t.subtasks[2].finished_at = Some(1);
            t.subtasks[2].checkpoints.insert("api".into(), "abc".into());
        },
        "skipped subtask with a checkpoint",
    )
    .await;
}

#[tokio::test]
async fn a_file_must_carry_its_directory_id_on_every_path() {
    let (_repo, project, store, id) = store_with_example().await;
    let mut moved = fixture_json("task-example.json");
    moved["id"] = "task-elsewhere".into();
    write_task_json(&project, &id, &moved);

    assert!(matches!(
        store.load(&id).await,
        Err(CoreError::IdMismatch { .. })
    ));
    assert!(matches!(
        store.update(&id, |_| Ok(())).await,
        Err(CoreError::IdMismatch { .. })
    ));
    let list = store.list().await.unwrap();
    assert!(list.tasks.is_empty());
    assert!(
        list.skipped[0].error.contains("does not match"),
        "{:?}",
        list.skipped
    );
}

#[tokio::test]
async fn a_repository_the_task_does_not_have_is_refused() {
    assert_refused(
        |t| {
            t.subtasks[0]
                .checkpoints
                .insert("docs".into(), "abc".into());
        },
        "a checkpoint in another repository",
    )
    .await;
    assert_refused(
        |t| t.subtasks[1].repos.push("docs".into()),
        "a subtask naming another repository",
    )
    .await;
    assert_refused(
        |t| {
            t.base_commits.insert("../up".into(), "abc".into());
        },
        "a repository name that is a path",
    )
    .await;
    assert_refused(
        |t| {
            t.base_commits.insert(".".into(), "abc".into());
        },
        "the project itself beside workspace repositories",
    )
    .await;
}

/// A 3.0 task file (schema 1, one repository).
async fn store_with_v1(
    edit: impl FnOnce(&mut serde_json::Value),
) -> (
    common::TempRepo,
    ca_core::ProjectDir,
    ca_core::TaskStore,
    String,
) {
    let repo = common::TempRepo::new();
    let project = repo.project().await;
    let mut json = fixture_json("task-example-v1.json");
    edit(&mut json);
    let id = json["id"].as_str().unwrap().to_string();
    write_task_json(&project, &id, &json);
    let store = ca_core::TaskStore::new(&project);
    (repo, project, store, id)
}

#[tokio::test]
async fn a_schema_1_file_reads_as_a_one_repository_task() {
    let (_repo, _project, store, id) = store_with_v1(|_| {}).await;
    let task = store.load(&id).await.unwrap().unwrap();
    assert_eq!(task.schema, SCHEMA);
    assert_eq!(task.repos().collect::<Vec<_>>(), ["."]);
    assert!(task.base_commit(".").unwrap().starts_with("9d8c"));
    assert_eq!(
        task.subtasks[0].checkpoints["."],
        "3f1c2a9e0b7d4c5f8a6e2d1b0c9f8e7d6a5b4c3d"
    );
    assert!(task.subtasks[1].checkpoints.is_empty());
    assert!(!task.review.checks["."].passed);
    let pr = &task.pull_requests["."];
    assert_eq!(
        pr.url.as_deref(),
        Some("https://github.com/example/repo/pull/7")
    );
    // Interrupted mid-subtask: the run is kept as it was.
    let run = task.run.as_ref().unwrap();
    assert_eq!(run.state, RunState::Interrupted);
    assert_eq!(run.subtask_id.as_deref(), Some("dev-2"));
    assert_eq!(
        task.last_dev_checkpoint("."),
        task.subtasks[0].checkpoints.get(".").map(String::as_str)
    );
}

#[tokio::test]
async fn a_paused_schema_1_task_without_a_pr_converts_too() {
    let (_repo, _project, store, id) = store_with_v1(|j| {
        j["run"]["state"] = json!("paused");
        j.as_object_mut().unwrap().remove("pullRequest");
        j["review"].as_object_mut().unwrap().remove("checks");
    })
    .await;
    let task = store.load(&id).await.unwrap().unwrap();
    assert_eq!(task.run.as_ref().unwrap().state, RunState::Paused);
    assert!(task.pull_requests.is_empty());
    assert!(task.review.checks.is_empty());
}

#[tokio::test]
async fn a_schema_1_file_is_rewritten_in_the_current_schema_only_on_update() {
    let (_repo, project, store, id) = store_with_v1(|_| {}).await;
    let path = common::task_file(&project, &id);
    let before = std::fs::read(&path).unwrap();
    store.load(&id).await.unwrap();
    store.list().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before, "reads never write");

    store.update(&id, |_| Ok(())).await.unwrap();
    let after = read_task_json(&project, &id);
    assert_eq!(after["schema"], SCHEMA);
    assert!(after.get("agent").is_none());
    assert_eq!(after["agents"]["planning"], after["agents"]["qa"]);
    assert_eq!(
        after["baseCommits"]["."],
        "9d8c7b6a5f4e3d2c1b0a9f8e7d6c5b4a3f2e1d0c"
    );
    assert!(after.get("baseCommit").is_none());
    assert!(after.get("pullRequest").is_none());
    assert_eq!(after["pullRequests"]["."]["host"], "github");
    assert_eq!(
        after["subtasks"][0]["checkpoints"]["."],
        "3f1c2a9e0b7d4c5f8a6e2d1b0c9f8e7d6a5b4c3d"
    );
}

#[tokio::test]
async fn a_schema_2_file_gets_its_one_agent_in_every_phase() {
    let repo = common::TempRepo::new();
    let project = repo.project().await;
    let json = fixture_json("task-example-v2.json");
    let id = json["id"].as_str().unwrap().to_string();
    write_task_json(&project, &id, &json);
    let store = ca_core::TaskStore::new(&project);
    let path = common::task_file(&project, &id);
    let before = std::fs::read(&path).unwrap();

    let task = store.load(&id).await.unwrap().unwrap();
    assert_eq!(task.schema, SCHEMA);
    for agent in task.agents.all() {
        assert_eq!(agent.provider, Provider::Claude);
        assert_eq!(agent.model.as_deref(), Some("sonnet"));
        assert_eq!(agent.options["maxTurns"], 40);
    }
    assert_eq!(task.repos().collect::<Vec<_>>(), ["api", "web"]);
    assert_eq!(std::fs::read(&path).unwrap(), before, "reads never write");

    store.update(&id, |_| Ok(())).await.unwrap();
    let after = read_task_json(&project, &id);
    assert_eq!(after["schema"], SCHEMA);
    assert!(after.get("agent").is_none());
    assert_eq!(after["agents"]["dev"]["model"], "sonnet");
}

#[tokio::test]
async fn a_schema_3_file_gets_its_findings_as_a_ledger() {
    let repo = common::TempRepo::new();
    let project = repo.project().await;
    let mut json = fixture_json("task-example-v3.json");
    // A 3.2 review: one failed verdict with two findings, one passed with a note.
    json["phase"] = json!("human_review");
    json.as_object_mut().unwrap().remove("run");
    json["subtasks"][1]["status"] = json!("done");
    json["subtasks"][1]["finishedAt"] = json!(1764000650000_i64);
    json["subtasks"][2]["status"] = json!("done");
    json["subtasks"][2]["finishedAt"] = json!(1764000700000_i64);
    json["subtasks"][2]["verdict"] = json!({ "passed": false, "summary": "two problems",
        "findings": ["page 2 repeats page 1", "  ", "next is missing", ""] });
    // A 3.2 planner subtask that happened to be called what the engine's review is now.
    json["subtasks"].as_array_mut().unwrap().push(json!({
        "id": "qa-review", "kind": "qa", "title": "Read it", "detail": "d", "status": "done",
        "finishedAt": 1764000710000_i64,
        "verdict": { "passed": true, "summary": "fine", "findings": ["names could be clearer"] }
    }));
    let id = json["id"].as_str().unwrap().to_string();
    write_task_json(&project, &id, &json);
    let store = ca_core::TaskStore::new(&project);

    let task = store.load(&id).await.unwrap().unwrap();
    assert_eq!(task.schema, SCHEMA);
    let kinds: Vec<_> = task
        .review
        .findings
        .iter()
        .map(|f| (f.id.as_str(), f.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("F-1", FindingKind::Fix),
            ("F-2", FindingKind::Fix),
            ("F-3", FindingKind::Note)
        ]
    );
    assert_eq!(task.review.findings[0].scenario, "page 2 repeats page 1");
    assert!(
        task.review.findings[..2]
            .iter()
            .all(|f| f.raised_by == "qa-1")
    );
    assert_eq!(task.subtask("qa-review-planned").unwrap().title, "Read it");
    // 3.2's answered question is a resolved decision now.
    let node = &task.planning.discussion.nodes[0];
    assert_eq!(node.id, "D-1");
    assert_eq!(
        node.decision.as_deref(),
        Some("cursor (Keep page size configurable.)")
    );

    // Questions still waiting for answers leave the task discussing, open.
    let mut waiting = fixture_json("task-example-v3.json");
    waiting["phase"] = json!("planning");
    waiting["planning"]["stage"] = json!("questions");
    waiting["planning"]["questions"][0]
        .as_object_mut()
        .unwrap()
        .remove("answer");
    waiting["subtasks"] = json!([]);
    waiting.as_object_mut().unwrap().remove("run");
    waiting.as_object_mut().unwrap().remove("review");
    waiting.as_object_mut().unwrap().remove("pullRequests");
    let wid = "task-1764000000000-wait1";
    waiting["id"] = json!(wid);
    write_task_json(&project, wid, &waiting);
    let w = store.load(wid).await.unwrap().unwrap();
    assert_eq!(w.planning.stage, PlanningStage::Discussing);
    assert_eq!(
        w.planning.discussion.nodes[0].status,
        ca_core::task::NodeStatus::Open
    );
    assert_eq!(task.review.findings[2].raised_by, "qa-review-planned");

    store.update(&id, |_| Ok(())).await.unwrap();
    let after = read_task_json(&project, &id);
    assert_eq!(after["schema"], SCHEMA);
    assert!(after["review"].get("feedback").is_none());
    assert!(after["subtasks"][2]["verdict"].get("passed").is_none());
}

#[tokio::test]
async fn a_logged_out_run_is_resumable_and_has_no_reset_time() {
    assert_refused(
        |t| {
            let run = t.run.as_mut().unwrap();
            run.state = RunState::LoggedOut;
            run.resets_at = Some(1_764_000_000);
        },
        "a logged-out run with a reset time",
    )
    .await;
    let (_repo, project, store, id) = store_with_example().await;
    let task = store
        .update(&id, |t| {
            t.run.as_mut().unwrap().state = RunState::LoggedOut;
            Ok(())
        })
        .await
        .unwrap();
    assert!(task.run.unwrap().state.is_resumable());
    assert_eq!(read_task_json(&project, &id)["run"]["state"], "logged_out");
}

#[tokio::test]
async fn only_a_rate_limited_run_has_a_reset_time() {
    assert_refused(
        |t| t.run.as_mut().unwrap().resets_at = Some(1_764_000_000),
        "an interrupted run with a reset time",
    )
    .await;
    assert_refused(
        |t| t.run.as_mut().unwrap().state = RunState::RateLimited,
        "a rate-limited run without a reset time",
    )
    .await;
    let (_repo, _project, store, id) = store_with_example().await;
    let task = store
        .update(&id, |t| {
            let run = t.run.as_mut().unwrap();
            run.state = RunState::RateLimited;
            run.resets_at = Some(1_764_000_000);
            run.reset_estimated = true;
            Ok(())
        })
        .await
        .unwrap();
    assert!(task.run.unwrap().state.is_resumable());
}
