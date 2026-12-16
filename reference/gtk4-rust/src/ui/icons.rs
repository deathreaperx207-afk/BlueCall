//! Line icons drawn with Cairo.
//!
//! The icons are vector paths in a 24×24 grid, stroked with round caps. They
//! are drawn directly instead of loaded from a theme so the floating
//! controller and the dialer look identical on every desktop and at every
//! scale, and so the tray icon needs no installed icon theme.

use std::cell::Cell;
use std::f64::consts::PI;
use std::rc::Rc;

use cairo::Context;
use gtk::prelude::*;

/// Icons used by the interfaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// Handset, tilted for "answer".
    Phone,
    /// Handset lying down, for "end call".
    PhoneDown,
    Mic,
    MicOff,
    Laptop,
    Smartphone,
    Dialpad,
    History,
    Contacts,
    Backspace,
    ChevronDown,
    ChevronUp,
    Search,
    Settings,
    Close,
    Bluetooth,
    Transfer,
    CallIncoming,
    CallOutgoing,
    CallMissed,
    Info,
    Refresh,
    Check,
}

/// An RGBA colour with components in 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub f64, pub f64, pub f64, pub f64);

impl Rgba {
    pub const WHITE: Rgba = Rgba(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Rgba = Rgba(0.0, 0.0, 0.0, 1.0);
    /// `#16C784`
    pub const GREEN: Rgba = Rgba(
        0x16 as f64 / 255.0,
        0xC7 as f64 / 255.0,
        0x84 as f64 / 255.0,
        1.0,
    );
    /// `#E84C5B`
    pub const RED: Rgba = Rgba(
        0xE8 as f64 / 255.0,
        0x4C as f64 / 255.0,
        0x5B as f64 / 255.0,
        1.0,
    );
    /// `#929292`
    pub const SECONDARY: Rgba = Rgba(
        0x92 as f64 / 255.0,
        0x92 as f64 / 255.0,
        0x92 as f64 / 255.0,
        1.0,
    );

    /// Parses `#RRGGBB` or `#RRGGBBAA`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let hex = hex.strip_prefix('#')?;
        let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        Some(Rgba(
            byte(0)? as f64 / 255.0,
            byte(2)? as f64 / 255.0,
            byte(4)? as f64 / 255.0,
            if hex.len() >= 8 {
                byte(6)? as f64 / 255.0
            } else {
                1.0
            },
        ))
    }
}

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}

/// The handset outline, lying horizontally (the "end call" orientation).
fn handset(cr: &Context) {
    cr.move_to(2.6, 13.6);
    cr.curve_to(2.6, 9.4, 5.2, 7.4, 8.2, 7.2);
    cr.line_to(15.8, 7.2);
    cr.curve_to(18.8, 7.4, 21.4, 9.4, 21.4, 13.6);
    cr.line_to(21.4, 15.4);
    cr.curve_to(21.4, 16.3, 20.7, 17.0, 19.8, 17.0);
    cr.line_to(17.4, 17.0);
    cr.curve_to(16.6, 17.0, 16.0, 16.4, 16.0, 15.6);
    cr.line_to(16.0, 14.4);
    cr.curve_to(16.0, 13.7, 15.5, 13.2, 14.8, 13.1);
    cr.line_to(9.2, 13.1);
    cr.curve_to(8.5, 13.2, 8.0, 13.7, 8.0, 14.4);
    cr.line_to(8.0, 15.6);
    cr.curve_to(8.0, 16.4, 7.4, 17.0, 6.6, 17.0);
    cr.line_to(4.2, 17.0);
    cr.curve_to(3.3, 17.0, 2.6, 16.3, 2.6, 15.4);
    cr.close_path();
}

fn microphone(cr: &Context) {
    rounded_rect(cr, 9.2, 2.8, 5.6, 11.4, 2.8);
    cr.stroke().ok();
    cr.move_to(5.6, 11.2);
    cr.arc(12.0, 11.2, 6.4, PI, 0.0);
    cr.stroke().ok();
    cr.move_to(12.0, 17.6);
    cr.line_to(12.0, 20.8);
    cr.move_to(8.6, 21.0);
    cr.line_to(15.4, 21.0);
    cr.stroke().ok();
}

impl Icon {
    /// Draws the icon into the current Cairo context, centred in a
    /// `size`×`size` square at the origin.
    pub fn draw(&self, cr: &Context, size: f64, color: Rgba) {
        cr.save().ok();
        cr.scale(size / 24.0, size / 24.0);
        cr.set_source_rgba(color.0, color.1, color.2, color.3);
        cr.set_line_width(1.8);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);

