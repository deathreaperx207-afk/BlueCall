//! Diagnostics: `bluecall --diagnose` explains exactly which prerequisite is
//! missing and how to fix it. Checks are data-driven so the report can be
//! unit tested with a fake prober.

use crate::telephony::probe as telephony_probe;
use zbus::Connection;

#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
    pub fix: Option<String>,
}

impl Check {
    fn line(&self) -> String {
        let mark = if self.ok { "✓" } else { "✗" };
        let mut s = format!("{mark} {}: {}", self.name, self.detail);
        if !self.ok {
            if let Some(fix) = &self.fix {
                s.push_str(&format!("\n    fix: {fix}"));
            }
        }
        s
    }
}

pub fn report(checks: &[Check]) -> String {
    let failed = checks.iter().filter(|c| !c.ok).count();
    let mut out = String::new();
    out.push_str("BlueCall diagnostics\n====================\n");
    for c in checks {
        out.push_str(&c.line());
        out.push('\n');
    }
    out.push_str(&format!(
        "\n{} of {} checks passed\n",
        checks.len() - failed,
        checks.len()
    ));
    out
}

pub const WIREPLUMBER_HFP_SNIPPET: &str = "\
# ~/.config/wireplumber/wireplumber.conf.d/51-bluecall-hfp.conf
monitor.bluez.properties = {
  bluez5.roles = [ a2dp_sink a2dp_source hfp_hf ]
  bluez5.enable-msbc = true
}
# then: systemctl --user restart wireplumber
";

