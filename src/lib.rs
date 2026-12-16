//! BlueCall — a tiny Bluetooth phone-call companion for Fedora KDE.
//!
//! Architecture overview (see docs/ARCHITECTURE.md for details):
//!
//! * `state`       — pure call-state machine and UI directives (fully unit tested)
//! * `config`      — minimal settings persisted to XDG config
//! * `telephony`   — client of the PipeWire native Telephony D-Bus API
//!                   (org.pipewire.Telephony: Manager / AudioGateway / Call objects)
//! * `bluez`       — org.bluez device/adapter monitoring (pairing & HFP capability)
//! * `pipewire_audio` — org.pipewire ObjectManager monitoring used for HFP mic mute
//! * `mute`        — pure mute-state controller (never mutes anything it is not sure about)
//! * `notify`      — org.freedesktop.Notifications fallback
//! * `tray`        — StatusNotifierItem + com.canonical.dbusmenu servers (zbus)
//! * `orchestrator`— glues everything together, event driven, no polling
//! * `gui`         — GTK4 floating pill + settings window (layer-shell on Wayland)
//! * `sim`         — development-only telephony simulator used by tests

#[macro_use]
pub mod logger; // first: its macros must be in scope for later modules
pub mod assets;
pub mod bluez;
pub mod config;
pub mod diag;
pub mod events;
pub mod mute;
pub mod notify;
pub mod orchestrator;
pub mod pipewire_audio;
pub mod sim;
pub mod state;
pub mod systemd;
pub mod telephony;
pub mod tray;
pub mod zvalue;

#[cfg(feature = "gui")]
pub mod gui;

use std::sync::atomic::{AtomicBool, Ordering};

/// Global log level toggle set once at startup.
static VERBOSE: AtomicBool = AtomicBool::new(false);
/// Set when the user explicitly quit (so the reconnect loop stops).
static QUITTING: AtomicBool = AtomicBool::new(false);

pub fn set_verbose(v: bool) {
    VERBOSE.store(v, Ordering::Relaxed);
}

pub fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

pub fn set_quitting() {
    QUITTING.store(true, Ordering::Relaxed);
}

pub fn is_quitting() -> bool {
    QUITTING.load(Ordering::Relaxed)
}

#[cfg(feature = "gui")]
pub fn gui_set_runtime_handle_if_gui(h: tokio::runtime::Handle) {
    gui::set_runtime_handle(h);
}

#[cfg(not(feature = "gui"))]
pub fn gui_set_runtime_handle_if_gui(_h: tokio::runtime::Handle) {}

/// App-wide well-known bits.
pub const APP_ID: &str = "org.bluecall";
pub const APP_NAME: &str = "BlueCall";
pub const TELEPHONY_BUS: &str = "org.pipewire.Telephony";
pub const TELEPHONY_PATH: &str = "/org/pipewire/Telephony";
pub const PW_BUS: &str = "org.pipewire";
pub const PW_PATH: &str = "/org/pipewire";
pub const BLUEZ_BUS: &str = "org.bluez";
pub const SNI_ITEM_PATH: &str = "/StatusNotifierItem";
pub const DBUSMENU_PATH: &str = "/MenuBar";
