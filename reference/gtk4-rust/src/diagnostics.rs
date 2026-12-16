//! Diagnostics: a live check of everything BlueCall depends on, and a
//! state-derived summary for the settings screen.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Serialize;

use crate::core::state::AppState;

/// Outcome of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Info,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warning",
            Status::Fail => "problem",
            Status::Info => "info",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub checks: Vec<Check>,
}

impl Report {
    fn add(&mut self, name: &str, status: Status, detail: impl Into<String>) {
        self.checks.push(Check {
            name: name.to_string(),
            status,
            detail: detail.into(),
        });
    }

    /// Plain-text rendering.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for check in &self.checks {
            let _ = writeln!(
                out,
                "[{:<7}] {:<28} {}",
                check.status.label(),
                check.name,
                check.detail
            );
        }
        out
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Checks whether the floating controller can be shown in this session.
///
/// Opens the display, so it must run on the main thread.
pub fn overlay_check() -> (Status, String) {
    use gtk::prelude::*;
    if env("WAYLAND_DISPLAY").is_none() && env("DISPLAY").is_none() {
        return (
            Status::Fail,
            "no graphical session (neither WAYLAND_DISPLAY nor DISPLAY is set)".to_string(),
        );
    }
    if gtk::init().is_err() {
        return (Status::Fail, "the display cannot be opened".to_string());
    }
    let Some(display) = gtk::gdk::Display::default() else {
        return (Status::Fail, "the display cannot be opened".to_string());
    };
    let wayland = display.backend().is_wayland();
    let monitors = crate::ui::workarea::describe(&display.monitors(), !wayland);
    if wayland {
        if gtk4_layer_shell::is_supported() {
            (
                Status::Ok,
                format!(
                    "Wayland layer-shell, protocol version {}; the compositor keeps the \
                     controller clear of panels ({monitors})",
                    gtk4_layer_shell::protocol_version()
                ),
            )
        } else {
            (
                Status::Warn,
                "this Wayland compositor does not offer zwlr_layer_shell_v1; incoming calls are \
                 shown as notifications instead of the floating controller"
                    .to_string(),
            )
        }
    } else {
        (
            Status::Ok,
            format!("X11 always-on-top window at the corner of the work area ({monitors})"),
        )
    }
}

