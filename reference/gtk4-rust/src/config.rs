//! User settings: a small, strictly local JSON file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Default gap between the floating controller and the screen / panel edge.
pub const DEFAULT_MARGIN: i32 = 24;
pub const MIN_MARGIN: i32 = 8;
pub const MAX_MARGIN: i32 = 96;

/// Administrator-provided defaults, installed by the package. Read-only for
/// BlueCall: the user's own choices are only ever written to their settings.
pub const SYSTEM_DEFAULTS_PATH: &str = "/etc/bluecall/settings.json";

/// Corner the floating call controller is anchored to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Position {
    #[default]
    BottomRight,
    BottomLeft,
    TopRight,
    TopLeft,
}

impl Position {
    pub fn label(self) -> &'static str {
        match self {
            Position::BottomRight => "Bottom right",
            Position::BottomLeft => "Bottom left",
            Position::TopRight => "Top right",
            Position::TopLeft => "Top left",
        }
    }

    pub const ALL: [Position; 4] = [
        Position::BottomRight,
        Position::BottomLeft,
        Position::TopRight,
        Position::TopLeft,
    ];
}

/// Which monitor the floating controller appears on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MonitorChoice {
    /// The monitor that currently holds the pointer / is primary.
    #[default]
    Auto,
    /// The primary monitor reported by the desktop.
    Primary,
    /// A specific output, identified by its connector name.
    Connector(String),
}

/// When to post a desktop notification for an incoming call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationMode {
    Never,
    /// Only when the floating controller cannot be shown.
    #[default]
    Fallback,
    Always,
}

/// Reduced-motion preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReducedMotion {
    /// Follow the desktop's animation setting.
    #[default]
    System,
    Always,
    Never,
}

/// Everything BlueCall lets the user configure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Bluetooth address of the phone used for dialling and contacts.
    pub selected_phone: Option<String>,
    /// Show the floating call controller for incoming / active calls.
    pub floating_enabled: bool,
    pub position: Position,
    /// Gap to the horizontal screen edge, in logical pixels.
    pub margin_horizontal: i32,
    /// Gap to the vertical screen edge, in logical pixels.
    pub margin_vertical: i32,
    pub monitor: MonitorChoice,
    /// Keep the controller clear of panels and docks (work area).
    pub respect_work_area: bool,
    /// Extra bottom offset used when the work area cannot be determined.
    pub panel_offset: i32,
    /// Collapse the expanded card when clicking outside it (Wayland only).
    pub collapse_on_outside_click: bool,
    pub start_on_login: bool,
    pub notifications: NotificationMode,
    pub animations: bool,
    pub reduced_motion: ReducedMotion,
    /// Keep contacts and call history between restarts (memory only by default).
    pub persist_cache: bool,
    /// Resolve caller names from the cached contacts when HFP has no name.
    pub match_callers_to_contacts: bool,
    /// Create the missing call-audio links when WirePlumber has not.
    pub manage_audio_routing: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            selected_phone: None,
            floating_enabled: true,
            position: Position::BottomRight,
            margin_horizontal: DEFAULT_MARGIN,
            margin_vertical: DEFAULT_MARGIN,
            monitor: MonitorChoice::Auto,
            respect_work_area: true,
            panel_offset: 0,
            collapse_on_outside_click: true,
            start_on_login: true,
            notifications: NotificationMode::Fallback,
            animations: true,
            reduced_motion: ReducedMotion::System,
            persist_cache: false,
            match_callers_to_contacts: true,
            manage_audio_routing: true,
        }
    }
}

impl Settings {
    /// Clamps numeric values into their supported ranges.
    pub fn sanitized(mut self) -> Self {
        self.margin_horizontal = self.margin_horizontal.clamp(MIN_MARGIN, MAX_MARGIN);
        self.margin_vertical = self.margin_vertical.clamp(MIN_MARGIN, MAX_MARGIN);
        self.panel_offset = self.panel_offset.clamp(0, 400);
        if let Some(address) = &self.selected_phone {
            let trimmed = address.trim();
            if trimmed.is_empty() {
                self.selected_phone = None;
            } else {
                self.selected_phone = Some(trimmed.to_ascii_uppercase());
            }
        }
        self
    }

    /// Whether animations should run, given the desktop's preference.
    pub fn animations_enabled(&self, system_reduced_motion: bool) -> bool {
        if !self.animations {
            return false;
        }
        match self.reduced_motion {
            ReducedMotion::Always => false,
            ReducedMotion::Never => true,
            ReducedMotion::System => !system_reduced_motion,
        }
    }

