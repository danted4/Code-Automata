//! The window's look before the page paints: the background color, and light or dark, of the theme
//! the page last used. Without it the window shows white (the webview's default) until the page's
//! styles arrive. Kept in `window-theme.json` in the app data folder, apart from the app settings
//! (whose file is strict), and written by `set_window_theme` whenever the page's theme changes.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::utils::config::Color;
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowTheme {
    /// `#rrggbb`.
    pub background: String,
    pub dark: bool,
}

impl Default for WindowTheme {
    /// The dark theme's, as the page's first paint has it (`globals.css`).
    fn default() -> Self {
        WindowTheme {
            background: "#0f172a".into(),
            dark: true,
        }
    }
}

impl WindowTheme {
    /// The window's background, the default's when the saved one is not `#rrggbb`.
    pub fn color(&self) -> Color {
        let (r, g, b) = rgb(&self.background)
            .or_else(|| rgb(&WindowTheme::default().background))
            .unwrap_or((15, 23, 42));
        Color(r, g, b, 255)
    }
}

/// `#rrggbb` as its three channels.
pub fn rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let hex = hex.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some((channel(0)?, channel(2)?, channel(4)?))
}

pub fn file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|d| d.join("window-theme.json"))
}

/// The saved look, or the default when there is none or it cannot be read.
pub fn load_from(path: &Path) -> WindowTheme {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_to(path: &Path, theme: &WindowTheme) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string(theme).map_err(std::io::Error::other)?;
    std::fs::write(path, text)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_hex_color_reads_as_its_channels_and_anything_else_as_none() {
        assert_eq!(rgb("#0f172a"), Some((15, 23, 42)));
        assert_eq!(rgb("#FFFFFF"), Some((255, 255, 255)));
        for bad in ["0f172a", "#0f17", "#zzzzzz", "", "#0f172a00"] {
            assert_eq!(rgb(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_look_round_trips_and_a_missing_or_broken_file_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("window-theme.json");
        assert_eq!(load_from(&path), WindowTheme::default());
        let light = WindowTheme {
            background: "#ffffff".into(),
            dark: false,
        };
        save_to(&path, &light).unwrap();
        assert_eq!(load_from(&path), light);
        assert_eq!(light.color(), Color(255, 255, 255, 255));
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(load_from(&path), WindowTheme::default());
        let broken = WindowTheme {
            background: "red".into(),
            dark: true,
        };
        assert_eq!(broken.color(), Color(15, 23, 42, 255));
    }
}
