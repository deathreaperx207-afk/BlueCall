//! The Settings tab: phone selection, status, and the few preferences
//! BlueCall has.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;

use super::icons::{Icon, Rgba};
use super::overlay::Dispatch;
use super::widgets::{icon_button, label};
use crate::config::{
    MonitorChoice, NotificationMode, Position, ReducedMotion, Settings, MAX_MARGIN, MIN_MARGIN,
};
use crate::core::event::Event;
use crate::core::state::AppState;
use crate::core::time::Timestamp;

type Key = (u64, u64, u64, u64, u64);

fn row(title: &str, hint: Option<&str>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.add_css_class("settings-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    let title_label = label(title, "settings-label");
    title_label.set_xalign(0.0);
    title_label.set_wrap(true);
    text.append(&title_label);
    if let Some(hint) = hint {
        let hint_label = label(hint, "settings-value");
        hint_label.set_xalign(0.0);
        hint_label.set_wrap(true);
        hint_label.set_width_chars(12);
        hint_label.set_max_width_chars(28);
        text.append(&hint_label);
    }
    row.append(&text);
    row.append(control);
    row
}

/// A setting whose control can be wide: the control sits under the text.
fn stacked_row(title: &str, hint: Option<&str>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 8);
    row.add_css_class("settings-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let title_label = label(title, "settings-label");
    title_label.set_xalign(0.0);
    title_label.set_wrap(true);
    text.append(&title_label);
    if let Some(hint) = hint {
        let hint_label = label(hint, "settings-value");
        hint_label.set_xalign(0.0);
        hint_label.set_wrap(true);
        hint_label.set_width_chars(12);
        hint_label.set_max_width_chars(40);
        text.append(&hint_label);
    }
    row.append(&text);
    control.set_halign(gtk::Align::Start);
    row.append(control);
    row
}

fn section(title: &str) -> gtk::Label {
    let label = label(title, "section-title");
    label.set_xalign(0.0);
    label
}

fn toggle(active: bool) -> gtk::Switch {
    let switch = gtk::Switch::new();
    switch.add_css_class("blu");
    switch.set_active(active);
    switch.set_valign(gtk::Align::Center);
    switch
}

fn dropdown(options: &[&str], selected: u32) -> (gtk::DropDown, gtk::StringList) {
    let model = gtk::StringList::new(options);
    let dropdown = gtk::DropDown::new(Some(model.clone()), None::<&gtk::Expression>);
    // Long entries (a phone's name, a connector) are shortened instead of
    // widening the window.
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        if let Some(item) = object.downcast_ref::<gtk::ListItem>() {
            let text = gtk::Label::new(None);
            text.set_xalign(0.0);
            text.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.set_max_width_chars(30);
            item.set_child(Some(&text));
        }
    });
    factory.connect_bind(|_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let text = item.item().and_downcast::<gtk::StringObject>();
        if let (Some(text), Some(label)) = (text, item.child().and_downcast::<gtk::Label>()) {
            label.set_text(&text.string());
        }
    });
    dropdown.set_factory(Some(&factory));
    dropdown.add_css_class("blu");
    dropdown.set_selected(selected);
    dropdown.set_valign(gtk::Align::Center);
    (dropdown, model)
}

fn spin(min: i32, max: i32, value: i32) -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(f64::from(min), f64::from(max), 1.0);
    spin.add_css_class("blu");
    spin.set_value(f64::from(value));
    spin.set_valign(gtk::Align::Center);
    spin
}

/// Sends a settings change built from the last synced snapshot.
fn change(dispatch: &Dispatch, settings: &Rc<RefCell<Settings>>, edit: impl FnOnce(&mut Settings)) {
    let mut next = settings.borrow().clone();
    edit(&mut next);
    dispatch(Event::SettingsChanged(next));
}

