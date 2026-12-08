use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use ca_core::Provider;
use ca_core::agent::models::ModelList;
use ca_core::agent::{login, preflight};

use super::Body;
use super::types::{
    ChooseCliRequest, CliPath, OpenProjectRequest, OpenProjectResponse, ProviderInfo,
};
use crate::error::ApiError;
use crate::state::AppState;

/// Open (or find) the project's engine. The UI calls this when the user picks a folder, to show
/// a clear error for a folder that is not a repository or is open in another app.
pub async fn open(
    State(state): State<Arc<AppState>>,
    Body(req): Body<OpenProjectRequest>,
) -> Result<Json<OpenProjectResponse>, ApiError> {
    // Checked on every open, even when the engine is already open: a workspace that gained a
    // folder that is not a repository is refused until it is moved out.
    let project = ca_core::ProjectDir::open(&req.path).await?;
    let engine = state.engine(project.root()).await?;
    Ok(Json(OpenProjectResponse {
        root: project.root().to_path_buf(),
        kind: project.kind(),
        repos: project.repos().iter().map(|r| r.name.clone()).collect(),
        reconcile_problems: engine.reconcile_problems().to_vec(),
    }))
}

/// The agents a task can use, in the order the UI offers them, each with whether it is installed
/// and logged in.
pub async fn providers(State(state): State<Arc<AppState>>) -> Json<Vec<ProviderInfo>> {
    let offered = offered(&state);
    // Each check starts a CLI and may take a second, so they run at once.
    let handles: Vec<_> = offered
        .iter()
        .map(|(provider, label)| {
            let (provider, label, bins) = (*provider, *label, state.config.bins.clone());
            tokio::spawn(async move { info(provider, label, &bins).await })
        })
        .collect();
    let mut providers = Vec::with_capacity(handles.len());
    for handle in handles {
        match handle.await {
            Ok(info) => providers.push(info),
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }
    Json(providers)
}

/// One agent checked again: what the page asks after the user logs a CLI in.
pub async fn provider(
    State(state): State<Arc<AppState>>,
    Path(provider): Path<String>,
) -> Result<Json<ProviderInfo>, ApiError> {
    let provider: Provider = serde_json::from_value(serde_json::Value::String(provider))
        .map_err(|_| ApiError::bad_request("no such agent"))?;
    let label = offered(&state)
        .into_iter()
        .find(|(p, _)| *p == provider)
        .map(|(_, label)| label)
        .ok_or_else(|| ApiError::bad_request("this agent is not offered"))?;
    Ok(Json(info(provider, label, &state.config.bins).await))
}

/// An agent's check, with the command that logs it in.
async fn info(provider: Provider, label: &str, bins: &ca_core::agent::Binaries) -> ProviderInfo {
    let preflight = preflight::check(provider, bins).await;
    let login = preflight
        .binary
        .as_deref()
        .and_then(|binary| login::command(provider, binary, bins))
        .map(|cmd| cmd.display());
    ProviderInfo {
        provider,
        label: label.to_string(),
        preflight,
        login,
    }
}

/// How long a CLI's model list is kept before asking it again.
const MODELS_FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The models an agent offers for the task dialog: its own list where the CLI can give one, else
/// the app's (see `ca_core::agent::models`). Kept for ten minutes, since listing runs the CLI.
pub async fn models(
    State(state): State<Arc<AppState>>,
    Path(provider): Path<String>,
) -> Result<Json<ModelList>, ApiError> {
    let provider: Provider = serde_json::from_value(serde_json::Value::String(provider))
        .map_err(|_| ApiError::bad_request("no such agent"))?;
    if !offered(&state).iter().any(|(p, _)| *p == provider) {
        return Err(ApiError::bad_request("this agent is not offered"));
    }
    if let Some((at, list)) = state.models.lock().await.get(&provider)
        && at.elapsed() < MODELS_FRESH
    {
        return Ok(Json(list.clone()));
    }
    let list = ca_core::agent::models::list(provider, &state.config.bins).await;
    // A fallback after a failed listing is not kept: the next ask tries the CLI again (it may have
    // been installed, found or logged in meanwhile).
    let fallback = ca_core::agent::models::can_list(provider)
        && list.source == ca_core::agent::models::ModelSource::Curated;
    if !fallback {
        state
            .models
            .lock()
            .await
            .insert(provider, (std::time::Instant::now(), list.clone()));
    }
    Ok(Json(list))
}

/// The agents offered, in the order the UI shows them.
fn offered(state: &AppState) -> Vec<(Provider, &'static str)> {
    let mut offered: Vec<(Provider, &'static str)> = ca_core::agent::APP_PROVIDERS
        .iter()
        .map(|p| (*p, ca_core::agent::provider_label(*p)))
        .collect();
    // A recorded demo shows the production list; the mock plays one of them.
    if state.config.allow_mock && state.config.bins.stand_in().is_none() {
        offered.push((Provider::Mock, "Mock (tests)"));
    }
    offered
}

/// The CLI file chosen for each agent whose file can be chosen (all but the mock agent).
pub async fn cli_paths(State(state): State<Arc<AppState>>) -> Json<Vec<CliPath>> {
    let chosen = state.config.bins.chosen_paths();
    Json(
        offered(&state)
            .into_iter()
            .filter(|(provider, _)| *provider != Provider::Mock)
            .map(|(provider, label)| CliPath {
                provider,
                label: label.to_string(),
                path: chosen.get(&provider).cloned(),
            })
            .collect(),
    )
}

/// Choose an agent's CLI file (or go back to finding it), then check the agent again so the UI
/// shows the result at once.
pub async fn choose_cli(
    State(state): State<Arc<AppState>>,
    Path(provider): Path<String>,
    Body(req): Body<ChooseCliRequest>,
) -> Result<Json<ProviderInfo>, ApiError> {
    // Parsed here, not by axum, so an unknown name gets the API's JSON error.
    let provider: Provider = serde_json::from_value(serde_json::Value::String(provider))
        .map_err(|_| ApiError::bad_request("no such agent"))?;
    let label = offered(&state)
        .into_iter()
        .find(|(p, _)| *p == provider && *p != Provider::Mock)
        .map(|(_, label)| label)
        .ok_or_else(|| ApiError::bad_request("this agent's file cannot be chosen"))?;
    let bins = &state.config.bins;
    // Another file may list other models.
    state.models.lock().await.remove(&provider);
    bins.choose(provider, req.path).await.map_err(|e| match e {
        // A file that is not a usable CLI is a bad request, not a state conflict.
        ca_core::CoreError::Invalid(message) => ApiError::bad_request(message),
        other => other.into(),
    })?;
    Ok(Json(info(provider, label, bins).await))
}
