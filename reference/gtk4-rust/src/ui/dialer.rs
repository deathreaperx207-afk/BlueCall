//! The full dialer window: Keypad, Recents, Contacts and Settings.
//!
//! It is only ever opened from the system tray (or the command line) and is
//! completely independent of the floating call controller.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk;
use gtk::prelude::*;

use super::anim::{FrameClock, Tween};
use super::contacts_view::ContactsView;
use super::icons::{Icon, IconView, Rgba};
use super::keypad::KeypadView;
use super::overlay::{pick_monitor, Dispatch};
use super::platform;
use super::recents_view::RecentsView;
use super::settings_view::SettingsView;
use super::widgets::{avatar, circle_button, ellipsized_label, icon_button, label};
use crate::config::MonitorChoice;
use crate::core::event::{DialerTab, Event, ToastKind};
use crate::core::state::AppState;
use crate::core::time::Timestamp;

pub const DIALER_WIDTH: i32 = 400;
pub const DIALER_HEIGHT: i32 = 660;

struct OpenAnim {
    tween: Option<Tween>,
    clock: FrameClock,
    tick: Option<gtk::TickCallbackId>,
    hiding: bool,
}

pub struct DialerWindow {
    window: gtk::Window,
    content: gtk::Box,
    subtitle: gtk::Label,
    stack: gtk::Stack,
    tabs: Vec<(DialerTab, gtk::Button)>,
    keypad: KeypadView,
    recents: RecentsView,
    contacts: ContactsView,
    settings: SettingsView,
    details: gtk::Box,
    details_key: RefCell<Option<(Option<String>, u64)>>,
    toast: gtk::Revealer,
    toast_label: gtk::Label,
    /// Bumped by every toast so an older timer cannot hide a newer message.
    toast_generation: Rc<Cell<u64>>,
    anim: Rc<RefCell<OpenAnim>>,
    reduced_motion: Cell<bool>,
    dispatch: Dispatch,
}

fn tab_name(tab: DialerTab) -> &'static str {
    match tab {
        DialerTab::Keypad => "keypad",
        DialerTab::Recents => "recents",
        DialerTab::Contacts => "contacts",
        DialerTab::Settings => "settings",
    }
}

/// Whether a point (in `area`'s coordinates) lies within one of `buttons`.
fn on_any_button(area: &gtk::Box, buttons: &[gtk::Button], x: f64, y: f64) -> bool {
    let point = gtk::graphene::Point::new(x as f32, y as f32);
    buttons.iter().any(|button| {
        button
            .compute_bounds(area)
            .is_some_and(|bounds| bounds.contains_point(&point))
    })
}

impl DialerWindow {
    pub fn new(dispatch: Dispatch, diagnostics: Rc<dyn Fn() -> String>) -> Self {
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_resizable(false);
        window.set_hide_on_close(true);
        window.set_title(Some("BlueCall"));
        window.add_css_class("blu-dialer");
        window.set_default_size(DIALER_WIDTH, DIALER_HEIGHT);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("blu-root");
        // A fixed-size frame: whatever a page asks for, the dialer keeps the
        // dimensions of a phone and never grows with its content.
        let frame = gtk::ScrolledWindow::new();
        frame.set_policy(gtk::PolicyType::External, gtk::PolicyType::External);
        frame.set_kinetic_scrolling(false);
        frame.set_overlay_scrolling(false);
        frame.set_has_frame(false);
        frame.set_min_content_width(DIALER_WIDTH);
        frame.set_max_content_width(DIALER_WIDTH);
        frame.set_min_content_height(DIALER_HEIGHT);
        frame.set_max_content_height(DIALER_HEIGHT);
        frame.set_child(Some(&content));
        window.set_child(Some(&frame));

        // ---- header
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.add_css_class("dialer-header");
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 0);
        titles.set_hexpand(true);
        let title = label("BlueCall", "dialer-title");
        title.set_xalign(0.0);
        let subtitle = ellipsized_label("", "dialer-subtitle");
        titles.append(&title);
        titles.append(&subtitle);
        header.append(&titles);
        let (settings_button, _) =
            icon_button(Icon::Settings, 20, &["round", "small"], Rgba::SECONDARY);
        settings_button.set_tooltip_text(Some("Settings"));
        let (close_button, _) = icon_button(Icon::Close, 20, &["round", "small"], Rgba::SECONDARY);
        close_button.set_tooltip_text(Some("Close"));
        {
            let on_settings = dispatch.clone();
            settings_button.connect_clicked(move |_| {
                on_settings(Event::DialerTabChanged(DialerTab::Settings))
            });
            let on_close = dispatch.clone();
            close_button.connect_clicked(move |_| on_close(Event::DialerHidden));
        }
        header.append(&settings_button);
        header.append(&close_button);
        // Drag the window by its header: by the title and the empty space
        // around it, never by the buttons. A button does not claim a press
        // (only the click that completes on release), so a press on one also
        // reaches this gesture; starting a move there would hand the pointer
        // to the compositor and the button would never see its release.
        {
            let gesture = gtk::GestureClick::new();
            let drag_window = window.clone();
            let drag_area = header.clone();
            let buttons = [settings_button.clone(), close_button.clone()];
            gesture.connect_pressed(move |gesture, button, x, y| {
                if on_any_button(&drag_area, &buttons, x, y) {
                    return;
                }
                let Some(toplevel) = drag_window.surface().and_downcast::<gdk::Toplevel>() else {
                    return;
                };
                let Some(event) = gesture.current_event() else {
                    return;
                };
                let Some(device) = event.device() else {
                    return;
                };
                toplevel.begin_move(&device, button, x, y, event.time());
            });
            header.add_controller(gesture);
        }
        content.append(&header);

