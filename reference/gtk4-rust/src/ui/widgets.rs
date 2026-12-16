//! Small building blocks shared by the floating controller and the dialer.

use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;

use super::icons::{Icon, IconView, Rgba};
use super::theme;
use crate::core::time::{duration_digits, format_duration};

/// Installs the BlueCall stylesheet for the default display.
pub fn install_css() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    // BlueCall is always dark, whatever the desktop's colour scheme is.
    if let Some(settings) = gtk::Settings::default() {
        force_dark(&settings);
    }
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&theme::css());
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Asks GTK for its dark variant, through the colour-scheme setting where
/// the toolkit has it and the older preference otherwise.
fn force_dark(settings: &gtk::Settings) {
    const PROPERTY: &str = "gtk-interface-color-scheme";
    let dark = settings.find_property(PROPERTY).and_then(|spec| {
        gtk::glib::EnumClass::with_type(spec.value_type())?.to_value_by_nick("dark")
    });
    match dark {
        Some(value) => settings.set_property_from_value(PROPERTY, &value),
        None => settings.set_gtk_application_prefer_dark_theme(true),
    }
}

/// A label with one of the design system's classes.
pub fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}

/// A label that truncates with an ellipsis instead of forcing its parent wider.
pub fn ellipsized_label(text: &str, class: &str) -> gtk::Label {
    let label = self::label(text, class);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    label.set_width_chars(1);
    label.set_xalign(0.0);
    label
}

/// A borderless button showing an icon.
pub fn icon_button(
    icon: Icon,
    icon_size: i32,
    classes: &[&str],
    color: Rgba,
) -> (gtk::Button, IconView) {
    let view = IconView::new(icon, icon_size, color);
    let button = gtk::Button::new();
    button.set_child(Some(view.widget()));
    button.set_has_frame(false);
    button.set_focus_on_click(false);
    button.set_cursor_from_name(Some("pointer"));
    button.add_css_class("blu");
    for class in classes {
        button.add_css_class(class);
    }
    (button, view)
}

/// A round action button (answer, decline, mute, …).
pub fn circle_button(icon: Icon, size_class: &str, color_class: &str) -> (gtk::Button, IconView) {
    let (icon_px, classes): (i32, Vec<&str>) = match size_class {
        "small" => (18, vec!["round", "small"]),
        "large" => (26, vec!["round", "large"]),
        "control" => (22, vec!["round", "control"]),
        _ => (20, vec!["round"]),
    };
    let mut classes = classes;
    if !color_class.is_empty() {
        classes.push(color_class);
    }
    icon_button(icon, icon_px, &classes, Rgba::WHITE)
}

/// A round button with an icon and a caption underneath.
pub fn labelled_button(
    icon: Icon,
    caption: &str,
    color_class: &str,
) -> (gtk::Box, gtk::Button, IconView, gtk::Label) {
    let (button, view) = circle_button(icon, "control", color_class);
    button.set_halign(gtk::Align::Center);
    let caption_label = label(caption, "control-label");
    let cell = gtk::Box::new(gtk::Orientation::Vertical, 6);
    cell.set_halign(gtk::Align::Center);
    cell.append(&button);
    cell.append(&caption_label);
    (cell, button, view, caption_label)
}

/// Muted background tones for initials avatars.
const AVATAR_TONES: [&str; 6] = [
    "#27303f", "#3b2a33", "#2b3a30", "#3a3426", "#283a3c", "#352b42",
];

fn tone_index(text: &str) -> usize {
    let mut hash: u32 = 2166136261;
    for byte in text.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16777619);
    }
    (hash % AVATAR_TONES.len() as u32) as usize
}

#[cfg(test)]
fn tone_for(text: &str) -> &'static str {
    AVATAR_TONES[tone_index(text)]
}

