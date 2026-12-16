//! Re-export the I/O and domain layers from the preserved Rust implementation.
//!
//! Keeping the original modules as the source of these paths avoids a second,
//! divergent implementation of Bluetooth, HFP, PipeWire, PBAP or call state.
//! GTK-owned shell/UI modules are deliberately not linked into this crate.

#[path = "../../../reference/gtk4-rust/src/audio/mod.rs"]
pub mod audio;
#[path = "../../../reference/gtk4-rust/src/bluetooth/mod.rs"]
pub mod bluetooth;
#[path = "../../../reference/gtk4-rust/src/bus.rs"]
pub mod bus;
#[path = "../../../reference/gtk4-rust/src/config.rs"]
pub mod config;
#[path = "../../../reference/gtk4-rust/src/control.rs"]
pub mod control;
#[path = "../../../reference/gtk4-rust/src/contacts/mod.rs"]
pub mod contacts;
#[path = "../../../reference/gtk4-rust/src/control.rs"]
pub mod control;
#[path = "../../../reference/gtk4-rust/src/core/mod.rs"]
pub mod core;
#[path = "../../../reference/gtk4-rust/src/error.rs"]
pub mod error;
#[path = "../../../reference/gtk4-rust/src/notifications.rs"]
pub mod notifications;
#[path = "../../../reference/gtk4-rust/src/pbap/mod.rs"]
pub mod pbap;
#[path = "../../../reference/gtk4-rust/src/portal.rs"]
pub mod portal;
#[path = "../../../reference/gtk4-rust/src/power.rs"]
pub mod power;
#[path = "../../../reference/gtk4-rust/src/recents/mod.rs"]
pub mod recents;
#[path = "../../../reference/gtk4-rust/src/telephony/mod.rs"]
pub mod telephony;
#[path = "../../../reference/gtk4-rust/src/logging.rs"]
pub mod logging;

pub mod autostart;
pub mod ffi;
pub mod runtime;
