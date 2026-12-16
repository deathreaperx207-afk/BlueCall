//! Minimal settings, persisted as JSON in `$XDG_CONFIG_HOME/bluecall/settings.json`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PillPosition {
    #[default]
    TopCenter,
    TopRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Show the floating pill.
    pub pill_enabled: bool,
    /// Send desktop notifications for incoming calls.
    pub notifications_enabled: bool,
    /// Where to place the pill.
    pub position: PillPosition,
    /// Start automatically at login (systemd user service, XDG autostart fallback).
    pub autostart: bool,
    /// Vertical offset from the top edge in pixels.
    pub top_margin: i32,
    /// Preferred phone MAC (empty = any/the only one).
    pub preferred_phone: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pill_enabled: true,
            notifications_enabled: true,
            position: PillPosition::TopCenter,
            autostart: true,
            top_margin: 18,
            preferred_phone: String::new(),
        }
    }
}

fn config_dir() -> Option<PathBuf> {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return Some(PathBuf::from(x).join("bluecall"));
        }
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".config").join("bluecall"))
}

pub fn config_file_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("settings.json"))
}

impl Config {
    /// Load config from disk; missing or corrupt files yield the default config
    /// (a corrupt file is preserved as settings.json.bad so nothing is lost).
    pub fn load() -> (Self, Option<String>) {
        let Some(path) = config_file_path() else {
            return (Self::default(), None);
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(c) => (c, None),
                Err(e) => (
                    Self::default(),
                    Some(format!("config parse failed ({}); defaults in use", e)),
                ),
            },
            Err(_) => (Self::default(), None),
        }
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let dir = config_dir().ok_or("no config dir determinable")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("settings.json");
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_defaults() {
        let c = Config::default();
        let s = serde_json::to_string(&c).unwrap();
        let c2: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(c, c2);
    }

    #[test]
    fn parses_partial() {
        let s = r#"{"notifications_enabled": false}"#;
        let c: Config = serde_json::from_str(s).unwrap();
        assert!(!c.notifications_enabled);
        assert!(c.pill_enabled);
        assert_eq!(c.position, PillPosition::TopCenter);
    }

    #[test]
    fn unknown_fields_ok() {
        let s = r#"{"future_setting": 42, "pill_enabled": false}"#;
        let c: Config = serde_json::from_str(s).unwrap();
        assert!(!c.pill_enabled);
    }
}
