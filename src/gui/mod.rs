//! GUI glue: GTK main loop, event dispatch, settings window lifecycle.

pub mod layershell;
pub mod pill;
pub mod settings;

use crate::config::Config;
use crate::events::{AppEvent, Command};
use gtk4::glib;
use std::sync::{Arc, Mutex};

/// Tokio runtime handle for async work spawned from the GTK thread.
static RT_HANDLE: std::sync::OnceLock<tokio::runtime::Handle> = std::sync::OnceLock::new();

pub fn set_runtime_handle(h: tokio::runtime::Handle) {
    let _ = RT_HANDLE.set(h);
}

fn runtime_handle() -> Option<tokio::runtime::Handle> {
    RT_HANDLE.get().cloned()
}

pub fn load_css() {
    let provider = gtk4::CssProvider::new();
    provider.load_from_data(pill::PILL_CSS);
    if let Some(display) = gtk4::gdk::Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

#[cfg(all(test, feature = "gui"))]
mod ui_tests {
    use super::{pill, settings};
    use crate::config::Config;
    use crate::state::{CallerInfo, UiDirective};

    use gtk4::glib;
    use std::sync::{Arc, Mutex};

    /// Smoke test: construct both windows under a real display (Xvfb in CI)
    /// and drive them through the incoming → active → ended → hidden cycle.
    #[test]
    fn pill_and_settings_construction() {
        if std::env::var("BLUECALL_UI_TEST").is_err() {
            eprintln!("SKIP: set BLUECALL_UI_TEST=1 (needs a display)");
            return;
        }
        gtk4::init().expect("gtk init");
        let config = Arc::new(Mutex::new(Config::default()));
        let (cmd_tx, _cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        #[allow(clippy::arc_with_non_send_sync)]
        let pill = Arc::new(pill::PillWindow::new(&Config::default(), cmd_tx.clone()));
        #[allow(clippy::arc_with_non_send_sync)]
        let settings = Arc::new(settings::SettingsWindow::new(
            config.clone(),
            cmd_tx.clone(),
        ));

        let caller = CallerInfo::empty()
            .with_name(Some("Test Caller".into()))
            .with_number(Some("+15550000000".into()));
        pill.apply(UiDirective::ShowIncoming {
            call_path: "/c".into(),
            caller: caller.clone(),
            waiting: false,
        });
        assert!(pill.is_visible_for_test());

        pill.apply(UiDirective::ShowActive {
            call_path: "/c".into(),
            caller: caller.clone(),
        });
        assert!(pill.is_visible_for_test());

        pill.apply(UiDirective::ShowEnded {
            call_path: "/c".into(),
            caller,
        });
        assert!(pill.is_visible_for_test());

        pill.apply(UiDirective::Hide);
        // The hide is animated; run a nested main loop until it completes.
        let loop_ = glib::MainLoop::new(None, false);
        {
            let pill = pill.clone();
            let loop_ = loop_.clone();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
                if !pill.is_visible_for_test() || std::time::Instant::now() > deadline {
                    loop_.quit();
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
        loop_.run();
        assert!(!pill.is_visible_for_test());

        settings.apply_config(&Config::default());
        settings.show();
        assert!(settings.is_visible_for_test());
    }
}

/// Run the GTK UI until Quit. Blocks the calling thread.
pub fn run(
    config: Arc<Mutex<Config>>,
    app_rx: async_channel::Receiver<AppEvent>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
    show_settings: bool,
) {
    load_css();
    gtk4::Window::set_default_icon_name("bluecall");

    // GTK widgets are main-thread-only; Arc is used for shared ownership
    // between GLib closures on that single thread.
    #[allow(clippy::arc_with_non_send_sync)]
    let pill = Arc::new(pill::PillWindow::new(
        &config.lock().expect("cfg lock").clone(),
        cmd_tx.clone(),
    ));
    #[allow(clippy::arc_with_non_send_sync)]
    let settings = Arc::new(settings::SettingsWindow::new(
        config.clone(),
        cmd_tx.clone(),
    ));
    if show_settings {
        settings.show();
    }

    let loop_ = glib::MainLoop::new(None, false);

    // Core → UI event pump (async channel consumed on the GLib main loop).
    {
        let quit_loop = loop_.clone();
        let pill = pill.clone();
        let settings = settings.clone();
        glib::spawn_future_local(async move {
            while let Ok(ev) = app_rx.recv().await {
                match ev {
                    AppEvent::Pill(directive) => {
                        pill.apply(directive);
                    }
                    AppEvent::Status(status) => {
                        settings.update_status(&status);
                    }
                    AppEvent::Mute(state) => {
                        pill.set_mute_visual(state);
                    }
                    AppEvent::Config(cfg) => {
                        pill.reposition(&cfg);
                        settings.apply_config(&cfg);
                        if !cfg.pill_enabled {
                            pill.apply(crate::state::UiDirective::Hide);
                        }
                    }
                    AppEvent::OpenSettings => {
                        settings.show();
                    }
                    AppEvent::Quit => {
                        quit_loop.quit();
                        break;
                    }
                }
            }
        });
    }

    // The settings window itself may request diagnostics; give it a helper.
    settings.set_diag_runner(Box::new(|tx| {
        if let Some(handle) = runtime_handle() {
            handle.spawn(async move {
                let checks = crate::diag::run_checks().await;
                let report = crate::diag::report(&checks);
                let _ = tx.send(report);
            });
        } else {
            let _ = tx.send("diagnostics unavailable (no runtime)".to_string());
        }
    }));

    loop_.run();
}