pub struct SettingsView {
    root: gtk::ScrolledWindow,
    diagnostics: Rc<dyn Fn() -> String>,
    settings: Rc<RefCell<Settings>>,
    phone: gtk::DropDown,
    phone_model: gtk::StringList,
    /// Dropdown index → address (`None` is automatic).
    phones: Rc<RefCell<Vec<Option<String>>>>,
    monitor: gtk::DropDown,
    monitor_model: gtk::StringList,
    /// Dropdown index → connector name (index 0 is automatic).
    monitor_names: Rc<RefCell<Vec<String>>>,
    status_bluetooth: gtk::Label,
    status_hfp: gtk::Label,
    status_pbap: gtk::Label,
    status_telephony: gtk::Label,
    status_audio: gtk::Label,
    floating: gtk::Switch,
    notifications: gtk::DropDown,
    animations: gtk::Switch,
    reduced: gtk::DropDown,
    autostart: gtk::Switch,
    match_callers: gtk::Switch,
    routing: gtk::Switch,
    persist: gtk::Switch,
    outside: gtk::Switch,
    work_area: gtk::Switch,
    position: gtk::DropDown,
    margin_h: gtk::SpinButton,
    margin_v: gtk::SpinButton,
    panel: gtk::SpinButton,
    diagnostics_label: gtk::Label,
    rendered: RefCell<Option<Key>>,
}

