//! XDG autostart adapter for the renamed Qt executable.
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const ENTRY_NAME: &str = "bluecall-qt.desktop";
const ENTRY: &str = "[Desktop Entry]\nType=Application\nName=BlueCall\nComment=Bluetooth phone calls on your desktop\nExec=bluecall-qt --background\nIcon=bluecall\nTerminal=false\nCategories=Utility;Telephony;\nX-GNOME-Autostart-enabled=true\nX-KDE-autostart-phase=2\nHidden=false\n";

fn user_entry() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("autostart").join(ENTRY_NAME))
}

fn system_entries() -> Vec<PathBuf> {
    let dirs = std::env::var_os("XDG_CONFIG_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into());
    let mut paths: Vec<PathBuf> = std::env::split_paths(&dirs)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    let standard = PathBuf::from("/etc/xdg");
    if !paths.contains(&standard) {
        paths.push(standard);
    }
    paths.into_iter().map(|p| p.join("autostart").join(ENTRY_NAME)).collect()
}

fn system_entry_exists() -> bool {
    system_entries().iter().any(|p| p.is_file())
}

fn hidden(path: &Path) -> bool {
    fs::read_to_string(path).ok().is_some_and(|body| {
        body.lines().any(|line| {
            line.split_once('=').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("Hidden")
                    && value.trim().eq_ignore_ascii_case("true")
            })
        })
    })
}

pub fn is_enabled() -> bool {
    match user_entry() {
        Some(path) if path.is_file() => !hidden(&path),
        _ => system_entry_exists(),
    }
}

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let path = user_entry().ok_or_else(|| {
        io::Error::new(io::ErrorKind::NotFound, "no home directory for autostart entry")
    })?;
    if enabled && system_entry_exists() {
        return match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let content = if enabled {
        ENTRY.to_owned()
    } else {
        ENTRY.replace("Hidden=false", "Hidden=true")
    };
    let mut file = fs::File::create(path)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()
}
