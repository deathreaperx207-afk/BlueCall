//! The dialer keypad: number entry, contact suggestions, the call button and
//! the in-call DTMF mode.

use std::cell::{Cell, RefCell};

use gtk::prelude::*;

use super::icons::{Icon, IconView, Rgba};
use super::overlay::Dispatch;
use super::widgets::{avatar, circle_button, ellipsized_label, icon_button, label};
use crate::core::event::Event;
use crate::core::state::{AppState, CallPhase};
use crate::core::time::Timestamp;

/// Digit, the letters printed underneath, and the long-press character.
const KEYS: [(char, &str, Option<char>); 12] = [
    ('1', "", None),
    ('2', "ABC", None),
    ('3', "DEF", None),
    ('4', "GHI", None),
    ('5', "JKL", None),
    ('6', "MNO", None),
    ('7', "PQRS", None),
    ('8', "TUV", None),
    ('9', "WXYZ", None),
    ('*', "", None),
    ('0', "+", Some('+')),
    ('#', "", None),
];

/// Least height reserved for the suggestion list. The list always occupies
/// the whole region between the number display and the keys, whether or not
/// it has rows, and scrolls inside it.
const SUGGESTIONS_MIN_HEIGHT: i32 = 64;

/// Clear space between the suggestion list and the first row of keys.
const SUGGESTIONS_KEYS_GAP: i32 = 18;

/// Gap between the last row of keys and the call button's row.
const KEYS_BOTTOM_GAP: i32 = 18;

pub struct KeypadView {
    root: gtk::Box,
    display: gtk::Label,
    hint: gtk::Label,
    suggestions: gtk::Box,
    backspace: gtk::Button,
    call_button: gtk::Button,
    call_icon: IconView,
    keys: Vec<(char, gtk::Button)>,
    dispatch: Dispatch,
    in_call: Cell<bool>,
    rendered_input: RefCell<String>,
    rendered_suggestions: RefCell<Vec<String>>,
    rendered_call: Cell<Option<bool>>,
    rendered_hint: RefCell<String>,
}

impl KeypadView {
    pub fn new(dispatch: Dispatch) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_vexpand(true);

        // Number display with backspace.
        let display_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        display_row.set_margin_top(6);
        display_row.set_margin_start(12);
        display_row.set_margin_end(12);
        let display = label("", "dial-display");
        display.set_hexpand(true);
        display.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        display.set_xalign(0.5);
        display.set_selectable(false);
        display_row.append(&display);
        let (backspace, _) = icon_button(Icon::Backspace, 22, &["round", "small"], Rgba::SECONDARY);
        backspace.set_tooltip_text(Some("Delete (hold to clear)"));
        display_row.append(&backspace);
        root.append(&display_row);

        let hint = label("", "dial-hint");
        hint.set_margin_bottom(4);
        root.append(&hint);

        // Contact suggestions.
        // The list has a region of its own: it takes the space the keys and
        // the call button leave free, however many rows it holds, and scrolls
        // inside it. Its content therefore never moves the keys.
        let suggestions = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let suggestion_scroller = gtk::ScrolledWindow::new();
        suggestion_scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        suggestion_scroller.set_propagate_natural_height(false);
        suggestion_scroller.set_min_content_height(SUGGESTIONS_MIN_HEIGHT);
        suggestion_scroller.set_vexpand(true);
        suggestion_scroller.set_margin_bottom(SUGGESTIONS_KEYS_GAP);
        suggestion_scroller.set_child(Some(&suggestions));
        root.append(&suggestion_scroller);

        // 3 × 4 keys.
        let grid = gtk::Grid::new();
        grid.add_css_class("keypad");
        grid.set_row_homogeneous(true);
        grid.set_column_homogeneous(true);
        grid.set_row_spacing(8);
        grid.set_column_spacing(10);
        // The keys keep their natural height and sit at a fixed distance
        // above the call button: they are placed from the bottom of the page.
        grid.set_vexpand(false);
        grid.set_valign(gtk::Align::End);
        grid.set_margin_bottom(KEYS_BOTTOM_GAP);
        let mut keys = Vec::new();
        for (index, (digit, letters, long)) in KEYS.iter().enumerate() {
            let button = gtk::Button::new();
            button.set_has_frame(false);
            button.set_focus_on_click(false);
            button.set_cursor_from_name(Some("pointer"));
            button.add_css_class("blu");
            button.add_css_class("key");
            button.set_hexpand(true);
            button.set_vexpand(true);
            let cell = gtk::Box::new(gtk::Orientation::Vertical, 0);
            cell.set_halign(gtk::Align::Center);
            cell.set_valign(gtk::Align::Center);
            let digit_label = label(&digit.to_string(), "key-digit");
            cell.append(&digit_label);
            // Every key carries the letters line so the digits share a baseline.
            cell.append(&label(
                if letters.is_empty() { " " } else { letters },
                "key-letters",
            ));
            button.set_child(Some(&cell));
            {
                let dispatch = dispatch.clone();
                let digit = *digit;
                button.connect_clicked(move |_| dispatch(Event::DialerKeyPressed { key: digit }));
            }
            if let Some(long) = *long {
                // Holding 0 inserts "+", as on a phone.
                let gesture = gtk::GestureLongPress::new();
                let dispatch = dispatch.clone();
                gesture.connect_pressed(move |_, _, _| {
                    dispatch(Event::DialerKeyPressed { key: long });
                });
                button.add_controller(gesture);
            }
            grid.attach(&button, (index % 3) as i32, (index / 3) as i32, 1, 1);
            keys.push((*digit, button));
        }
        root.append(&grid);

