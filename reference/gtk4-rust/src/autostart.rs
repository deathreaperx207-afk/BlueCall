//! Start-on-login through the XDG autostart specification.
//!
//! The package ships a system-wide entry in `/etc/xdg/autostart`. A user who
//! turns autostart off gets a personal entry with `Hidden=true`, which the
//! specification says overrides the system one; turning it back on removes
//! that override.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// File name of the autostart entry (must match the system-wide one).
pub const ENTRY_NAME: &str = "bluecall.desktop";

const ENTRY: &str = "\
[Desktop Entry]
Type=Application
Name=BlueCall
Comment=Bluetooth phone calls on your desktop
Exec=bluecall --background
Icon=bluecall
Terminal=false
Categories=Utility;
X-GNOME-Autostart-enabled=true
X-KDE-autostart-phase=2
Hidden=false
";

/// The personal entry's contents. `program` replaces the bare command name:
/// a copy installed outside the session's `PATH` (a portable install in
/// `~/.local/bin`, say) still has to start at login.
fn entry_contents(program: Option<&Path>, hidden: bool) -> String {
    let mut contents = ENTRY.to_string();
    if let Some(program) = program.and_then(Path::to_str) {
        contents = contents.replace(
            "Exec=bluecall --background",
            &format!("Exec={} --background", quote_exec(program)),
        );
    }
    if hidden {
        contents = contents.replace("Hidden=false", "Hidden=true");
    }
    contents
}

/// Quotes a program path for a desktop entry's `Exec` key.
fn quote_exec(program: &str) -> String {
    let plain = program
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+@:,".contains(c));
    if plain {
        return program.to_string();
    }
    let mut quoted = String::from("\"");
    for c in program.chars() {
        match c {
            // Escaped once for the quoted argument and, for the backslash,
            // once more for the desktop-entry string value.
            '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// `$XDG_CONFIG_HOME/autostart` (or `~/.config/autostart`).
pub fn user_autostart_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("autostart"))
}

pub fn user_entry() -> Option<PathBuf> {
    user_autostart_dir().map(|dir| dir.join(ENTRY_NAME))
}

/// True when a system-wide autostart entry is installed.
pub fn system_entry_exists() -> bool {
    // Autostart entries live under the *configuration* directories.
    let config_dirs = std::env::var_os("XDG_CONFIG_DIRS")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    std::env::split_paths(&config_dirs)
        .filter(|p| !p.as_os_str().is_empty())
        .chain(std::iter::once(PathBuf::from("/etc/xdg")))
        .any(|dir| dir.join("autostart").join(ENTRY_NAME).is_file())
}

fn entry_is_hidden(path: &Path) -> bool {
    let Ok(contents) = fs::read_to_string(path) else {
        return false;
    };
    contents.lines().any(|line| {
        // Desktop-entry keys are case-insensitive and may be padded with spaces.
        line.split_once('=').is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case("Hidden") && value.trim().eq_ignore_ascii_case("true")
        })
    })
}

/// Whether BlueCall currently starts when the user logs in.
pub fn is_enabled() -> bool {
    match user_entry() {
        Some(entry) if entry.is_file() => !entry_is_hidden(&entry),
        _ => system_entry_exists(),
    }
}

/// Makes the effective autostart state match `enabled`.
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let Some(entry) = user_entry() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no home directory for the autostart entry",
        ));
    };
    if enabled && system_entry_exists() {
        // The system-wide entry already starts BlueCall; drop the override.
        return match fs::remove_file(&entry) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    if let Some(parent) = entry.parent() {
        fs::create_dir_all(parent)?;
    }
    // Without a system-wide entry this file is what starts BlueCall, so it
    // names the running program by its full path.
    let program = if system_entry_exists() {
        None
    } else {
        std::env::current_exe().ok()
    };
    let contents = entry_contents(program.as_deref(), !enabled);
    let mut file = fs::File::create(&entry)?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_entries_are_recognised() {
        let dir = std::env::temp_dir().join(format!("bluecall-autostart-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(ENTRY_NAME);
        fs::write(&path, ENTRY).unwrap();
        assert!(!entry_is_hidden(&path));
        fs::write(&path, ENTRY.replace("Hidden=false", "Hidden=true")).unwrap();
        assert!(entry_is_hidden(&path));
        fs::write(&path, "[Desktop Entry]\nhidden = TRUE\n").unwrap();
        assert!(entry_is_hidden(&path));
        fs::write(&path, "[Desktop Entry]\nHidden=false\nHidden=true\n").unwrap();
        assert!(entry_is_hidden(&path));
        assert!(!entry_is_hidden(&dir.join("missing.desktop")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_personal_entry_names_the_program_and_its_state() {
        assert_eq!(entry_contents(None, false), ENTRY);
        assert!(entry_contents(None, true).contains("Hidden=true\n"));

        let local = entry_contents(Some(Path::new("/home/sam/.local/bin/bluecall")), false);
        assert!(local.contains("Exec=/home/sam/.local/bin/bluecall --background\n"));
        assert!(local.contains("Hidden=false\n"));

        let spaced = entry_contents(Some(Path::new("/opt/my apps/100%/bluecall")), true);
        assert!(spaced.contains("Exec=\"/opt/my apps/100%%/bluecall\" --background\n"));
        assert!(spaced.contains("Hidden=true\n"));
        assert_eq!(quote_exec(r#"/a"b\c"#), r#""/a\\"b\\\\c""#);
    }

    #[test]
    fn the_entry_is_a_valid_desktop_file() {
        assert!(ENTRY.starts_with("[Desktop Entry]\n"));
        assert!(ENTRY.contains("Type=Application\n"));
        assert!(ENTRY.contains("Exec=bluecall --background\n"));
        assert!(ENTRY.contains("Hidden=false\n"));
    }
}