pub async fn run_checks() -> Vec<Check> {
    let mut checks = Vec::new();

    // 1. Not root
    let uid = libc_getuid();
    checks.push(Check {
        name: "user",
        ok: uid != 0,
        detail: if uid == 0 {
            "running as root — BlueCall must run as the desktop user".into()
        } else {
            format!("running as uid {uid} (normal user) ✓")
        },
        fix: Some("run as your regular desktop user, never with sudo".into()),
    });

    // 2. Session bus
    let conn = match Connection::session().await {
        Ok(c) => {
            checks.push(Check {
                name: "D-Bus session bus",
                ok: true,
                detail: "connected".into(),
                fix: None,
            });
            Some(c)
        }
        Err(e) => {
            checks.push(Check {
                name: "D-Bus session bus",
                ok: false,
                detail: format!("unreachable: {e}"),
                fix: Some(
                    "run inside a graphical session (DBUS_SESSION_BUS_ADDRESS must be set)".into(),
                ),
            });
            None
        }
    };

    let Some(conn) = conn else { return checks };

    // System bus + BlueZ (org.bluez lives on the SYSTEM bus).
    let sys_conn = match Connection::system().await {
        Ok(c) => {
            checks.push(Check {
                name: "D-Bus system bus",
                ok: true,
                detail: "connected".into(),
                fix: None,
            });
            Some(c)
        }
        Err(e) => {
            checks.push(Check {
                name: "D-Bus system bus",
                ok: false,
                detail: format!("unreachable: {e}"),
                fix: Some("run inside your desktop session (XDG_RUNTIME_DIR set)".into()),
            });
            None
        }
    };

    let bluez_present = match &sys_conn {
        Some(sys) => crate::telephony::get_name_owner(sys, crate::BLUEZ_BUS)
            .await
            .is_some(),
        None => false,
    };
    checks.push(Check {
        name: "BlueZ (org.bluez)",
        ok: bluez_present,
        detail: if bluez_present {
            "running".into()
        } else {
            "org.bluez not on the system bus".into()
        },
        fix: if bluez_present {
            None
        } else {
            Some("sudo dnf install bluez && sudo systemctl enable --now bluetooth".into())
        },
    });

    let bluez_snap = match &sys_conn {
        Some(sys) => crate::bluez::snapshot_now(sys).await,
        None => Default::default(),
    };
    checks.push(Check {
        name: "Bluetooth adapter",
        ok: bluez_snap.adapter_present,
        detail: if bluez_snap.adapter_present {
            "adapter present".into()
        } else {
            "no adapter (bluetooth off or no dongle)".into()
        },
        fix: Some("turn Bluetooth on in KDE System Settings, or plug a USB adapter".into()),
    });

    let hfp_phones: Vec<String> = bluez_snap
        .phones
        .values()
        .map(|p| p.display_name.clone())
        .collect();
    checks.push(Check {
        name: "Paired Hands-Free phones",
        ok: !hfp_phones.is_empty(),
        detail: if hfp_phones.is_empty() {
            "none found".into()
        } else {
            format!(
                "{} ({})",
                hfp_phones.len(),
                hfp_phones.join(", ")
            )
        },
        fix: Some("pair your Android phone in KDE System Settings → Bluetooth and enable 'Calls' for the device".into()),
    });

    // 4. PipeWire / WirePlumber services
    let pw_up = crate::telephony::get_name_owner(&conn, crate::PW_BUS)
        .await
        .is_some();
    checks.push(Check {
        name: "PipeWire (org.pipewire)",
        ok: pw_up,
        detail: if pw_up {
            "running".into()
        } else {
            "not on the session bus".into()
        },
        fix: Some("systemctl --user enable --now pipewire pipewire-pulse".into()),
    });

    for unit in ["pipewire.service", "wireplumber.service"] {
        let state = crate::systemd::unit_status_for(&conn, unit).await;
        checks.push(Check {
            name: unit,
            ok: state == "active" || state == "activating",
            detail: state,
            fix: Some(format!("systemctl --user status {unit}")),
        });
    }
    checks.push(Check {
        name: "bluetooth.service (system)",
        ok: bluez_present,
        detail: if bluez_present {
            "active (org.bluez on the bus)".into()
        } else {
            "not running".into()
        },
        fix: Some("sudo systemctl enable --now bluetooth".into()),
    });

    // 5. PipeWire Telephony API
    let info = telephony_probe(&conn).await;
    checks.push(Check {
        name: "PipeWire Telephony API (org.pipewire.Telephony)",
        ok: info.available,
        detail: if info.available {
            format!(
                "available{}",
                info.codecs
                    .iter()
                    .fold(String::new(), |acc, c| acc + ", " + c)
            )
        } else {
            "service not exported — PipeWire's native Bluetooth backend is not loaded".into()
        },
        fix: Some(WIREPLUMBER_HFP_SNIPPET.into()),
    });
    if info.available {
        let role_ok = info.hfp_role_enabled.unwrap_or(false);
        checks.push(Check {
            name: "HFP hands-free role (hfp_hf)",
            ok: role_ok,
            detail: match info.hfp_role_enabled {
                Some(true) => "enabled — this laptop can act as the hands-free headset".into(),
                Some(false) => "Manager reports HasHfp=false".into(),
                None => "Manager properties unreadable (older PipeWire)".into(),
            },
            fix: Some(WIREPLUMBER_HFP_SNIPPET.into()),
        });
    }

    // 6. Audio graph visible over D-Bus
    let snap = crate::pipewire_audio::full_snapshot(&conn).await;
    checks.push(Check {
        name: "PipeWire D-Bus audio graph",
        ok: pw_up && !snap.nodes.is_empty(),
        detail: format!(
            "{} devices, {} nodes visible",
            snap.devices.len(),
            snap.nodes.len()
        ),
        fix: Some("ensure PipeWire is running (needed for mic mute)".into()),
    });

    // 7. Wayland layer-shell (best effort)
    #[cfg(feature = "gui")]
    {
        match crate::gui::layershell::probe() {
            Ok(_) => checks.push(Check {
                name: "KWin layer-shell overlay",
                ok: true,
                detail: "libgtk4-layer-shell loadable — floating pill can attach to the top layer"
                    .into(),
                fix: None,
            }),
            Err(e) => checks.push(Check {
                name: "KWin layer-shell overlay",
                ok: false,
                detail: format!("{e} — pill will fall back to desktop notifications"),
                fix: Some("sudo dnf install gtk4-layer-shell".into()),
            }),
        }
    }

    checks
}

fn libc_getuid() -> u32 {
    // Avoid a libc dependency: read from /proc or use std.
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(first) = rest.split_whitespace().next() {
                    if let Ok(v) = first.parse::<u32>() {
                        return v;
                    }
                }
            }
        }
    }
    1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_shows_fixes_and_counts() {
        let checks = vec![
            Check {
                name: "one",
                ok: true,
                detail: "fine".into(),
                fix: None,
            },
            Check {
                name: "two",
                ok: false,
                detail: "broken".into(),
                fix: Some("do X".into()),
            },
        ];
        let r = report(&checks);
        assert!(r.contains("✓ one: fine"));
        assert!(r.contains("✗ two: broken"));
        assert!(r.contains("fix: do X"));
        assert!(r.contains("1 of 2 checks passed"));
    }
}
