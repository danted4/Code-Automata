//! The commands behind `ui/src/lib/native.ts`. Each is listed in `build.rs` and allowed in
//! `capabilities/main.json`; the page can call nothing else.
//!
//! Paths the page sends are checked against the projects the server has open (`paths.rs`).

use serde::Serialize;
use tauri::{AppHandle, Manager, State, Theme};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::editors::{self, Editor, EditorId};
use crate::paths::inside_open_project;
use crate::server::Server;
use crate::terminals;

/// `native.ts`'s `OpenEditorResult`.
#[derive(Debug, Serialize)]
pub struct OpenResult {
    success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl From<Result<(), String>> for OpenResult {
    fn from(result: Result<(), String>) -> Self {
        match result {
            Ok(()) => OpenResult {
                success: true,
                error: None,
            },
            Err(e) => {
                log::warn!("{e}");
                OpenResult {
                    success: false,
                    error: Some(e),
                }
            }
        }
    }
}

/// The folder picker; `None` when cancelled.
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Open a project")
        .pick_folder(move |folder| {
            let _ = tx.send(folder);
        });
    let folder = rx.await.ok()??;
    let path = folder.into_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// A file picker (an agent's CLI); `None` when cancelled. Only the chosen path is returned; the
/// server checks the file before using it.
#[tauri::command]
pub async fn pick_file(app: AppHandle, title: String) -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().set_title(title).pick_file(move |file| {
        let _ = tx.send(file);
    });
    let file = rx.await.ok()??;
    let path = file.into_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn available_editors(server: State<'_, Server>) -> Result<Vec<Editor>, String> {
    let bins = server.bins().await?;
    Ok(editors::detect(&bins, editors::system_app_paths))
}

/// Whether `path` is an existing folder inside an open project (false for anything else).
#[tauri::command]
pub async fn path_exists(server: State<'_, Server>, path: String) -> Result<bool, String> {
    let roots = server.state().await?.open_roots().await;
    Ok(inside_open_project(&path, &roots).is_ok())
}

/// Open a worktree in Cursor or VS Code. `projectPath` from the page is not needed: the folder
/// is checked against every open project.
#[tauri::command]
pub async fn open_in_editor(
    server: State<'_, Server>,
    worktree_path: String,
    editor_id: EditorId,
) -> Result<OpenResult, String> {
    let result = async {
        let roots = server.state().await?.open_roots().await;
        let folder = inside_open_project(&worktree_path, &roots)?;
        let bins = server.bins().await?;
        let launch = editors::launch_for(editor_id, &bins, &editors::system_app_paths(editor_id))
            .ok_or_else(|| format!("{} is not installed", editor_id.label()))?;
        editors::open(&launch, &folder, &bins).await
    }
    .await;
    Ok(result.into())
}

/// The terminals of this system and whether each is installed.
#[tauri::command]
pub async fn available_terminals(
    server: State<'_, Server>,
) -> Result<Vec<terminals::Terminal>, String> {
    let bins = server.bins().await?;
    Ok(terminals::detect(&bins))
}

/// Open a terminal at a worktree (or a workspace task's folder), in the terminal chosen in the app
/// settings, else the first one found.
#[tauri::command]
pub async fn open_in_terminal(
    app: AppHandle,
    server: State<'_, Server>,
    path: String,
) -> Result<OpenResult, String> {
    let result = async {
        let roots = server.state().await?.open_roots().await;
        let folder = inside_open_project(&path, &roots)?;
        let bins = server.bins().await?;
        let chosen = crate::app_settings::load(&app).terminal;
        terminals::open(chosen, &folder, &bins).await
    }
    .await;
    Ok(result.into())
}

/// Log a CLI in: a terminal at the open project's folder running its login command, from the file
/// the agents run (the terminal chosen in the app settings when it can run a command, else the
/// first found that can). The page then checks the CLI again when the window regains focus.
#[tauri::command]
pub async fn login_in_terminal(
    app: AppHandle,
    server: State<'_, Server>,
    provider: ca_core::Provider,
    path: String,
) -> Result<OpenResult, String> {
    let result = async {
        let roots = server.state().await?.open_roots().await;
        let folder = inside_open_project(&path, &roots)?;
        let bins = server.bins().await?;
        let login = ca_core::agent::login::find(provider, &bins)
            .ok_or_else(|| format!("{} was not found", ca_core::agent::provider_label(provider)))?;
        let command: Vec<String> = std::iter::once(login.program.to_string_lossy().into_owned())
            .chain(login.args)
            .collect();
        let chosen = crate::app_settings::load(&app).terminal;
        terminals::run_command(chosen, &folder, &command, &login.env_remove, &bins).await
    }
    .await;
    Ok(result.into())
}

/// Show a worktree in Finder, Explorer or the file manager: the folder is selected in its parent,
/// never opened. Opening a folder on macOS launches it if it is an app bundle (`Tool.app`), and
/// an agent can leave one in a worktree.
#[tauri::command]
pub async fn reveal_folder(
    app: AppHandle,
    server: State<'_, Server>,
    worktree_path: String,
) -> Result<OpenResult, String> {
    let result = async {
        let roots = server.state().await?.open_roots().await;
        let folder = inside_open_project(&worktree_path, &roots)?;
        app.opener()
            .reveal_item_in_dir(&folder)
            .map_err(|e| format!("could not show the folder: {e}"))
    }
    .await;
    Ok(result.into())
}

/// The window's title bar and frame drawn light or dark as the page's theme is. Without it they
/// follow the system's setting: a light title bar over a dark theme on Windows. The theme's
/// `background` (`#rrggbb`), with the light or dark, is kept for the next launch, so the window
/// opens in it rather than white (`window_theme`).
#[tauri::command]
pub fn set_window_theme(
    window: tauri::WebviewWindow,
    dark: bool,
    background: Option<String>,
) -> Result<(), String> {
    let theme = if dark { Theme::Dark } else { Theme::Light };
    window
        .set_theme(Some(theme))
        .map_err(|e| format!("could not set the window's theme: {e}"))?;
    if let Some(background) = background.filter(|b| crate::window_theme::rgb(b).is_some())
        && let Some(file) = crate::window_theme::file(window.app_handle())
    {
        let look = crate::window_theme::WindowTheme { background, dark };
        // A look that cannot be kept only means a plain first frame next time.
        if crate::window_theme::load_from(&file) != look
            && let Err(e) = crate::window_theme::save_to(&file, &look)
        {
            log::warn!("could not keep the window's colors: {e}");
        }
    }
    Ok(())
}