impl SettingsView {
    pub fn new(dispatch: Dispatch, diagnostics: Rc<dyn Fn() -> String>) -> Self {
        let defaults = Settings::default();
        let root = gtk::ScrolledWindow::new();
        root.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        root.set_vexpand(true);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_child(Some(&list));

        // ---- phone
        list.append(&section("Phone"));
        let (phone, phone_model) = dropdown(&["Automatic"], 0);
        list.append(&stacked_row(
            "Android phone",
            Some("Used for calls, contacts and call history"),
            &phone,
        ));

        // ---- status
        list.append(&section("Status"));
        let status_bluetooth = label("", "settings-value");
        let status_hfp = label("", "settings-value");
        let status_pbap = label("", "settings-value");
        let status_telephony = label("", "settings-value");
        let status_audio = label("", "settings-value");
        for value in [
            &status_bluetooth,
            &status_hfp,
            &status_pbap,
            &status_telephony,
            &status_audio,
        ] {
            value.set_wrap(true);
            value.set_max_width_chars(26);
            value.set_xalign(1.0);
            value.set_justify(gtk::Justification::Right);
        }
        for (title, value) in [
            ("Bluetooth", &status_bluetooth),
            ("HFP", &status_hfp),
            ("PBAP", &status_pbap),
            ("Telephony", &status_telephony),
            ("Call audio", &status_audio),
        ] {
            list.append(&row(title, None, value));
        }

        // ---- floating controller
        list.append(&section("Floating call controller"));
        let floating = toggle(defaults.floating_enabled);
        list.append(&row(
            "Show for calls",
            Some("The pill appears for incoming and active calls"),
            &floating,
        ));
        let position_labels: Vec<&str> = Position::ALL.iter().map(|p| p.label()).collect();
        let (position, _) = dropdown(&position_labels, 0);
        list.append(&row("Position", None, &position));
        let (monitor, monitor_model) = dropdown(&["Automatic"], 0);
        list.append(&row("Monitor", None, &monitor));
        let margin_h = spin(MIN_MARGIN, MAX_MARGIN, defaults.margin_horizontal);
        list.append(&row(
            "Side margin",
            Some("Pixels from the screen edge"),
            &margin_h,
        ));
        let margin_v = spin(MIN_MARGIN, MAX_MARGIN, defaults.margin_vertical);
        list.append(&row(
            "Bottom margin",
            Some("Pixels above the panel or screen edge"),
            &margin_v,
        ));
        let work_area = toggle(defaults.respect_work_area);
        list.append(&row(
            "Keep clear of panels",
            Some("Stays inside the area that panels leave free"),
            &work_area,
        ));
        let panel = spin(0, 400, defaults.panel_offset);
        list.append(&row(
            "Panel height",
            Some("Only used when the desktop does not report its panels"),
            &panel,
        ));
        let outside = toggle(defaults.collapse_on_outside_click);
        list.append(&row(
            "Collapse when clicking outside",
            Some("Wayland only"),
            &outside,
        ));

        // ---- behaviour
        list.append(&section("Behaviour"));
        let (notifications, _) = dropdown(&["Never", "As a fallback", "Always"], 1);
        list.append(&row(
            "Incoming call notification",
            Some("Fallback: only when the floating controller cannot be shown"),
            &notifications,
        ));
        let animations = toggle(defaults.animations);
        list.append(&row("Animations", None, &animations));
        let (reduced, _) = dropdown(&["Follow desktop", "Always", "Never"], 0);
        list.append(&row("Reduced motion", None, &reduced));
        let autostart = toggle(defaults.start_on_login);
        list.append(&row("Start on login", None, &autostart));
        let match_callers = toggle(defaults.match_callers_to_contacts);
        list.append(&row(
            "Match callers to contacts",
            Some("Uses contacts already loaded in this session"),
            &match_callers,
        ));
        let routing = toggle(defaults.manage_audio_routing);
        list.append(&row(
            "Manage call audio links",
            Some("Creates the microphone and speaker links when the desktop has not"),
            &routing,
        ));

        // ---- phonebook
        list.append(&section("Phonebook"));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let refresh = gtk::Button::with_label("Refresh contacts");
        let clear = gtk::Button::with_label("Clear cache");
        for button in [&refresh, &clear] {
            button.set_has_frame(false);
            button.set_focus_on_click(false);
            button.set_cursor_from_name(Some("pointer"));
            button.add_css_class("blu");
            button.add_css_class("chip");
            buttons.append(button);
        }
        {
            let on_refresh = dispatch.clone();
            refresh
                .connect_clicked(move |_| on_refresh(Event::ContactsRequested { refresh: true }));
            let on_clear = dispatch.clone();
            clear.connect_clicked(move |_| on_clear(Event::ClearCacheRequested));
        }
        list.append(&stacked_row(
            "Contacts and call history",
            Some("Read from the phone over Bluetooth, never sent anywhere"),
            &buttons,
        ));
        let persist = toggle(defaults.persist_cache);
        list.append(&row(
            "Keep contacts between sessions",
            Some("Off: memory only. On: a private file only you can read"),
            &persist,
        ));

        // ---- diagnostics
        list.append(&section("Diagnostics"));
        let (run, _) = icon_button(Icon::Refresh, 18, &["round", "small"], Rgba::SECONDARY);
        run.set_tooltip_text(Some("Refresh diagnostics"));
        list.append(&row("Diagnostic information", None, &run));
        let diagnostics_label = label("", "diagnostic-text");
        diagnostics_label.set_selectable(true);
        diagnostics_label.set_xalign(0.0);
        diagnostics_label.set_wrap(true);
        diagnostics_label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        diagnostics_label.set_margin_start(20);
        diagnostics_label.set_margin_end(20);
        diagnostics_label.set_margin_bottom(12);
        list.append(&diagnostics_label);
        {
            let label = diagnostics_label.clone();
            let diagnostics = diagnostics.clone();
            run.connect_clicked(move |_| label.set_text(&diagnostics()));
        }

        list.append(&section("About"));
        let about = label(
            &format!(
                "BlueCall {}\nBluetooth calls on your desktop. No cloud, no companion app.",
                env!("CARGO_PKG_VERSION")
            ),
            "settings-value",
        );
        about.set_xalign(0.0);
        about.set_wrap(true);
        about.set_margin_start(20);
        about.set_margin_end(20);
        about.set_margin_bottom(16);
        list.append(&about);

        let view = Self {
            root,
            diagnostics,
            settings: Rc::new(RefCell::new(defaults)),
            phone,
            phone_model,
            phones: Rc::new(RefCell::new(vec![None])),
            monitor,
            monitor_model,
            monitor_names: Rc::new(RefCell::new(vec!["Automatic".to_string()])),
            status_bluetooth,
            status_hfp,
            status_pbap,
            status_telephony,
            status_audio,
            floating,
            notifications,
            animations,
            reduced,
            autostart,
            match_callers,
            routing,
            persist,
            outside,
            work_area,
            position,
            margin_h,
            margin_v,
            panel,
            diagnostics_label,
            rendered: RefCell::new(None),
        };
        view.connect(&dispatch);
        view
    }

    pub fn widget(&self) -> &gtk::ScrolledWindow {
        &self.root
    }