        // ---- pages
        let stack = gtk::Stack::new();
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.set_transition_duration(180);
        stack.set_vexpand(true);

        let keypad = KeypadView::new(dispatch.clone());
        let recents = RecentsView::new(dispatch.clone());
        let contacts = ContactsView::new(dispatch.clone());
        let settings = SettingsView::new(dispatch.clone(), diagnostics);
        let details = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_named(keypad.widget(), Some("keypad"));
        stack.add_named(recents.widget(), Some("recents"));
        stack.add_named(contacts.widget(), Some("contacts"));
        stack.add_named(settings.widget(), Some("settings"));
        stack.add_named(&details, Some("details"));

        // ---- toast: floats over the bottom of the page, so showing it never
        // moves the keys.
        let toast = gtk::Revealer::new();
        toast.set_reveal_child(false);
        toast.set_transition_type(gtk::RevealerTransitionType::Crossfade);
        toast.set_transition_duration(160);
        toast.set_valign(gtk::Align::End);
        toast.set_can_target(false);
        let toast_label = label("", "toast");
        toast_label.set_wrap(true);
        toast_label.set_xalign(0.0);
        toast.set_child(Some(&toast_label));
        let pages = gtk::Overlay::new();
        pages.set_vexpand(true);
        pages.set_child(Some(&stack));
        pages.add_overlay(&toast);
        content.append(&pages);

        // ---- navigation
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        nav.add_css_class("nav-bar");
        nav.set_homogeneous(true);
        let mut tabs = Vec::new();
        for (tab, icon) in [
            (DialerTab::Keypad, Icon::Dialpad),
            (DialerTab::Recents, Icon::History),
            (DialerTab::Contacts, Icon::Contacts),
        ] {
            let button = gtk::Button::new();
            button.set_has_frame(false);
            button.set_focus_on_click(false);
            button.set_cursor_from_name(Some("pointer"));
            button.add_css_class("blu");
            button.add_css_class("nav-tab");
            let cell = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let view = IconView::new(icon, 22, Rgba::SECONDARY);
            cell.append(view.widget());
            cell.append(&label(tab.label(), "control-label"));
            button.set_child(Some(&cell));
            {
                let dispatch = dispatch.clone();
                button.connect_clicked(move |_| dispatch(Event::DialerTabChanged(tab)));
            }
            nav.append(&button);
            tabs.push((tab, button));
        }
        content.append(&nav);

