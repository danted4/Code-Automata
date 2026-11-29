//! Desktop notifications when a task starts waiting for the user: the planner asked a question,
//! a plan waits for approval, review needs a decision, or work reached Human Review
//! (`Task::attention`). Every engine the server opens is watched, so a task in a project that is
//! not on screen is caught too. Only while the app's window is not focused (on screen, the board
//! shows it already), and only on a change: a task that was already waiting when its project
//! opened does not notify.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use ca_core::engine::{Engine, EngineEvent};
use ca_core::task::Attention;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::server::Server;

/// Watch every engine, those open now and those opened later, each once.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(state) = app.state::<Server>().state().await else {
            return;
        };
        // Subscribed before listing, so none opens unseen; one seen both ways is watched once.
        let mut opened = state.subscribe_opened();
        let mut watched: Vec<Weak<Engine>> = Vec::new();
        let mut watch_once = |engine: Arc<Engine>| {
            watched.retain(|w| w.strong_count() > 0);
            if watched
                .iter()
                .any(|w| w.upgrade().is_some_and(|e| Arc::ptr_eq(&e, &engine)))
            {
                return;
            }
            watched.push(Arc::downgrade(&engine));
            watch_engine(app.clone(), &engine);
        };
        for engine in state.engines().await {
            watch_once(engine);
        }
        loop {
            match opened.recv().await {
                Ok(engine) => watch_once(engine),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

/// Follow one engine's task changes. Only a weak reference is kept, so the engine is dropped
/// when the server stops it; its event channel then closes and the watcher ends.
fn watch_engine(app: AppHandle, engine: &Arc<Engine>) {
    let mut events = engine.subscribe();
    let weak = Arc::downgrade(engine);
    tauri::async_runtime::spawn(async move {
        // What each task waited for when last seen.
        let mut last: HashMap<String, Option<Attention>> = HashMap::new();
        if let Some(engine) = weak.upgrade()
            && let Ok(list) = engine.list_tasks().await
        {
            for t in list.tasks {
                last.insert(t.id.clone(), t.attention());
            }
        }
        loop {
            let id = match events.recv().await {
                Ok(EngineEvent::TaskChanged { task_id }) => task_id,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            let Some(engine) = weak.upgrade() else {
                break;
            };
            let Ok(task) = engine.get_task(&id).await else {
                continue;
            };
            drop(engine);
            let Some(task) = task else {
                last.remove(&id);
                continue;
            };
            let now = task.attention();
            let before = last.insert(id, now);
            if let Some(attention) = now
                && before.flatten() != Some(attention)
                && !focused(&app)
            {
                notify(&app, attention, &task.title);
            }
        }
    });
}

fn focused(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

fn notify(app: &AppHandle, attention: Attention, title: &str) {
    if let Err(e) = app
        .notification()
        .builder()
        .title(attention.text())
        .body(title)
        .show()
    {
        log::warn!("could not show a notification: {e}");
    }
}