    /// Loads settings, falling back to defaults when the file is missing or
    /// unreadable. The second value is a human-readable warning, if any.
    pub fn load(path: &Path) -> (Settings, Option<String>) {
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return (Settings::default(), None)
            }
            Err(err) => {
                return (
                    Settings::default(),
                    Some(format!("could not read {}: {err}", path.display())),
                )
            }
        };
        match serde_json::from_str::<Settings>(&raw) {
            Ok(settings) => (settings.sanitized(), None),
            Err(err) => (
                Settings::default(),
                Some(format!(
                    "{} is not valid BlueCall settings ({err}); using defaults",
                    path.display()
                )),
            ),
        }
    }

    /// Loads the user's settings on top of the administrator's defaults in
    /// `system` (normally [`SYSTEM_DEFAULTS_PATH`]): a key the user's file
    /// does not set takes the administrator's value, and a key neither sets
    /// takes the built-in default. Problems are reported as warnings and the
    /// offending file is ignored.
    pub fn load_layered(user: &Path, system: &Path) -> (Settings, Option<String>) {
        let mut warnings = Vec::new();
        let mut read = |path: &Path| match read_object(path) {
            Ok(object) => object,
            Err(warning) => {
                warnings.push(warning);
                None
            }
        };
        let system_object = read(system);
        let user_object = read(user).unwrap_or_default();
        let parse = |object: serde_json::Map<String, serde_json::Value>| {
            serde_json::from_value::<Settings>(object.into()).map(Settings::sanitized)
        };

        let mut settings = None;
        if let Some(mut merged) = system_object {
            merged.extend(user_object.clone());
            match parse(merged) {
                Ok(parsed) => settings = Some(parsed),
                // A bad administrator value must not cost the user their own
                // settings; it could equally be the user's value, which the
                // next attempt reports.
                Err(err) => warnings.push(format!(
                    "{} and {} do not combine into valid BlueCall settings ({err}); \
                     ignoring the former",
                    system.display(),
                    user.display()
                )),
            }
        }
        let settings = settings.unwrap_or_else(|| match parse(user_object) {
            Ok(parsed) => parsed,
            Err(err) => {
                warnings.push(format!(
                    "{} is not valid BlueCall settings ({err}); using defaults",
                    user.display()
                ));
                Settings::default()
            }
        });
        let warning = (!warnings.is_empty()).then(|| warnings.join("; "));
        (settings, warning)
    }

    /// Atomically writes the settings with user-only permissions.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            create_private_dir(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        let tmp = path.with_extension("json.tmp");
        {
            let mut file = create_private_file(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.write_all(b"\n")?;
            file.sync_all()?;
        }
        fs::rename(&tmp, path)
    }
}

/// Reads a settings file as a JSON object. A missing file is not an error.
fn read_object(path: &Path) -> Result<Option<serde_json::Map<String, serde_json::Value>>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("could not read {}: {err}", path.display())),
    };
    match serde_json::from_str(&raw) {
        Ok(serde_json::Value::Object(object)) => Ok(Some(object)),
        Ok(_) => Err(format!(
            "{} is not a JSON object; ignoring it",
            path.display()
        )),
        Err(err) => Err(format!(
            "{} is not valid JSON ({err}); ignoring it",
            path.display()
        )),
    }
}

/// Creates a directory (and parents) that only the user can read.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    // `recursive` honours the umask for parents created along the way; make
    // sure the leaf itself is private.
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    Ok(())
}

fn create_private_file(path: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

/// `$XDG_CONFIG_HOME/bluecall` (or `~/.config/bluecall`).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("bluecall"));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".config").join("bluecall"))
}

pub fn settings_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("settings.json"))
}