    fn connect(&self, dispatch: &Dispatch) {
        let settings = &self.settings;

        {
            let dispatch = dispatch.clone();
            let settings = settings.clone();
            let phones = self.phones.clone();
            self.phone.connect_selected_notify(move |dropdown| {
                let address = phones
                    .borrow()
                    .get(dropdown.selected() as usize)
                    .cloned()
                    .flatten();
                change(&dispatch, &settings, move |s| s.selected_phone = address);
            });
        }
        {
            let dispatch = dispatch.clone();
            let settings = settings.clone();
            let names = self.monitor_names.clone();
            self.monitor.connect_selected_notify(move |dropdown| {
                let choice = match names.borrow().get(dropdown.selected() as usize) {
                    Some(name) if dropdown.selected() > 0 => MonitorChoice::Connector(name.clone()),
                    _ => MonitorChoice::Auto,
                };
                change(&dispatch, &settings, move |s| s.monitor = choice);
            });
        }

        macro_rules! switch_setting {
            ($control:expr, $field:ident) => {{
                let dispatch = dispatch.clone();
                let settings = settings.clone();
                $control.connect_active_notify(move |switch| {
                    let value = switch.is_active();
                    change(&dispatch, &settings, move |s| s.$field = value);
                });
            }};
        }
        switch_setting!(self.floating, floating_enabled);
        switch_setting!(self.animations, animations);
        switch_setting!(self.autostart, start_on_login);
        switch_setting!(self.match_callers, match_callers_to_contacts);
        switch_setting!(self.routing, manage_audio_routing);
        switch_setting!(self.persist, persist_cache);
        switch_setting!(self.outside, collapse_on_outside_click);
        switch_setting!(self.work_area, respect_work_area);

        {
            let dispatch = dispatch.clone();
            let settings = settings.clone();
            self.notifications.connect_selected_notify(move |dropdown| {
                let mode = match dropdown.selected() {
                    0 => NotificationMode::Never,
                    2 => NotificationMode::Always,
                    _ => NotificationMode::Fallback,
                };
                change(&dispatch, &settings, move |s| s.notifications = mode);
            });
        }
        {
            let dispatch = dispatch.clone();
            let settings = settings.clone();
            self.reduced.connect_selected_notify(move |dropdown| {
                let mode = match dropdown.selected() {
                    1 => ReducedMotion::Always,
                    2 => ReducedMotion::Never,
                    _ => ReducedMotion::System,
                };
                change(&dispatch, &settings, move |s| s.reduced_motion = mode);
            });
        }
        {
            let dispatch = dispatch.clone();
            let settings = settings.clone();
            self.position.connect_selected_notify(move |dropdown| {
                let position = Position::ALL
                    .get(dropdown.selected() as usize)
                    .copied()
                    .unwrap_or_default();
                change(&dispatch, &settings, move |s| s.position = position);
            });
        }
        macro_rules! spin_setting {
            ($control:expr, $field:ident) => {{
                let dispatch = dispatch.clone();
                let settings = settings.clone();
                $control.connect_value_changed(move |spin| {
                    let value = spin.value_as_int();
                    change(&dispatch, &settings, move |s| s.$field = value);
                });
            }};
        }
        spin_setting!(self.margin_h, margin_horizontal);
        spin_setting!(self.margin_v, margin_vertical);
        spin_setting!(self.panel, panel_offset);
    }

    pub fn sync(&self, state: &AppState, _now: Timestamp) {
        let key: Key = (
            state.settings_version,
            state.link_version,
            state.audio_version,
            state.contacts_version,
            state.recents_version,
        );
        if *self.rendered.borrow() == Some(key) {
            return;
        }
        *self.rendered.borrow_mut() = Some(key);
        *self.settings.borrow_mut() = state.settings.clone();
        let settings = &state.settings;

        // Phone list.
        let mut phones: Vec<(String, Option<String>)> = vec![("Automatic".to_string(), None)];
        for phone in state.phones.values().filter(|p| p.paired) {
            phones.push((
                format!("{} ({})", phone.display_name(), phone.address),
                Some(phone.address.clone()),
            ));
        }
        let addresses: Vec<Option<String>> = phones.iter().map(|(_, a)| a.clone()).collect();
        if *self.phones.borrow() != addresses {
            self.phone_model
                .splice(0, self.phone_model.n_items(), &[] as &[&str]);
            for (name, _) in &phones {
                self.phone_model.append(name);
            }
            *self.phones.borrow_mut() = addresses;
        }
        let selected = self
            .phones
            .borrow()
            .iter()
            .position(|a| *a == settings.selected_phone)
            .unwrap_or(0);
        if self.phone.selected() != selected as u32 {
            self.phone.set_selected(selected as u32);
        }

        // Monitors.
        let mut names = vec!["Automatic".to_string()];
        if let Some(display) = gtk::gdk::Display::default() {
            let monitors = display.monitors();
            for index in 0..monitors.n_items() {
                if let Some(monitor) = monitors.item(index).and_downcast::<gtk::gdk::Monitor>() {
                    names.push(
                        monitor
                            .connector()
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| format!("Monitor {}", index + 1)),
                    );
                }
            }
        }
        if *self.monitor_names.borrow() != names {
            self.monitor_model
                .splice(0, self.monitor_model.n_items(), &[] as &[&str]);
            for name in &names {
                self.monitor_model.append(name);
            }
            *self.monitor_names.borrow_mut() = names.clone();
        }
        let monitor_index = match &settings.monitor {
            MonitorChoice::Auto | MonitorChoice::Primary => 0,
            MonitorChoice::Connector(name) => names.iter().position(|n| n == name).unwrap_or(0),
        };
        if self.monitor.selected() != monitor_index as u32 {
            self.monitor.set_selected(monitor_index as u32);
        }

