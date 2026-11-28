//! Small persisted state for the main desktop window.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use gpui::{Bounds, Point, WindowBounds, px, size};
use serde::{Deserialize, Serialize};

const MIN_WIDTH: f32 = 480.0;
const MIN_HEIGHT: f32 = 320.0;
const MAX_DIMENSION: f32 = 20_000.0;

const WINDOW_STATE_FILE: &str = "window.json";
const RECENT_PROJECT_FILE: &str = "last-project.json";

#[derive(Debug, Serialize, Deserialize)]
struct SavedWindow {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    maximized: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedRecentProject {
    project: PathBuf,
}

/// Reads the window bounds from the user's config directory, if valid.
pub fn load() -> Option<WindowBounds> {
    let path = state_path(WINDOW_STATE_FILE)?;
    let json = fs::read_to_string(path).ok()?;
    let saved: SavedWindow = serde_json::from_str(&json).ok()?;
    if !saved.x.is_finite()
        || !saved.y.is_finite()
        || !saved.width.is_finite()
        || !saved.height.is_finite()
        || saved.width < MIN_WIDTH
        || saved.height < MIN_HEIGHT
        || saved.width > MAX_DIMENSION
        || saved.height > MAX_DIMENSION
        || saved.x.abs() > MAX_DIMENSION
        || saved.y.abs() > MAX_DIMENSION
    {
        return None;
    }

    let bounds = Bounds {
        origin: Point {
            x: px(saved.x),
            y: px(saved.y),
        },
        size: size(px(saved.width), px(saved.height)),
    };

    Some(if saved.maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    })
}

/// Reads the project folder that was open when CropScan last exited.
pub fn load_recent_project() -> Option<PathBuf> {
    let path = state_path(RECENT_PROJECT_FILE)?;
    let json = fs::read_to_string(path).ok()?;
    let saved: SavedRecentProject = serde_json::from_str(&json).ok()?;
    saved.project.is_dir().then_some(saved.project)
}

/// Saves the current windowed/restore bounds.
pub fn save(bounds: WindowBounds) -> Result<()> {
    let Some(path) = state_path(WINDOW_STATE_FILE) else {
        return Ok(());
    };
    let (bounds, maximized) = match bounds {
        WindowBounds::Windowed(bounds) => (bounds, false),
        WindowBounds::Maximized(bounds) => (bounds, true),
        WindowBounds::Fullscreen(bounds) => (bounds, false),
    };
    let saved = SavedWindow {
        x: bounds.origin.x.as_f32(),
        y: bounds.origin.y.as_f32(),
        width: bounds.size.width.as_f32(),
        height: bounds.size.height.as_f32(),
        maximized,
    };
    let json = serde_json::to_vec_pretty(&saved).context("could not serialize window state")?;

    write_state_file(&path, &json).context("could not save the window state")
}

/// Remembers the project folder so the next launch can reopen it.
pub fn save_recent_project(project: &Path) -> Result<()> {
    let Some(path) = state_path(RECENT_PROJECT_FILE) else {
        return Ok(());
    };
    let project = project
        .canonicalize()
        .unwrap_or_else(|_| project.to_path_buf());
    let json = serde_json::to_vec_pretty(&SavedRecentProject { project })
        .context("could not serialize the recent project")?;

    write_state_file(&path, &json).context("could not save the recent project")
}

fn write_state_file(path: &Path, contents: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create the config folder {}", parent.display()))?;
    }
    fs::write(path, contents)
        .with_context(|| format!("could not write the state file at {}", path.display()))
}

fn state_path(file: &str) -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(file))
}

fn config_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|dir| dir.join("cropscan"))
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("cropscan")
        })
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .map(|dir| dir.join("cropscan"))
    }
}