        match self {
            Icon::Phone => {
                cr.translate(12.0, 12.0);
                cr.rotate(-3.0 * PI / 4.0);
                cr.scale(0.92, 0.92);
                cr.translate(-12.0, -12.0);
                handset(cr);
                cr.stroke().ok();
            }
            Icon::PhoneDown => {
                cr.translate(12.0, 12.6);
                cr.scale(0.92, 0.92);
                cr.translate(-12.0, -12.0);
                handset(cr);
                cr.stroke().ok();
            }
            Icon::Mic => microphone(cr),
            Icon::MicOff => {
                microphone(cr);
                cr.move_to(4.2, 4.2);
                cr.line_to(19.8, 19.8);
                cr.stroke().ok();
            }
            Icon::Laptop => {
                rounded_rect(cr, 4.6, 5.0, 14.8, 10.4, 1.6);
                cr.stroke().ok();
                cr.move_to(2.4, 18.8);
                cr.line_to(21.6, 18.8);
                cr.stroke().ok();
            }
            Icon::Smartphone => {
                rounded_rect(cr, 7.4, 2.6, 9.2, 18.8, 2.2);
                cr.stroke().ok();
                cr.move_to(10.8, 18.4);
                cr.line_to(13.2, 18.4);
                cr.stroke().ok();
            }
            Icon::Dialpad => {
                for (x, y) in [
                    (7.0, 5.4),
                    (12.0, 5.4),
                    (17.0, 5.4),
                    (7.0, 10.4),
                    (12.0, 10.4),
                    (17.0, 10.4),
                    (7.0, 15.4),
                    (12.0, 15.4),
                    (17.0, 15.4),
                    (12.0, 20.2),
                ] {
                    cr.new_sub_path();
                    cr.arc(x, y, 1.35, 0.0, 2.0 * PI);
                    cr.fill().ok();
                }
            }
            Icon::History => {
                cr.new_sub_path();
                cr.arc(12.0, 12.0, 8.6, 0.0, 2.0 * PI);
                cr.stroke().ok();
                cr.move_to(12.0, 7.2);
                cr.line_to(12.0, 12.0);
                cr.line_to(15.2, 14.0);
                cr.stroke().ok();
            }
            Icon::Contacts => {
                cr.new_sub_path();
                cr.arc(12.0, 8.4, 3.7, 0.0, 2.0 * PI);
                cr.stroke().ok();
                cr.move_to(4.8, 20.4);
                cr.curve_to(4.8, 16.4, 8.0, 14.0, 12.0, 14.0);
                cr.curve_to(16.0, 14.0, 19.2, 16.4, 19.2, 20.4);
                cr.stroke().ok();
            }
            Icon::Backspace => {
                cr.move_to(9.0, 5.4);
                cr.line_to(19.6, 5.4);
                cr.curve_to(20.4, 5.4, 21.0, 6.0, 21.0, 6.8);
                cr.line_to(21.0, 17.2);
                cr.curve_to(21.0, 18.0, 20.4, 18.6, 19.6, 18.6);
                cr.line_to(9.0, 18.6);
                cr.line_to(2.8, 12.0);
                cr.close_path();
                cr.stroke().ok();
                cr.move_to(12.4, 9.6);
                cr.line_to(17.2, 14.4);
                cr.move_to(17.2, 9.6);
                cr.line_to(12.4, 14.4);
                cr.stroke().ok();
            }
            Icon::ChevronDown => {
                cr.move_to(6.4, 9.4);
                cr.line_to(12.0, 15.0);
                cr.line_to(17.6, 9.4);
                cr.stroke().ok();
            }
            Icon::ChevronUp => {
                cr.move_to(6.4, 14.6);
                cr.line_to(12.0, 9.0);
                cr.line_to(17.6, 14.6);
                cr.stroke().ok();
            }
            Icon::Search => {
                cr.new_sub_path();
                cr.arc(10.6, 10.6, 6.2, 0.0, 2.0 * PI);
                cr.stroke().ok();
                cr.move_to(15.2, 15.2);
                cr.line_to(20.4, 20.4);
                cr.stroke().ok();
            }
            Icon::Settings => {
                for (y, knob) in [(7.0, 9.0), (12.0, 15.0), (17.0, 10.5)] {
                    cr.move_to(4.0, y);
                    cr.line_to(20.0, y);
                    cr.stroke().ok();
                    cr.new_sub_path();
                    cr.arc(knob, y, 2.1, 0.0, 2.0 * PI);
                    cr.fill().ok();
                }
            }
            Icon::Close => {
                cr.move_to(6.2, 6.2);
                cr.line_to(17.8, 17.8);
                cr.move_to(17.8, 6.2);
                cr.line_to(6.2, 17.8);
                cr.stroke().ok();
            }
            Icon::Bluetooth => {
                cr.move_to(7.0, 7.6);
                cr.line_to(17.0, 16.4);
                cr.line_to(12.0, 21.0);
                cr.line_to(12.0, 3.0);
                cr.line_to(17.0, 7.6);
                cr.line_to(7.0, 16.4);
                cr.stroke().ok();
            }
            Icon::Transfer => {
                cr.move_to(4.0, 8.6);
                cr.line_to(19.0, 8.6);
                cr.move_to(15.6, 5.2);
                cr.line_to(19.0, 8.6);
                cr.line_to(15.6, 12.0);
                cr.move_to(20.0, 15.4);
                cr.line_to(5.0, 15.4);
                cr.move_to(8.4, 12.0);
                cr.line_to(5.0, 15.4);
                cr.line_to(8.4, 18.8);
                cr.stroke().ok();
            }
            Icon::CallIncoming | Icon::CallMissed => {
                cr.move_to(17.0, 6.6);
                cr.line_to(7.0, 16.6);
                cr.move_to(7.0, 10.2);
                cr.line_to(7.0, 16.6);
                cr.line_to(13.4, 16.6);
                cr.stroke().ok();
            }
            Icon::CallOutgoing => {
                cr.move_to(7.0, 17.0);
                cr.line_to(17.0, 7.0);
                cr.move_to(17.0, 13.4);
                cr.line_to(17.0, 7.0);
                cr.line_to(10.6, 7.0);
                cr.stroke().ok();
            }
            Icon::Info => {
                cr.new_sub_path();
                cr.arc(12.0, 12.0, 8.6, 0.0, 2.0 * PI);
                cr.stroke().ok();
                cr.move_to(12.0, 11.0);
                cr.line_to(12.0, 16.2);
                cr.stroke().ok();
                cr.new_sub_path();
                cr.arc(12.0, 7.8, 1.1, 0.0, 2.0 * PI);
                cr.fill().ok();
            }
            Icon::Refresh => {
                cr.new_sub_path();
                cr.arc(12.0, 12.0, 7.6, -0.3 * PI, 1.25 * PI);
                cr.stroke().ok();
                cr.move_to(15.6, 3.4);
                cr.line_to(18.6, 6.4);
                cr.line_to(14.8, 8.4);
                cr.stroke().ok();
            }
            Icon::Check => {
                cr.move_to(5.0, 12.6);
                cr.line_to(10.0, 17.4);
                cr.line_to(19.0, 7.0);
                cr.stroke().ok();
            }
        }
        cr.restore().ok();
    }

    /// Renders the icon to ARGB32 pixels (A, R, G, B per pixel, as the
    /// StatusNotifierItem specification requires), optionally on a rounded
    /// coloured tile.
    pub fn to_argb(&self, size: i32, foreground: Rgba, tile: Option<Rgba>) -> (i32, i32, Vec<u8>) {
        let mut surface =
            cairo::ImageSurface::create(cairo::Format::ARgb32, size, size).expect("image surface");
        let cr = cairo::Context::new(&surface).expect("cairo context");
        if let Some(tile) = tile {
            cr.set_source_rgba(tile.0, tile.1, tile.2, tile.3);
            let inset = size as f64 * 0.06;
            rounded_rect(
                &cr,
                inset,
                inset,
                size as f64 - 2.0 * inset,
                size as f64 - 2.0 * inset,
                size as f64 * 0.26,
            );
            cr.fill().ok();
        }
        let icon_size = if tile.is_some() {
            size as f64 * 0.62
        } else {
            size as f64 * 0.86
        };
        cr.translate(
            (size as f64 - icon_size) / 2.0,
            (size as f64 - icon_size) / 2.0,
        );
        self.draw(&cr, icon_size, foreground);
        // The context must let go of the surface before its pixels can be read.
        drop(cr);
        surface.flush();
        let stride = surface.stride() as usize;
        let data = surface.data().expect("surface data");
        let mut out = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size as usize {
            for x in 0..size as usize {
                let i = y * stride + x * 4;
                // Cairo's ARGB32 is premultiplied and native-endian.
                let pixel = u32::from_ne_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
                let a = (pixel >> 24) & 0xff;
                // Fully transparent pixels carry no colour.
                let straight = |channel: u32| (channel * 255).checked_div(a).unwrap_or(0);
                let (r, g, b) = (
                    straight((pixel >> 16) & 0xff),
                    straight((pixel >> 8) & 0xff),
                    straight(pixel & 0xff),
                );
                out.extend_from_slice(&[a as u8, r as u8, g as u8, b as u8]);
            }
        }
        (size, size, out)
    }
}