        // Status.
        self.status_bluetooth.set_text(state.link_status().label());
        self.status_hfp.set_text(if state.hfp_connected() {
            "Connected"
        } else {
            "Not connected"
        });
        self.status_pbap.set_text(match state.selected_contacts() {
            Some(entry) if entry.loading => "Loading…",
            Some(entry) if entry.error.is_some() => "Access denied or unavailable",
            Some(_) => "Available",
            None if state.pbap_available() => "Available",
            None if state.selected_phone().is_none() => "No phone",
            None => "Not offered by the phone",
        });
        self.status_telephony
            .set_text(if state.telephony_available {
                if state.telephony_api_ok {
                    "Available"
                } else {
                    "Unexpected API version"
                }
            } else {
                "PipeWire telephony service not running"
            });
        self.status_audio.set_text(if !state.audio.connected {
            "PipeWire is not running"
        } else {
            match &state.audio.hfp {
                Some(hfp) if hfp.uplink_node.is_some() => {
                    if hfp.uplink_linked && hfp.downlink_linked {
                        "Routed through this laptop"
                    } else if state.has_calls() {
                        "Not routed through this laptop"
                    } else {
                        "Ready"
                    }
                }
                _ if state.has_calls() => "No call audio on this laptop",
                _ => "Idle",
            }
        });

        // Controls.
        self.floating.set_active(settings.floating_enabled);
        self.animations.set_active(settings.animations);
        self.autostart.set_active(settings.start_on_login);
        self.match_callers
            .set_active(settings.match_callers_to_contacts);
        self.routing.set_active(settings.manage_audio_routing);
        self.persist.set_active(settings.persist_cache);
        self.outside.set_active(settings.collapse_on_outside_click);
        self.work_area.set_active(settings.respect_work_area);
        let notification_index = match settings.notifications {
            NotificationMode::Never => 0,
            NotificationMode::Fallback => 1,
            NotificationMode::Always => 2,
        };
        if self.notifications.selected() != notification_index {
            self.notifications.set_selected(notification_index);
        }
        let reduced_index = match settings.reduced_motion {
            ReducedMotion::System => 0,
            ReducedMotion::Always => 1,
            ReducedMotion::Never => 2,
        };
        if self.reduced.selected() != reduced_index {
            self.reduced.set_selected(reduced_index);
        }
        let position_index = Position::ALL
            .iter()
            .position(|p| *p == settings.position)
            .unwrap_or(0) as u32;
        if self.position.selected() != position_index {
            self.position.set_selected(position_index);
        }
        if self.margin_h.value_as_int() != settings.margin_horizontal {
            self.margin_h
                .set_value(f64::from(settings.margin_horizontal));
        }
        if self.margin_v.value_as_int() != settings.margin_vertical {
            self.margin_v.set_value(f64::from(settings.margin_vertical));
        }
        if self.panel.value_as_int() != settings.panel_offset {
            self.panel.set_value(f64::from(settings.panel_offset));
        }
    }

    /// Re-reads the diagnostic text.
    pub fn refresh_diagnostics(&self) {
        self.diagnostics_label.set_text(&(self.diagnostics)());
    }
}