/// Collects a live report. `audio` is the latest audio status, if the audio
/// thread could be started; `overlay` is the result of [`overlay_check`].
pub async fn collect(
    audio: Option<crate::core::model::AudioStatus>,
    overlay: (Status, String),
) -> Report {
    let mut report = Report::default();

    // --- session
    let session_type = env("XDG_SESSION_TYPE").unwrap_or_else(|| "unknown".to_string());
    let desktop = env("XDG_CURRENT_DESKTOP").unwrap_or_else(|| "unknown".to_string());
    report.add(
        "Session",
        Status::Info,
        format!(
            "{session_type}, desktop {desktop}, DISPLAY={}, WAYLAND_DISPLAY={}",
            env("DISPLAY").unwrap_or_else(|| "-".into()),
            env("WAYLAND_DISPLAY").unwrap_or_else(|| "-".into())
        ),
    );
    let (status, detail) = overlay;
    report.add("Floating controller", status, detail);

    // --- Bluetooth
    let timeout = Duration::from_secs(5);
    let system_conn = crate::bus::connect_system(timeout).await.ok();
    let session_conn = crate::bus::connect_session(timeout).await.ok();

    let mut phone_address: Option<String> = None;
    match system_conn {
        None => report.add(
            "Bluetooth adapter",
            Status::Fail,
            "the system bus is not available",
        ),
        Some(conn) => {
            let probe = crate::bluetooth::probe(&conn).await;
            if !probe.service_present {
                report.add("Bluetooth adapter", Status::Fail, probe.note);
            } else if probe.adapters.is_empty() {
                report.add(
                    "Bluetooth adapter",
                    Status::Fail,
                    "BlueZ is running but no adapter was found",
                );
            } else {
                let list: Vec<String> = probe
                    .adapters
                    .iter()
                    .map(|(path, address, powered)| {
                        format!(
                            "{address} ({path}, {})",
                            if *powered { "on" } else { "off" }
                        )
                    })
                    .collect();
                report.add("Bluetooth adapter", Status::Ok, list.join(", "));
            }
            let phones: Vec<String> = probe
                .devices
                .iter()
                .filter(|d| d.2 && d.6)
                .map(|d| {
                    phone_address.get_or_insert_with(|| d.0.clone());
                    format!(
                        "{} [{}] hfp={} pbap={} connected={}",
                        d.1, d.0, d.4, d.5, d.3
                    )
                })
                .collect();
            if phones.is_empty() {
                report.add(
                    "Paired phone",
                    Status::Warn,
                    "no paired device offers the Hands-Free Audio Gateway profile",
                );
            } else {
                report.add("Paired phone", Status::Ok, phones.join("; "));
            }
        }
    }

    // --- PipeWire / WirePlumber
    match &audio {
        Some(audio) if audio.connected => report.add(
            "PipeWire",
            Status::Ok,
            format!("{} {}", audio.server_name, audio.server_version),
        ),
        Some(_) => report.add("PipeWire", Status::Fail, "PipeWire is not running"),
        None => report.add("PipeWire", Status::Info, "not checked"),
    }
    let wireplumber = std::fs::read_dir("/proc")
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| std::fs::read_to_string(entry.path().join("comm")).ok())
                .any(|comm| comm.trim() == "wireplumber")
        })
        .unwrap_or(false);
    report.add(
        "WirePlumber",
        if wireplumber {
            Status::Ok
        } else {
            Status::Fail
        },
        if wireplumber {
            "running"
        } else {
            "no wireplumber process found"
        },
    );

    // --- Telephony
    match session_conn {
        None => report.add(
            "Telephony service",
            Status::Fail,
            "the session bus is not available",
        ),
        Some(conn) => {
            let probe = crate::telephony::probe(&conn).await;
            if !probe.service_present {
                report.add(
                    "Telephony service",
                    Status::Fail,
                    "org.pipewire.Telephony is not on the session bus (PipeWire's Bluetooth plugin with the native HFP backend is required)",
                );
            } else if !probe.api_ok {
                report.add("Telephony service", Status::Warn, probe.note);
            } else {
                report.add(
                    "Telephony service",
                    Status::Ok,
                    format!(
                        "{} audio gateway(s), {} call(s)",
                        probe.gateways.len(),
                        probe.calls
                    ),
                );
            }

            // --- PBAP
            let obex = zbus::fdo::DBusProxy::new(&conn)
                .await
                .ok()
                .map(|dbus| async move {
                    dbus.name_has_owner(
                        zbus::names::BusName::try_from("org.bluez.obex").expect("valid name"),
                    )
                    .await
                    .unwrap_or(false)
                });
            let obex = match obex {
                Some(future) => future.await,
                None => false,
            };
            report.add(
                "PBAP service",
                if obex { Status::Ok } else { Status::Warn },
                if obex {
                    "org.bluez.obex is available"
                } else {
                    "org.bluez.obex is not running (contacts and call history are unavailable)"
                },
            );
        }
    }
    report.add(
        "Contact permission",
        Status::Info,
        "not tested here; open the Contacts tab in BlueCall and accept the request on the phone",
    );

    // --- Audio routing
    if let (Some(audio), Some(address)) = (&audio, &phone_address) {
        if audio.connected {
            match &audio.hfp {
                Some(hfp) if hfp.address == *address && hfp.nodes_present() => report.add(
                    "Audio routing",
                    if hfp.uplink_linked && hfp.downlink_linked {
                        Status::Ok
                    } else {
                        Status::Warn
                    },
                    format!(
                        "uplink node {:?} (linked: {}), downlink node {:?} (linked: {})",
                        hfp.uplink_node, hfp.uplink_linked, hfp.downlink_node, hfp.downlink_linked
                    ),
                ),
                _ => report.add(
                    "Audio routing",
                    Status::Info,
                    "no HFP audio nodes for the phone right now (normal when no call is active)",
                ),
            }
        }
    }

    report
}