/// A small drawing area that shows one icon.
#[derive(Clone)]
pub struct IconView {
    area: gtk::DrawingArea,
    icon: Rc<Cell<Icon>>,
    color: Rc<Cell<Rgba>>,
    size: i32,
}

impl IconView {
    pub fn new(icon: Icon, size: i32, color: Rgba) -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_width(size);
        area.set_content_height(size);
        area.set_halign(gtk::Align::Center);
        area.set_valign(gtk::Align::Center);
        let view = Self {
            area,
            icon: Rc::new(Cell::new(icon)),
            color: Rc::new(Cell::new(color)),
            size,
        };
        let icon_cell = view.icon.clone();
        let color_cell = view.color.clone();
        view.area.set_draw_func(move |_, cr, width, height| {
            let side = width.min(height).max(1) as f64;
            cr.translate((width as f64 - side) / 2.0, (height as f64 - side) / 2.0);
            icon_cell.get().draw(cr, side, color_cell.get());
        });
        view
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    pub fn set_icon(&self, icon: Icon) {
        if self.icon.get() != icon {
            self.icon.set(icon);
            self.area.queue_draw();
        }
    }

    pub fn set_color(&self, color: Rgba) {
        if self.color.get() != color {
            self.color.set(color);
            self.area.queue_draw();
        }
    }

