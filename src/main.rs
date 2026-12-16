//! BlueCall entry point.
//!
//! Modes:
//! * default      — tray + floating pill, quiet background operation
//! * `--settings` — same, but opens the settings window at startup
//! * `--diagnose` — print prerequisite report and exit
//! * `--no-gui`   — tray + notifications only (headless)
//!
//! The D-Bus side runs on a small tokio runtime in a background thread; GTK
//! runs its own main loop. Events cross the boundary through a GLib channel.

use bluecall_lib::config::Config;
use bluecall_lib::events::{AppEvent, Command};
use bluecall_lib::{log_info, log_warn};
use std::sync::{Arc, Mutex};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_help() {
    println!(
        "BlueCall {VERSION} — receive and control Android phone calls over Bluetooth HFP

Usage:
  bluecall [options]

Options:
  --settings   open the settings window at startup
  --diagnose   run the prerequisite diagnostics and exit
  --no-gui     run headless (tray + notifications only)
  --version    print version
  --help       this help

Environment:
  BLUECALL_LOG=debug|trace  verbose logging (numbers redacted)
  BLUECALL_LOG=full         verbose logging including numbers (privacy!)
"
    );
}

/// Single-instance guard via a Unix socket in XDG_RUNTIME_DIR.
struct InstanceGuard {
    _listener: std::os::unix::net::UnixListener,
    path: std::path::PathBuf,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn acquire_instance_guard() -> Option<InstanceGuard> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let path = std::path::PathBuf::from(runtime).join("bluecall-single-instance.sock");
    match std::os::unix::net::UnixListener::bind(&path) {
        Ok(l) => Some(InstanceGuard { _listener: l, path }),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => None,
        Err(_) => None, // non-fatal: allow to run anyway
    }
}

fn main() {
    bluecall_lib::logger::init();
    let mut verbose = matches!(
        std::env::var("BLUECALL_LOG").as_deref(),
        Ok("debug") | Ok("trace") | Ok("full")
    );
    let mut show_settings = false;
    let mut no_gui = false;

    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--help" | "-h" => {
                print_help();
                return;
            }
            "--version" | "-V" => {
                println!("BlueCall {VERSION}");
                return;
            }
            "--diagnose" => {
                run_diagnose();
                return;
            }
            "--settings" => show_settings = true,
            "--no-gui" => no_gui = true,
            "--verbose" => verbose = true,
            other => {
                eprintln!("unknown option: {other}\n");
                print_help();
                std::process::exit(2);
            }
        }
    }
    bluecall_lib::set_verbose(verbose);

    let (config, warning) = Config::load();
    if let Some(w) = warning {
        log_warn!("{w}");
    }
    let config = Arc::new(Mutex::new(config));

    let guard = acquire_instance_guard();
    if guard.is_none() {
        log_warn!("another BlueCall instance is already running; exiting");
        return;
    }

    // Background runtime + connection loop.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    bluecall_lib::gui_set_runtime_handle_if_gui(rt.handle().clone());

    // async_channel bridge for core → UI events (works with or without GTK).
    let (app_tx, app_rx) = async_channel::unbounded::<AppEvent>();
    let sink: bluecall_lib::orchestrator::Sink = {
        let tx = app_tx.clone();
        Arc::new(move |ev| {
            let _ = tx.try_send(ev);
        })
    };

    let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel::<Command>();
    rt.spawn(async move {
        run_core_forever(sink, cmd_rx).await;
    });

    #[cfg(feature = "gui")]
    {
        if !no_gui {
            bluecall_lib::gui::run(config.clone(), app_rx, cmd_tx, show_settings);
            // GTK loop ended (user quit): stop the process.
            return;
        }
    }
    let _ = show_settings;
    let _ = app_rx; // no GUI consumer: close quietly
    let _ = cmd_tx;

    // Headless mode: park forever (core keeps running in the background).
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn run_diagnose() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("diagnostics runtime");
    let checks = rt.block_on(bluecall_lib::diag::run_checks());
    print!("{}", bluecall_lib::diag::report(&checks));
    if checks.iter().all(|c| c.ok) {
        std::process::exit(0);
    }
    std::process::exit(1);
}

/// Connect to the session bus, build the whole core, and keep retrying while
/// the session bus is unavailable (e.g. during login).
async fn run_core_forever(
    sink: bluecall_lib::orchestrator::Sink,
    cmd_rx: tokio::sync::mpsc::UnboundedReceiver<Command>,
) {
    let mut cmd_rx = Some(cmd_rx);
    loop {
        match bluecall_lib::orchestrator::start_core(sink.clone(), cmd_rx.take()).await {
            Ok(()) => {
                if bluecall_lib::is_quitting() {
                    log_info!("core stopped (quit)");
                    return;
                }
                log_warn!("core stopped unexpectedly; restarting in 5 s");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
            Err(e) => {
                log_warn!("D-Bus session unavailable ({e}); retrying in 5 s");
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        }
    }
}