/// Runs the diagnostics tool: prints the report and returns the exit code.
pub fn run(json: bool) -> i32 {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("bluecall: cannot start the diagnostic runtime: {err}");
            return 1;
        }
    };
    let overlay = overlay_check();
    let audio = probe_audio();
    let report = runtime.block_on(collect(audio, overlay));
    if json {
        println!("{}", report.to_json());
    } else {
        println!("BlueCall diagnostics\n");
        print!("{}", report.to_text());
    }
    let failed = report.checks.iter().any(|c| c.status == Status::Fail);
    i32::from(failed)
}

/// Starts the audio thread briefly to learn whether PipeWire is reachable.
fn probe_audio() -> Option<crate::core::model::AudioStatus> {
    use crate::core::event::Event;
    let (tx, rx) = async_channel::unbounded();
    let handle = crate::audio::spawn(tx);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut status = None;
    while std::time::Instant::now() < deadline {
        match rx.recv_blocking() {
            Ok(Event::AudioStatusChanged(audio)) => {
                status = Some(audio);
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    drop(handle);
    status
}

/// A short status summary derived from the application state.
pub fn summary(state: &AppState) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "BlueCall {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "Status: {}", state.link_status().label());
    if let Some(phone) = state.selected_phone() {
        let _ = writeln!(
            out,
            "Phone: {} ({}) connected={} hfp={} pbap={}",
            phone.display_name(),
            phone.address,
            phone.connected,
            phone.has_hfp(),
            phone.has_pbap()
        );
    } else {
        let _ = writeln!(out, "Phone: none selected");
    }
    let _ = writeln!(
        out,
        "Telephony: available={} api_ok={} gateways={}",
        state.telephony_available,
        state.telephony_api_ok,
        state.gateways.len()
    );
    if !state.telephony_note.is_empty() {
        let _ = writeln!(out, "  note: {}", state.telephony_note);
    }
    let _ = writeln!(
        out,
        "PipeWire: connected={} {} {}",
        state.audio.connected, state.audio.server_name, state.audio.server_version
    );
    if let Some(hfp) = &state.audio.hfp {
        let _ = writeln!(
            out,
            "HFP audio: uplink={:?} linked={} downlink={:?} linked={} muted={}",
            hfp.uplink_node,
            hfp.uplink_linked,
            hfp.downlink_node,
            hfp.downlink_linked,
            hfp.uplink_muted
        );
    }
    let _ = writeln!(
        out,
        "Overlay: supported={} {}",
        state.overlay.supported, state.overlay.unsupported_reason
    );
    let _ = writeln!(
        out,
        "Contacts cached: {}",
        state
            .selected_contacts()
            .map(|c| c.store.len())
            .unwrap_or(0)
    );
    let _ = writeln!(
        out,
        "Call history cached: {}",
        state.selected_recents().map(|r| r.store.len()).unwrap_or(0)
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_render_as_text_and_json() {
        let mut report = Report::default();
        report.add("Bluetooth adapter", Status::Ok, "hci0");
        report.add("Telephony service", Status::Fail, "not running");
        let text = report.to_text();
        assert!(text.contains("[ok     ] Bluetooth adapter"));
        assert!(text.contains("[problem] Telephony service"));
        let json = report.to_json();
        assert!(json.contains("\"status\": \"fail\""));
        assert!(json.contains("Telephony service"));
    }

    #[test]
    fn state_summary_lists_the_essentials() {
        let mut state = AppState::default();
        state.overlay.supported = true;
        let text = summary(&state);
        assert!(text.contains("Status: Bluetooth unavailable"));
        assert!(text.contains("Phone: none selected"));
        assert!(text.contains("Overlay: supported=true"));
    }
}
