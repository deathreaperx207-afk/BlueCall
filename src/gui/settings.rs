//! Minimal settings window — status, phone, pill/notification/position/autostart
//! toggles and a diagnostics pane. No accounts, no telemetry, no history.

use crate::config::{Config, PillPosition};
use crate::events::{Command, LinkStatus};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{ComboBoxText, Label, Switch, TextView};
use std::sync::{Arc, Mutex};

type DiagTx = tokio::sync::mpsc::UnboundedSender<String>;
type DiagRunner = Box<dyn Fn(DiagTx) + Send>;

pub struct SettingsWindow {
    window: gtk4::Window,
    status_label: Label,
    phone_label: Label,
    pill_switch: Switch,
    notif_switch: Switch,
    position_combo: ComboBoxText,
    autostart_switch: Switch,
    diag_view: TextView,
    config: Arc<Mutex<Config>>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
}

pub fn push_config(
    config: &Arc<Mutex<Config>>,
    cmd_tx: &tokio::sync::mpsc::UnboundedSender<Command>,
    mutate: impl FnOnce(&mut Config),
) {
    let snapshot = {
        let mut guard = config.lock().expect("cfg lock");
        mutate(&mut guard);
        guard.clone()
    };
    let _ = cmd_tx.send(Command::SetConfig(Box::new(snapshot)));
}

impl SettingsWindow {
    pub fn new(
        config: Arc<Mutex<Config>>,
        cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
    ) -> Self {
        let window = gtk4::Window::new();
        window.set_title(Some("BlueCall settings"));
        window.set_default_size(470, 520);
        window.set_resizable(false);
        window.add_css_class("settings-window");

        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        root.set_margin_top(16);
        root.set_margin_bottom(16);
        root.set_margin_start(16);
        root.set_margin_end(16);

        // Header
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let icon = gtk4::Image::from_icon_name("bluecall");
        icon.set_pixel_size(36);
        let title = Label::builder()
            .css_classes(["settings-title"])
            .label("BlueCall")
            .build();
        title.set_halign(gtk4::Align::Start);
        let subtitle = Label::builder()
            .css_classes(["status-line"])
            .label("Bluetooth calls from your Android phone, on your KDE desktop")
            .wrap(true)
            .build();
        subtitle.set_halign(gtk4::Align::Start);
        let title_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        title_col.append(&title);
        title_col.append(&subtitle);
        header.append(&icon);
        header.append(&title_col);
        root.append(&header);

        // Status card
        let status_card = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        status_card.add_css_class("pill");
        let status_label = Label::builder()
            .css_classes(["status-line"])
            .label("Starting…")
            .build();
        status_label.set_halign(gtk4::Align::Start);
        status_label.set_wrap(true);
        let phone_label = Label::builder()
            .css_classes(["status-line"])
            .label("No phone")
            .build();
        phone_label.set_halign(gtk4::Align::Start);
        status_card.append(&status_label);
        status_card.append(&phone_label);
        root.append(&status_card);

        // Toggles
        let rows = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        let cfg_now = config.lock().expect("cfg lock").clone();

        let (pill_switch, pill_row) = toggle_row(
            "Floating call pill",
            "Dynamic-Island-style overlay at the top of the screen",
            cfg_now.pill_enabled,
        );
        let (notif_switch, notif_row) = toggle_row(
            "Desktop notifications",
            "Fallback notification with Answer / Decline actions",
            cfg_now.notifications_enabled,
        );
        let (autostart_switch, autostart_row) = toggle_row(
            "Start automatically at login",
            "Runs quietly in the background (systemd user service)",
            cfg_now.autostart,
        );
        rows.append(&pill_row);
        rows.append(&notif_row);
        rows.append(&autostart_row);

        // Position
        let pos_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
        let pos_label = Label::builder().label("Overlay position").build();
        pos_label.set_halign(gtk4::Align::Start);
        pos_label.set_hexpand(true);
        let position_combo = ComboBoxText::new();
        position_combo.append_text("Top center");
        position_combo.append_text("Top right");
        position_combo.set_active(Some(match cfg_now.position {
            PillPosition::TopCenter => 0,
            PillPosition::TopRight => 1,
        }));
        pos_row.append(&pos_label);
        pos_row.append(&position_combo);
        rows.append(&pos_row);
        root.append(&rows);

        // Diagnostics
        let diag_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        let diag_header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let diag_label = Label::builder()
            .label("Diagnostics")
            .css_classes(["settings-title"])
            .build();
        diag_label.set_halign(gtk4::Align::Start);
        diag_label.set_hexpand(true);
        let refresh_btn = gtk4::Button::builder().label("Run checks").build();
        diag_header.append(&diag_label);
        diag_header.append(&refresh_btn);
        let diag_view = TextView::new();
        diag_view.set_editable(false);
        diag_view.set_cursor_visible(false);
        diag_view.add_css_class("diag-text");
        diag_view
            .buffer()
            .set_text("Press “Run checks” to analyze this system.");
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&diag_view)
            .min_content_height(170)
            .hexpand(true)
            .build();
        diag_box.append(&diag_header);
        diag_box.append(&scroll);
        root.append(&diag_box);