/// `$XDG_CACHE_HOME/bluecall` (or `~/.cache/bluecall`).
pub fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir).join("bluecall"));
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(".cache").join("bluecall"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_product_specification() {
        let s = Settings::default();
        assert!(s.floating_enabled);
        assert_eq!(s.position, Position::BottomRight);
        assert_eq!(s.margin_horizontal, DEFAULT_MARGIN);
        assert_eq!(s.margin_vertical, DEFAULT_MARGIN);
        assert!(s.respect_work_area);
        assert!(s.start_on_login);
        assert!(s.animations);
        assert!(!s.persist_cache, "contact caching on disk must be opt-in");
        assert_eq!(s.notifications, NotificationMode::Fallback);
    }

    #[test]
    fn reduced_motion_follows_system_by_default() {
        let s = Settings::default();
        assert!(s.animations_enabled(false));
        assert!(!s.animations_enabled(true));

        let forced = Settings {
            reduced_motion: ReducedMotion::Always,
            ..Settings::default()
        };
        assert!(!forced.animations_enabled(false));

        let off = Settings {
            reduced_motion: ReducedMotion::Never,
            ..Settings::default()
        };
        assert!(off.animations_enabled(true));

        let disabled = Settings {
            animations: false,
            ..Settings::default()
        };
        assert!(!disabled.animations_enabled(false));
    }

    #[test]
    fn sanitizing_clamps_out_of_range_values() {
        let s = Settings {
            margin_horizontal: -5,
            margin_vertical: 5000,
            panel_offset: -3,
            selected_phone: Some(" aa:bb:cc:dd:ee:ff ".into()),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.margin_horizontal, MIN_MARGIN);
        assert_eq!(s.margin_vertical, MAX_MARGIN);
        assert_eq!(s.panel_offset, 0);
        assert_eq!(s.selected_phone.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
    }

    #[test]
    fn settings_round_trip_through_json() {
        let dir = std::env::temp_dir().join(format!("bluecall-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("settings.json");
        let settings = Settings {
            selected_phone: Some("AA:BB:CC:DD:EE:FF".into()),
            position: Position::TopLeft,
            monitor: MonitorChoice::Connector("DP-1".into()),
            notifications: NotificationMode::Always,
            margin_horizontal: 30,
            ..Settings::default()
        };
        settings.save(&path).expect("save");
        let (loaded, warning) = Settings::load(&path);
        assert_eq!(warning, None);
        assert_eq!(loaded, settings);

        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "settings must be user-only");
        let dir_mode = fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_and_broken_files_fall_back_to_defaults() {
        let dir = std::env::temp_dir().join(format!("bluecall-cfg-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");

        let (settings, warning) = Settings::load(&path);
        assert_eq!(settings, Settings::default());
        assert!(warning.is_none(), "a missing file is not a warning");

        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "{ not json").unwrap();
        let (settings, warning) = Settings::load(&path);
        assert_eq!(settings, Settings::default());
        assert!(warning.is_some());

        // Unknown keys and partial files keep the defaults for missing fields.
        fs::write(&path, r#"{"position":"top-right","future-option":true}"#).unwrap();
        let (settings, warning) = Settings::load(&path);
        assert_eq!(warning, None);
        assert_eq!(settings.position, Position::TopRight);
        assert!(settings.floating_enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_packaged_defaults_are_the_built_in_defaults() {
        let packaged = include_str!("../packaging/defaults/settings.json");
        let settings: Settings = serde_json::from_str(packaged).expect("valid settings");
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn user_settings_are_layered_over_system_defaults() {
        let dir = std::env::temp_dir().join(format!("bluecall-cfg-layer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let system = dir.join("system.json");
        let user = dir.join("user.json");

        // Neither file: built-in defaults, silently.
        let (settings, warning) = Settings::load_layered(&user, &system);
        assert_eq!(settings, Settings::default());
        assert_eq!(warning, None);

        // The administrator's values apply until the user sets their own.
        fs::write(&system, r#"{"position":"top-left","margin_horizontal":40}"#).unwrap();
        let (settings, warning) = Settings::load_layered(&user, &system);
        assert_eq!(warning, None);
        assert_eq!(settings.position, Position::TopLeft);
        assert_eq!(settings.margin_horizontal, 40);

        fs::write(&user, r#"{"position":"bottom-left"}"#).unwrap();
        let (settings, warning) = Settings::load_layered(&user, &system);
        assert_eq!(warning, None);
        assert_eq!(settings.position, Position::BottomLeft);
        assert_eq!(settings.margin_horizontal, 40);

        // A broken system file is reported and the user's settings survive.
        for broken in ["{ not json", "[1, 2]", r#"{"position":"middle"}"#] {
            fs::write(&system, broken).unwrap();
            fs::write(&user, r#"{"margin_vertical":31}"#).unwrap();
            let (settings, warning) = Settings::load_layered(&user, &system);
            assert!(warning.is_some(), "{broken} must be reported");
            assert_eq!(settings.margin_vertical, 31);
            assert_eq!(settings.position, Position::BottomRight);
        }

        // A broken user file falls back to the built-in defaults.
        fs::write(&system, "{}").unwrap();
        fs::write(&user, r#"{"position":"middle"}"#).unwrap();
        let (settings, warning) = Settings::load_layered(&user, &system);
        assert_eq!(settings, Settings::default());
        assert!(warning.is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
