use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use ca_core::engine::Engine;
use ca_core::engine::pr::PrReport;
use ca_core::engine::runlog::{RunLogInfo, RunLogLine};
use ca_core::{Provider, Task, TaskList};
use serde_json::{Map, Value};

use super::types::{
    AcceptAllRequest, CreateTaskRequest, DecisionRoundRequest, FeedbackRequest, FixDiagramsRequest,
    LearningsRequest, MoveRequest, PlanRequest, ReplyRequest,
};
use super::{Body, check_provider};
use crate::error::ApiError;
use crate::state::{AppState, Project};

type ApiResult<T> = Result<Json<T>, ApiError>;

/// The task as it is now, for commands whose engine call returns nothing.
async fn current(engine: &Engine, id: &str) -> ApiResult<Task> {
    engine
        .get_task(id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("task {id} not found")))
}

pub async fn list(Project(engine): Project) -> ApiResult<TaskList> {
    Ok(Json(engine.list_tasks().await?))
}

pub async fn get(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    current(&engine, &id).await
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    Project(engine): Project,
    Body(req): Body<CreateTaskRequest>,
) -> Result<(StatusCode, Json<Task>), ApiError> {
    let mut agents = req.agents;
    for agent in [&mut agents.planning, &mut agents.dev, &mut agents.qa] {
        check_provider(&state, agent.provider)?;
        default_mock_scenario(&state, agent.provider, &mut agent.options);
    }
    let (title, description, approval) = (&req.title, &req.description, req.require_plan_approval);
    let task = if req.start {
        engine
            .create_and_start(title, description, agents, approval)
            .await?
    } else {
        engine
            .create_task(title, description, agents, approval)
            .await?
    };
    Ok((StatusCode::CREATED, Json(task)))
}

/// A mock agent with no scenario plays the server's `--mock-scenario`, if it has one (the UI has
/// no field for a scenario). Used on create and on edit.
fn default_mock_scenario(state: &AppState, provider: Provider, options: &mut Map<String, Value>) {
    let played_by_mock =
        provider == Provider::Mock || state.config.bins.stand_in() == Some(provider);
    if played_by_mock
        && !options.contains_key("scenario")
        && let Some(scenario) = &state.config.mock_scenario
    {
        options.insert(
            "scenario".into(),
            Value::String(scenario.display().to_string()),
        );
    }
}

/// Edit title, description, agents or plan approval; any other key is refused.
pub async fn patch(
    State(state): State<Arc<AppState>>,
    Project(engine): Project,
    Path(id): Path<String>,
    Body(patch): Body<Map<String, Value>>,
) -> ApiResult<Task> {
    let mut patch = patch;
    if let Some(agents) = patch.get_mut("agents").and_then(Value::as_object_mut) {
        for agent in agents.values_mut().filter_map(Value::as_object_mut) {
            let Some(provider) = agent
                .get("provider")
                .and_then(|p| serde_json::from_value::<Provider>(p.clone()).ok())
            else {
                continue;
            };
            check_provider(&state, provider)?;
            if provider == Provider::Mock || state.config.bins.stand_in() == Some(provider) {
                let options = agent
                    .entry("options")
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Some(options) = options.as_object_mut() {
                    default_mock_scenario(&state, provider, options);
                }
            }
        }
    }
    Ok(Json(engine.patch_task(&id, &patch).await?))
}

pub async fn delete(
    Project(engine): Project,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    // A task file that cannot be read can still be deleted; only a missing one is a 404.
    match engine.get_task(&id).await {
        Ok(None) => return Err(ApiError::not_found(format!("task {id} not found"))),
        Err(e @ ca_core::CoreError::InvalidTaskId(_)) => return Err(e.into()),
        Ok(Some(_)) | Err(_) => {}
    }
    engine.delete_task(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A user drag: the phase table decides, and agents never start from a move.
pub async fn move_to(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<MoveRequest>,
) -> ApiResult<Task> {
    Ok(Json(engine.move_task(&id, req.to).await?))
}

pub async fn start(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    engine.start(&id).await?;
    current(&engine, &id).await
}

/// Returns once the agent has stopped and the run is recorded as paused.
pub async fn pause(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    engine.pause(&id).await?;
    current(&engine, &id).await
}

pub async fn resume(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    engine.resume(&id).await?;
    current(&engine, &id).await
}

pub async fn fix_diagrams(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<FixDiagramsRequest>,
) -> ApiResult<Task> {
    Ok(Json(engine.fix_diagrams(&id, &req.blocks).await?))
}

pub async fn reply(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<ReplyRequest>,
) -> ApiResult<Task> {
    engine.reply(&id, &req.text).await?;
    current(&engine, &id).await
}

pub async fn skip_discussion(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    engine.skip_discussion(&id).await?;
    current(&engine, &id).await
}

pub async fn discussion(
    Project(engine): Project,
    Path(id): Path<String>,
) -> ApiResult<Vec<ca_core::engine::discussion::DiscussionEntry>> {
    Ok(Json(engine.discussion(&id).await?))
}

pub async fn revise_plan(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<FeedbackRequest>,
) -> ApiResult<Task> {
    engine.revise_plan(&id, &req.feedback).await?;
    current(&engine, &id).await
}

pub async fn edit_plan(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<PlanRequest>,
) -> ApiResult<Task> {
    Ok(Json(engine.edit_plan(&id, &req.plan).await?))
}

pub async fn approve_plan(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Task> {
    engine.approve_plan(&id).await?;
    current(&engine, &id).await
}

pub async fn rework(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<FeedbackRequest>,
) -> ApiResult<Task> {
    engine.request_rework(&id, &req.feedback).await?;
    current(&engine, &id).await
}

pub async fn decide_round(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<DecisionRoundRequest>,
) -> ApiResult<Task> {
    let accept: Vec<(String, String)> = req.accept.into_iter().map(|a| (a.id, a.note)).collect();
    engine.decide_round(&id, &accept, &req.note).await?;
    current(&engine, &id).await
}

pub async fn accept_findings(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<AcceptAllRequest>,
) -> ApiResult<Task> {
    engine.accept_findings(&id, &req.note).await?;
    current(&engine, &id).await
}

pub async fn choose_learnings(
    Project(engine): Project,
    Path(id): Path<String>,
    Body(req): Body<LearningsRequest>,
) -> ApiResult<Task> {
    let choices: Vec<(String, bool)> = req.choices.into_iter().map(|c| (c.text, c.keep)).collect();
    Ok(Json(engine.choose_learnings(&id, &choices).await?))
}

pub async fn skip_subtask(
    Project(engine): Project,
    Path((id, subtask)): Path<(String, String)>,
) -> ApiResult<Task> {
    Ok(Json(engine.skip_subtask(&id, &subtask).await?))
}

/// The files the task changed, per repository.
pub async fn changes(
    Project(engine): Project,
    Path(id): Path<String>,
) -> ApiResult<Vec<ca_core::engine::RepoChanges>> {
    Ok(Json(engine.changes(&id).await?))
}

/// Open or update the pull request of every repository the task changed.
pub async fn pull_requests(
    Project(engine): Project,
    Path(id): Path<String>,
) -> ApiResult<PrReport> {
    Ok(Json(engine.create_pull_request(&id).await?))
}

pub async fn runs(Project(engine): Project, Path(id): Path<String>) -> ApiResult<Vec<RunLogInfo>> {
    Ok(Json(engine.run_logs(&id).await?))
}

pub async fn run_events(
    Project(engine): Project,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<Vec<RunLogLine>> {
    Ok(Json(engine.run_log(&id, &name).await?))
}