        window.set_child(Some(&root));

        let win = Self {
            window,
            status_label,
            phone_label,
            pill_switch,
            notif_switch,
            position_combo,
            autostart_switch,
            diag_view,
            config,
            cmd_tx,
        };

        win.wire_toggles();
        win.wire_position();
        win.wire_diag(refresh_btn);
        win
    }

    fn wire_toggles(&self) {
        let config = self.config.clone();
        let tx = self.cmd_tx.clone();
        self.pill_switch.connect_state_set(move |_, state| {
            push_config(&config, &tx, |c| c.pill_enabled = state);
            glib::Propagation::Proceed
        });
        let config = self.config.clone();
        let tx = self.cmd_tx.clone();
        self.notif_switch.connect_state_set(move |_, state| {
            push_config(&config, &tx, |c| c.notifications_enabled = state);
            glib::Propagation::Proceed
        });
        let config = self.config.clone();
        let tx = self.cmd_tx.clone();
        self.autostart_switch.connect_state_set(move |_, state| {
            push_config(&config, &tx, |c| c.autostart = state);
            glib::Propagation::Proceed
        });
    }

    fn wire_position(&self) {
        let config = self.config.clone();
        let tx = self.cmd_tx.clone();
        self.position_combo.connect_changed(move |combo| {
            let pos = match combo.active() {
                Some(1) => PillPosition::TopRight,
                _ => PillPosition::TopCenter,
            };
            push_config(&config, &tx, |c| c.position = pos);
        });
    }

    fn wire_diag(&self, refresh_btn: gtk4::Button) {
        let view = self.diag_view.clone();
        // Store the runner on the button via a closure set from gui::run.
        // We stash a channel-based runner in a cell accessible from run().
        let cell: Arc<Mutex<Option<DiagRunner>>> = Arc::new(Mutex::new(None));
        let _ = DIAG_RUNNER.set(cell.clone());
        refresh_btn.connect_clicked(move |_| {
            view.buffer().set_text("Running checks…");
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let view2 = view.clone();
            {
                let guard = cell.lock().expect("diag cell");
                if let Some(run) = guard.as_ref() {
                    run(tx);
                }
            }
            glib::spawn_future_local(async move {
                while let Some(report) = rx.recv().await {
                    view2.buffer().set_text(&report);
                }
            });
        });
    }

    pub fn set_diag_runner(&self, runner: DiagRunner) {
        if let Some(cell) = DIAG_RUNNER.get() {
            *cell.lock().expect("diag cell") = Some(runner);
        }
    }

    pub fn update_status(&self, status: &LinkStatus) {
        self.status_label.set_text(&status.summary());
        self.phone_label.set_text(&match &status.phone {
            Some(p) => format!("Phone: {}", p.display_name),
            None => "No paired phone found".to_string(),
        });
    }

    pub fn apply_config(&self, cfg: &Config) {
        // Avoid feedback loops: only move switches the user did not touch.
        if self.pill_switch.state() != cfg.pill_enabled {
            self.pill_switch.set_state(cfg.pill_enabled);
        }
        if self.notif_switch.state() != cfg.notifications_enabled {
            self.notif_switch.set_state(cfg.notifications_enabled);
        }
        if self.autostart_switch.state() != cfg.autostart {
            self.autostart_switch.set_state(cfg.autostart);
        }
        let want = match cfg.position {
            PillPosition::TopCenter => 0,
            PillPosition::TopRight => 1,
        };
        if self.position_combo.active() != Some(want) {
            self.position_combo.set_active(Some(want));
        }
    }

    pub fn show(&self) {
        self.window.present();
    }

    /// Test hook: is the window visible?
    #[cfg(test)]
    pub fn is_visible_for_test(&self) -> bool {
        self.window.is_visible()
    }
}

static DIAG_RUNNER: std::sync::OnceLock<Arc<Mutex<Option<DiagRunner>>>> =
    std::sync::OnceLock::new();

fn toggle_row(title: &str, subtitle: &str, initial: bool) -> (Switch, gtk4::Box) {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    let t = Label::builder().label(title).build();
    t.set_halign(gtk4::Align::Start);
    t.set_hexpand(true);
    let s = Label::builder()
        .label(subtitle)
        .css_classes(["status-line"])
        .wrap(true)
        .build();
    s.set_halign(gtk4::Align::Start);
    s.set_hexpand(true);
    col.append(&t);
    col.append(&s);
    let sw = Switch::new();
    sw.set_active(initial);
    sw.set_valign(gtk4::Align::Center);
    row.append(&col);
    row.append(&sw);
    (sw, row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_config_mutates_shared_state() {
        let cfg = Arc::new(Mutex::new(Config::default()));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        push_config(&cfg, &tx, |c| c.notifications_enabled = false);
        assert!(!cfg.lock().unwrap().notifications_enabled);
        let sent = rx.try_recv().expect("command sent");
        match sent {
            Command::SetConfig(c) => assert!(!c.notifications_enabled),
            _ => panic!("wrong command"),
        }
    }
}
