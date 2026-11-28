//! Small persisted state for the main desktop window.

use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use gpui::{Bounds, Point, WindowBounds, px, size};
use serde::{Deserialize, Serialize};

const MIN_WIDTH: f32 = 480.0;
const MIN_HEIGHT: f32 = 320.0;
const MAX_DIMENSION: f32 = 20_000.0;

#[derive(Debug, Serialize, Deserialize)]
struct SavedWindow {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    maximized: bool,
}

/// Reads the window bounds from the user's config directory, if valid.
pub fn load() -> Option<WindowBounds> {
    let path = state_path()?;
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

/// Saves the current windowed/restore bounds.
pub fn save(bounds: WindowBounds) -> Result<()> {
    let Some(path) = state_path() else {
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

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("could not create the config folder {}", parent.display()))?;
    }
    fs::write(&path, json)
        .with_context(|| format!("could not save the window state at {}", path.display()))
}

fn state_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("window.json"))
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