    pub fn size(&self) -> i32 {
        self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_without_panicking() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 48, 48).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        let icons = [
            Icon::Phone,
            Icon::PhoneDown,
            Icon::Mic,
            Icon::MicOff,
            Icon::Laptop,
            Icon::Smartphone,
            Icon::Dialpad,
            Icon::History,
            Icon::Contacts,
            Icon::Backspace,
            Icon::ChevronDown,
            Icon::ChevronUp,
            Icon::Search,
            Icon::Settings,
            Icon::Close,
            Icon::Bluetooth,
            Icon::Transfer,
            Icon::CallIncoming,
            Icon::CallOutgoing,
            Icon::CallMissed,
            Icon::Info,
            Icon::Refresh,
            Icon::Check,
        ];
        for icon in icons {
            cr.save().unwrap();
            icon.draw(&cr, 48.0, Rgba::WHITE);
            cr.restore().unwrap();
        }
    }

    #[test]
    fn rendered_pixels_are_opaque_where_the_icon_is() {
        let (w, h, data) = Icon::Phone.to_argb(32, Rgba::WHITE, Some(Rgba::GREEN));
        assert_eq!((w, h), (32, 32));
        assert_eq!(data.len(), 32 * 32 * 4);
        // The corner outside the rounded tile is transparent.
        assert_eq!(data[3], 0);
        // The tile is green where the glyph does not cover it …
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] == 255 && p[2] > p[1] + 60 && p[2] > p[3] + 60),
            "no green tile pixel"
        );
        // … and the glyph itself is white.
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] == 255 && p[1] > 240 && p[2] > 240 && p[3] > 240),
            "no white glyph pixel"
        );
    }

    #[test]
    fn colours_parse_from_hex() {
        assert_eq!(Rgba::from_hex("#FFFFFF"), Some(Rgba::WHITE));
        assert_eq!(Rgba::from_hex("#000000"), Some(Rgba::BLACK));
        assert_eq!(Rgba::from_hex("#16C784"), Some(Rgba::GREEN));
        assert_eq!(Rgba::from_hex("#E84C5B"), Some(Rgba::RED));
        assert_eq!(
            Rgba::from_hex("#00000080").map(|c| c.3),
            Some(128.0 / 255.0)
        );
        assert_eq!(Rgba::from_hex("16C784"), None);
        assert_eq!(Rgba::from_hex("#12345"), None);
    }
}
