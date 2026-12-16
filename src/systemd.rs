//! Autostart management: systemd user service (primary) with an XDG autostart
//! fallback when the systemd user manager is unreachable.
//!
//! Runs entirely as the normal user — never touches system units, never root.

use zbus::Connection;

pub const UNIT_NAME: &str = "bluecall.service";

pub const UNIT_TEMPLATE: &str = "\
[Unit]
Description=BlueCall — Bluetooth phone call pill for KDE
Documentation=https://github.com/deathreaperx207-afk/BlueCall
# BlueCall attaches to the running graphical session (tray + Wayland layer shell).
PartOf=graphical-session.target
After=graphical-session.target

[Service]
Type=simple
ExecStart={exe}
Restart=on-failure
RestartSec=5
# Never as root, never elevated:
User=%U

[Install]
WantedBy=graphical-session.target
";

pub const DESKTOP_TEMPLATE: &str = "\
[Desktop Entry]
Type=Application
Name=BlueCall
Comment=Bluetooth phone call pill
Exec={exe}
TryExec={exe}
Terminal=false
X-GNOME-Autostart-enabled=true
Categories=Network;Phone;
";

pub fn unit_file_content(exe: &str) -> String {
    UNIT_TEMPLATE.replace("{exe}", exe)
}

pub fn desktop_file_content(exe: &str) -> String {
    DESKTOP_TEMPLATE.replace("{exe}", exe)
}

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var("HOME").ok().map(std::path::PathBuf::from)
}

pub fn user_unit_path() -> Option<std::path::PathBuf> {
    home_dir().map(|h| h.join(".config/systemd/user").join(UNIT_NAME))
}

pub fn xdg_autostart_path() -> Option<std::path::PathBuf> {
    home_dir().map(|h| h.join(".config/autostart/bluecall.desktop"))
}

/// Best-effort: systemd user manager on the session bus.
fn user_manager() -> Option<&'static str> {
    // The systemd user instance owns org.freedesktop.systemd1 on the session bus.
    Some("org.freedesktop.systemd1")
}

async fn call_unit_method(
    conn: &Connection,
    member: &str,
    body: &(impl zbus::zvariant::DynamicType + serde::ser::Serialize),
) -> Result<zbus::Reply, String> {
    let Some(dest) = user_manager() else {
        return Err("no user manager".into());
    };
    conn.call_method(
        Some(dest),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        member,
        body,
    )
    .await
    .map_err(|e| e.to_string())
}

async fn write_user_unit(exe: &str) -> Result<std::path::PathBuf, String> {
    let path = user_unit_path().ok_or("no home directory")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, unit_file_content(exe)).map_err(|e| e.to_string())?;
    Ok(path)
}

async fn daemon_reload(conn: &Connection) -> Result<(), String> {
    call_unit_method(conn, "Reload", &()).await.map(|_| ())
}

async fn enable_and_start(conn: &Connection, exe: &str) -> Result<(), String> {
    // 1. Make sure a unit file exists somewhere the user manager can see.
    let user_path = write_user_unit(exe).await?;
    log_debug!("autostart: unit written to {}", user_path.display());
    daemon_reload(conn).await?;

    // 2. Enable it (creates the graphical-session.target.wants symlink).
    let names: Vec<String> = vec![UNIT_NAME.to_string()];
    call_unit_method(conn, "EnableUnitFiles", &(&names, false, true)).await?;
    daemon_reload(conn).await?;

    // 3. Start it now if we are inside a graphical session.
    call_unit_method(conn, "StartUnit", &(UNIT_NAME, "replace")).await?;
    Ok(())
}

async fn disable_and_stop(conn: &Connection) -> Result<(), String> {
    let names: Vec<String> = vec![UNIT_NAME.to_string()];
    call_unit_method(conn, "DisableUnitFiles", &(&names, false)).await?;
    daemon_reload(conn).await?;
    call_unit_method(conn, "StopUnit", &(UNIT_NAME, "replace")).await?;
    Ok(())
}

/// Public API used by the settings toggle.
pub async fn set_autostart(conn: &Connection, want: bool, exe: &str) -> Result<String, String> {
    if want {
        match enable_and_start(conn, exe).await {
            Ok(()) => Ok("systemd user service enabled".to_string()),
            Err(e) => {
                log_warn!("autostart: systemd path failed ({e}); falling back to XDG autostart");
                xdg_fallback_set(want, exe)?;
                Ok("XDG autostart enabled (systemd unavailable)".to_string())
            }
        }
    } else {
        let mut msg = String::new();
        match disable_and_stop(conn).await {
            Ok(()) => msg.push_str("systemd user service disabled"),
            Err(e) => {
                log_warn!("autostart: systemd disable failed ({e})");
                msg.push_str("systemd disable failed");
            }
        }
        xdg_fallback_set(false, exe)?;
        Ok(msg)
    }
}

fn xdg_fallback_set(want: bool, exe: &str) -> Result<(), String> {
    let path = xdg_autostart_path().ok_or("no home directory")?;
    if want {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, desktop_file_content(exe)).map_err(|e| e.to_string())?;
    } else if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    Ok(())
}

/// Unit status for the diagnostics panel.
pub async fn unit_status(conn: &Connection) -> String {
    unit_status_for(conn, UNIT_NAME).await
}

pub async fn unit_status_for(conn: &Connection, unit: &str) -> String {
    let reply = match call_unit_method(conn, "GetUnit", &(unit,)).await {
        Ok(r) => r,
        Err(_) => return "systemd user manager unreachable".to_string(),
    };
    let unit_path: zbus::zvariant::OwnedObjectPath = match reply.body().deserialize().await {
        Ok(p) => p,
        Err(_) => return "unit not loaded".to_string(),
    };
    if unit_path.as_str() == "/" {
        return "not loaded".to_string();
    }
    match conn
        .call_method(
            Some(user_manager().unwrap()),
            unit_path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", "ActiveState"),
        )
        .await
    {
        Ok(r) => r
            .body()
            .deserialize::<zbus::zvariant::Value>()
            .await
            .ok()
            .and_then(|v| crate::zvalue::as_string(&v))
            .unwrap_or_else(|| "unknown".to_string()),
        Err(_) => "unknown".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_content() {
        let c = unit_file_content("/usr/bin/bluecall");
        assert!(c.contains("ExecStart=/usr/bin/bluecall"));
        assert!(c.contains("User=%U"));
        assert!(c.contains("WantedBy=graphical-session.target"));
        assert!(!c.contains("{exe}"));
    }

    #[test]
    fn desktop_content() {
        let c = desktop_file_content("~/.local/bin/bluecall");
        assert!(c.contains("Exec=~/.local/bin/bluecall"));
        assert!(c.contains("X-GNOME-Autostart-enabled=true"));
    }
}
