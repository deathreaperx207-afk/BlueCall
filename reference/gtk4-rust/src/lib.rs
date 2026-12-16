//! BlueCall — Bluetooth phone call companion for Fedora KDE.
//!
//! The crate is split into a pure, I/O-free core (state machine, models,
//! parsers), service actors that talk to BlueZ / PipeWire / obexd over D-Bus,
//! and a GTK4 user interface. See `docs/ARCHITECTURE.md` for the full picture.

pub mod app;
pub mod audio;
pub mod autostart;
pub mod bluetooth;
pub mod bus;
pub mod cli;
pub mod config;
pub mod contacts;
pub mod control;
pub mod core;
pub mod diagnostics;
pub mod error;
pub mod logging;
pub mod notifications;
pub mod pbap;
pub mod portal;
pub mod power;
pub mod recents;
pub mod telephony;
pub mod tray;
pub mod ui;

#[cfg(any(feature = "sim", test))]
pub mod sim;