/// A circular avatar: the phone-supplied picture when there is one, otherwise
/// the contact's initials on a muted tone.
pub fn avatar(size: i32, name: &str, photo: Option<&[u8]>) -> gtk::Box {
    let avatar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    avatar.add_css_class("avatar");
    avatar.set_size_request(size, size);
    avatar.set_halign(gtk::Align::Center);
    avatar.set_valign(gtk::Align::Center);
    avatar.set_overflow(gtk::Overflow::Hidden);
    // The initials label expands inside the circle; the circle itself must
    // not claim spare room from its parent.
    avatar.set_hexpand(false);
    avatar.set_vexpand(false);

    let texture = photo.and_then(|bytes| {
        // The loader wants an owned reader, so the picture bytes are copied.
        let pixbuf = gdk::gdk_pixbuf::Pixbuf::from_read(Cursor::new(bytes.to_vec())).ok()?;
        Some(gdk::Texture::for_pixbuf(&pixbuf))
    });
    match texture {
        Some(texture) => {
            let picture = gtk::Picture::for_paintable(&texture);
            picture.set_content_fit(gtk::ContentFit::Cover);
            picture.set_size_request(size, size);
            picture.set_can_shrink(true);
            avatar.append(&picture);
        }
        None => {
            let initials = initials_of(name);
            let label = label(&initials, "");
            label.set_justify(gtk::Justification::Center);
            label.set_halign(gtk::Align::Center);
            label.set_valign(gtk::Align::Center);
            label.set_vexpand(true);
            let font_px = match size {
                0..=44 => 15,
                45..=64 => 19,
                _ => 26,
            };
            // Tone and size come from the shared stylesheet.
            avatar.add_css_class(&format!("tone{}", tone_index(name)));
            avatar.add_css_class(&format!("s{font_px}"));
            avatar.append(&label);
        }
    }
    avatar
}

/// One or two initials for a name or number.
pub fn initials_of(name: &str) -> String {
    if !name.chars().any(char::is_alphanumeric) {
        return "?".to_string();
    }
    // Telephone numbers and other digit-only labels share one avatar.
    if !name.chars().any(char::is_alphabetic) {
        return "#".to_string();
    }
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .collect();
    let first = |w: &str| {
        w.chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default()
    };
    match words.as_slice() {
        [] => "?".to_string(),
        [only] => first(only),
        [first_word, .., last_word] => format!("{}{}", first(first_word), first(last_word)),
    }
}

/// A call timer whose digits never jitter: every character sits in a
/// fixed-width cell.
#[derive(Clone)]
pub struct TimerView {
    root: gtk::Box,
    cells: Rc<RefCell<Vec<gtk::Label>>>,
    shown: Rc<RefCell<String>>,
}

impl TimerView {
    pub fn new(class: &str) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.set_halign(gtk::Align::Center);
        let view = Self {
            root,
            cells: Rc::new(RefCell::new(Vec::new())),
            shown: Rc::new(RefCell::new(String::new())),
        };
        view.root.add_css_class(class);
        view
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn set_duration(&self, seconds: u64) {
        let text = format_duration(std::time::Duration::from_secs(seconds));
        if *self.shown.borrow() == text {
            return;
        }
        *self.shown.borrow_mut() = text.clone();
        let mut cells = self.cells.borrow_mut();
        for (index, cell_text) in duration_digits(std::time::Duration::from_secs(seconds))
            .into_iter()
            .map(|cell| match cell {
                0..=9 => char::from(b'0' + cell).to_string(),
                other => char::from(other).to_string(),
            })
            .enumerate()
        {
            let separator = cell_text == ":";
            let cell = match cells.get(index) {
                Some(cell) => {
                    cell.set_text(&cell_text);
                    cell.clone()
                }
                None => {
                    let cell = label(&cell_text, "timer-cell");
                    cell.set_xalign(0.5);
                    self.root.append(&cell);
                    cells.push(cell.clone());
                    cell
                }
            };
            // Separators are narrower than digits.
            if separator {
                cell.add_css_class("separator");
            } else {
                cell.remove_css_class("separator");
            }
        }
        while cells.len() > text.chars().count() {
            if let Some(cell) = cells.pop() {
                self.root.remove(&cell);
            }
        }
    }
}

/// Adds a click handler that reports presses with the pointer position.
pub fn on_click<W: IsA<gtk::Widget>, F: Fn(f64, f64) + 'static>(widget: &W, handler: F) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(0);
    gesture.connect_pressed(move |_, _, x, y| handler(x, y));
    widget.add_controller(gesture);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_follow_the_contact_rules() {
        assert_eq!(initials_of("Ada Lovelace"), "AL");
        assert_eq!(initials_of("Cher"), "C");
        assert_eq!(initials_of("Jean-Luc Picard"), "JP");
        assert_eq!(initials_of("+1 555 010 1234"), "#");
        assert_eq!(initials_of("Unknown caller"), "UC");
        assert_eq!(initials_of("  "), "?");
        assert_eq!(initials_of("Émile Durkheim"), "ÉD");
    }

    #[test]
    fn avatar_tones_are_stable() {
        assert_eq!(tone_for("Ada Lovelace"), tone_for("Ada Lovelace"));
        let tones: std::collections::HashSet<&str> = ["a", "b", "c", "d", "e", "f", "g", "h"]
            .iter()
            .map(|n| tone_for(n))
            .collect();
        assert!(tones.len() > 1, "different names should not all look alike");
    }
}