        // Call button.
        let call_row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        call_row.set_halign(gtk::Align::Center);
        call_row.set_margin_top(10);
        call_row.set_margin_bottom(12);
        let (call_button, call_icon) = circle_button(Icon::Phone, "large", "green");
        call_button.add_css_class("call-button");
        call_row.append(&call_button);
        root.append(&call_row);

        // Backspace: tap deletes, hold clears.
        {
            let on_backspace = dispatch.clone();
            backspace.connect_clicked(move |_| on_backspace(Event::DialerBackspace));
            let gesture = gtk::GestureLongPress::new();
            let on_clear = dispatch.clone();
            gesture.connect_pressed(move |_, _, _| {
                on_clear(Event::DialerInputChanged {
                    input: String::new(),
                })
            });
            backspace.add_controller(gesture);
        }
        {
            let dispatch = dispatch.clone();
            call_button.connect_clicked(move |_| dispatch(Event::DialerCallPressed));
        }

        Self {
            root,
            display,
            hint,
            suggestions,
            backspace,
            call_button,
            call_icon,
            keys,
            dispatch,
            in_call: Cell::new(false),
            rendered_input: RefCell::new(String::new()),
            rendered_suggestions: RefCell::new(Vec::new()),
            rendered_call: Cell::new(None),
            rendered_hint: RefCell::new(String::new()),
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    /// Flashes a key, for presses that did not come from the pointer.
    pub fn flash(&self, key: char) {
        if let Some((_, button)) = self.keys.iter().find(|(k, _)| *k == key) {
            button.add_css_class("pressed");
            let button = button.clone();
            gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(130), move || {
                button.remove_css_class("pressed");
            });
        }
    }

    pub fn sync(&self, state: &AppState, _now: Timestamp) {
        let view = state.call_view(_now);
        let in_call = view
            .as_ref()
            .is_some_and(|v| matches!(v.phase, CallPhase::Active | CallPhase::Held));
        self.in_call.set(in_call);

        // Display and hint.
        let (text, hint) = if in_call {
            let tones = &state.dialer.tones;
            let title = view.as_ref().map(|v| v.title.clone()).unwrap_or_default();
            (
                if tones.is_empty() {
                    "In call".to_string()
                } else {
                    tones.clone()
                },
                format!("Sending tones to {title}"),
            )
        } else {
            let input = state.dialer.input.clone();
            let hint = if input.is_empty() {
                match state.selected_phone() {
                    Some(phone) => format!("Calling via {}", phone.display_name()),
                    None => "No phone selected".to_string(),
                }
            } else {
                match state.dialer_suggestions(1).first() {
                    Some(contact) => contact.display_name.clone(),
                    None => String::new(),
                }
            };
            (input, hint)
        };
        if *self.rendered_input.borrow() != text {
            self.display.set_text(&text);
            *self.rendered_input.borrow_mut() = text;
        }
        if *self.rendered_hint.borrow() != hint {
            self.hint.set_text(&hint);
            *self.rendered_hint.borrow_mut() = hint;
        }
        self.backspace
            .set_sensitive(in_call || !state.dialer.input.is_empty());

        // Call / end-call button.
        if self.rendered_call.get() != Some(in_call) {
            self.rendered_call.set(Some(in_call));
            if in_call {
                self.call_button.remove_css_class("green");
                self.call_button.add_css_class("red");
                self.call_icon.set_icon(Icon::PhoneDown);
                self.call_button.set_tooltip_text(Some("End call"));
            } else {
                self.call_button.remove_css_class("red");
                self.call_button.add_css_class("green");
                self.call_icon.set_icon(Icon::Phone);
                self.call_button.set_tooltip_text(Some("Call"));
            }
        }
        let can_call = in_call || (!state.dialer.input.is_empty() && state.hfp_connected());
        self.call_button.set_sensitive(can_call);
        if !in_call && !state.dialer.input.is_empty() && !state.hfp_connected() {
            self.call_button
                .set_tooltip_text(Some(state.link_status().label()));
        }

        // Suggestions.
        let suggestions: Vec<String> = if in_call {
            Vec::new()
        } else {
            state
                .dialer_suggestions(4)
                .iter()
                .map(|c| c.id.clone())
                .collect()
        };
        if *self.rendered_suggestions.borrow() != suggestions {
            *self.rendered_suggestions.borrow_mut() = suggestions;
            while let Some(child) = self.suggestions.first_child() {
                self.suggestions.remove(&child);
            }
            for contact in state.dialer_suggestions(4) {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.add_css_class("suggestion");
                row.set_margin_start(16);
                row.set_margin_end(16);
                row.set_margin_top(4);
                row.set_margin_bottom(4);
                row.set_cursor_from_name(Some("pointer"));
                row.append(&avatar(32, &contact.display_name, contact.photo.as_deref()));
                let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
                text.set_hexpand(true);
                text.append(&ellipsized_label(&contact.display_name, "row-title"));
                let number = contact
                    .primary_number()
                    .map(|n| n.number.clone())
                    .unwrap_or_default();
                text.append(&ellipsized_label(&number, "row-sub"));
                row.append(&text);
                let dispatch = self.dispatch.clone();
                super::widgets::on_click(&row, move |_, _| {
                    dispatch(Event::DialerInputChanged {
                        input: number.clone(),
                    })
                });
                self.suggestions.append(&row);
            }
        }
    }
}