        // ---- keyboard
        {
            let keys = gtk::EventControllerKey::new();
            let dispatch = dispatch.clone();
            let key_window = window.clone();
            let stack = stack.clone();
            keys.connect_key_pressed(move |_, key, _, _| {
                let focus =
                    gtk::prelude::RootExt::focus(&key_window).and_downcast::<gtk::Editable>();
                if focus.is_some() {
                    return gtk::glib::Propagation::Proceed;
                }
                if key == gdk::Key::Escape {
                    dispatch(Event::DialerHidden);
                    return gtk::glib::Propagation::Stop;
                }
                if stack.visible_child_name().as_deref() != Some("keypad") {
                    return gtk::glib::Propagation::Proceed;
                }
                match key {
                    gdk::Key::BackSpace => {
                        dispatch(Event::DialerBackspace);
                        gtk::glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        dispatch(Event::DialerCallPressed);
                        gtk::glib::Propagation::Stop
                    }
                    _ => match key.to_unicode() {
                        Some(c) if c.is_ascii_digit() || matches!(c, '*' | '#' | '+') => {
                            dispatch(Event::DialerKeyPressed { key: c });
                            gtk::glib::Propagation::Stop
                        }
                        Some(c) if matches!(c, 'a'..='d' | 'A'..='D') => {
                            dispatch(Event::DialerKeyPressed {
                                key: c.to_ascii_uppercase(),
                            });
                            gtk::glib::Propagation::Stop
                        }
                        _ => gtk::glib::Propagation::Proceed,
                    },
                }
            });
            window.add_controller(keys);
        }

        {
            let dispatch = dispatch.clone();
            window.connect_close_request(move |_| {
                dispatch(Event::DialerHidden);
                gtk::glib::Propagation::Stop
            });
        }

        Self {
            window,
            content,
            subtitle,
            stack,
            tabs,
            keypad,
            recents,
            contacts,
            settings,
            details,
            details_key: RefCell::new(None),
            toast,
            toast_label,
            toast_generation: Rc::new(Cell::new(0)),
            anim: Rc::new(RefCell::new(OpenAnim {
                tween: None,
                clock: FrameClock::default(),
                tick: None,
                hiding: false,
            })),
            reduced_motion: Cell::new(false),
            dispatch,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_visible()
    }

    /// The dialer's window (used by development screenshots).
    pub fn window(&self) -> &gtk::Window {
        &self.window
    }

    /// Shows the window with a short fade and slide, centred on the monitor.
    pub fn show(&self, reduced_motion: bool) {
        self.reduced_motion.set(reduced_motion);
        {
            let mut anim = self.anim.borrow_mut();
            anim.hiding = false;
            anim.tween = Some(Tween::new(0.0, 1.0, Duration::from_millis(260)));
            if reduced_motion {
                anim.tween.as_mut().map(Tween::finish);
            }
        }
        self.window.set_visible(true);
        self.place();
        self.apply_anim();
        self.start_tick();
    }

    /// Hides the window, with a short fade unless motion is reduced.
    pub fn hide(&self, reduced_motion: bool) {
        if !self.window.is_visible() {
            return;
        }
        self.reduced_motion.set(reduced_motion);
        {
            let mut anim = self.anim.borrow_mut();
            anim.hiding = true;
            anim.tween = Some(Tween::new(1.0, 0.0, Duration::from_millis(200)));
            if reduced_motion {
                anim.tween.as_mut().map(Tween::finish);
            }
        }
        self.apply_anim();
        self.start_tick();
    }

    fn place(&self) {
        let Some(monitor) = pick_monitor(&MonitorChoice::Auto) else {
            return;
        };
        let geometry = monitor.geometry();
        let x = geometry.x() + (geometry.width() - DIALER_WIDTH) / 2;
        let y = geometry.y() + (geometry.height() - DIALER_HEIGHT) / 2;
        platform::move_window(&self.window, x, y);
    }

    fn apply_anim(&self) {
        let value = self
            .anim
            .borrow()
            .tween
            .as_ref()
            .map(|t| t.value)
            .unwrap_or(1.0);
        self.content.set_opacity(value);
        self.content
            .set_margin_top(((1.0 - value) * 12.0).round() as i32);
    }

    fn start_tick(&self) {
        let mut anim = self.anim.borrow_mut();
        if anim.tick.is_some() {
            return;
        }
        let cell = self.anim.clone();
        let content = self.content.clone();
        let window = self.window.clone();
        let tick = self.content.add_tick_callback(move |_, _| {
            let dt = cell.borrow().clock.tick();
            let mut anim = cell.borrow_mut();
            let moving = anim.tween.as_mut().is_some_and(|t| t.step(dt));
            let value = anim.tween.as_ref().map(|t| t.value).unwrap_or(1.0);
            content.set_opacity(value);
            content.set_margin_top(((1.0 - value) * 12.0).round() as i32);
            if moving {
                return gtk::glib::ControlFlow::Continue;
            }
            anim.tween = None;
            anim.tick = None;
            if anim.hiding {
                anim.hiding = false;
                window.set_visible(false);
            }
            gtk::glib::ControlFlow::Break
        });
        anim.tick = Some(tick);
    }

    /// Shows a short message at the bottom of the window.
    pub fn toast(&self, message: &str, kind: ToastKind) {
        self.toast_label.set_text(message);
        for class in ["info", "warning", "error"] {
            self.toast_label.remove_css_class(class);
        }
        self.toast_label.add_css_class(match kind {
            ToastKind::Info => "info",
            ToastKind::Warning => "warning",
            ToastKind::Error => "error",
        });
        self.toast.set_reveal_child(true);
        let generation = self.toast_generation.get() + 1;
        self.toast_generation.set(generation);
        let current = self.toast_generation.clone();
        let revealer = self.toast.clone();
        gtk::glib::timeout_add_local_once(Duration::from_millis(3600), move || {
            if current.get() == generation {
                revealer.set_reveal_child(false);
            }
        });
    }

    /// Renders the current state. Views only rebuild when their data changed.
    pub fn sync(&self, state: &AppState, now: Timestamp) {
        let reduced = !state.animations_enabled();
        self.reduced_motion.set(reduced);
        self.stack.set_transition_type(if reduced {
            gtk::StackTransitionType::None
        } else {
            gtk::StackTransitionType::Crossfade
        });

        let details_open = state.dialer.open_contact.is_some();
        let page = if details_open {
            "details"
        } else {
            tab_name(state.dialer.tab)
        };
        if self.stack.visible_child_name().as_deref() != Some(page) {
            self.stack.set_visible_child_name(page);
            if page == "settings" {
                self.settings.refresh_diagnostics();
            }
        }
        for (tab, button) in &self.tabs {
            if *tab == state.dialer.tab && !details_open {
                button.add_css_class("on");
            } else {
                button.remove_css_class("on");
            }
        }

        let phone = state
            .selected_phone()
            .map(|p| p.display_name())
            .unwrap_or_else(|| "No phone".to_string());
        self.subtitle
            .set_text(&format!("{phone} · {}", state.link_status().label()));

        self.keypad.sync(state, now);
        self.recents.sync(state, now);
        self.contacts.sync(state, now);
        self.settings.sync(state, now);
        self.sync_details(state);
    }

    fn sync_details(&self, state: &AppState) {
        let key = (state.dialer.open_contact.clone(), state.contacts_version);
        if *self.details_key.borrow() == Some(key.clone()) {
            return;
        }
        *self.details_key.borrow_mut() = Some(key);

        while let Some(child) = self.details.first_child() {
            self.details.remove(&child);
        }
        let Some(contact) = state.open_contact() else {
            return;
        };

        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        top.set_margin_start(12);
        top.set_margin_top(8);
        let (back, _) = icon_button(Icon::ChevronDown, 20, &["round", "small"], Rgba::SECONDARY);
        back.set_tooltip_text(Some("Back to contacts"));
        {
            let dispatch = self.dispatch.clone();
            back.connect_clicked(move |_| dispatch(Event::ContactOpened { id: None }));
        }
        top.append(&back);
        top.append(&label("Contact", "dialer-title"));
        self.details.append(&top);

        let avatar_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        avatar_slot.set_halign(gtk::Align::Center);
        avatar_slot.set_margin_top(14);
        avatar_slot.append(&avatar(76, &contact.display_name, contact.photo.as_deref()));
        self.details.append(&avatar_slot);

        let name = label(&contact.display_name, "card-title");
        name.set_margin_top(12);
        name.set_wrap(true);
        name.set_justify(gtk::Justification::Center);
        self.details.append(&name);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.set_margin_top(14);
        if contact.numbers.is_empty() {
            let empty = label("This contact has no telephone number.", "empty-state");
            list.append(&empty);
        }
        for number in &contact.numbers {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_margin_start(20);
            row.set_margin_end(16);
            row.set_margin_top(8);
            row.set_margin_bottom(8);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
            text.set_hexpand(true);
            text.append(&ellipsized_label(&number.number, "row-title"));
            text.append(&ellipsized_label(number.label(), "row-sub"));
            row.append(&text);
            let (call, _) = circle_button(Icon::Phone, "small", "green");
            call.set_tooltip_text(Some("Call"));
            {
                let dispatch = self.dispatch.clone();
                let value = number.number.clone();
                call.connect_clicked(move |_| {
                    dispatch(Event::UserDial {
                        number: value.clone(),
                    })
                });
            }
            row.append(&call);
            list.append(&row);
        }
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_vexpand(true);
        scroller.set_child(Some(&list));
        self.details.append(&scroller);
    }
}
