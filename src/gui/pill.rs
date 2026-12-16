//! The Dynamic-Island-style floating call pill.
//!
//! Wayland + KWin: gtk4-layer-shell top-layer overlay (loaded at runtime).
//! Wayland without layer-shell: no overlay at all — we fall back to desktop
//! notifications instead of pretending a plain GTK window can float (per spec).
//! X11: undecorated, non-focusable window positioned above normal windows.

use super::layershell::{load, LayerShellLib};
use crate::config::{Config, PillPosition};
use crate::events::{Command, MuteState};
use crate::state::{CallerInfo, UiDirective};
use gtk4::glib;
use gtk4::glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::{gdk, DrawingArea, Image, Label};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ANIM_MS: u64 = 240;
const ENDED_HIDE_MS: u64 = 1600;
const PILL_W: i32 = 500;
const PILL_H: i32 = 104;

#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Hidden,
    Incoming,
    Active,
    Held,
    Ended,
}

struct PillUi {
    mode: Mode,
    call_path: String,
    caller: CallerInfo,
    muted: Option<MuteState>,
    started_at: Option<Instant>,
    overlay_dead: bool, // Wayland without layer-shell: notifications only
}

pub struct PillWindow {
    window: gtk4::Window,
    avatar: DrawingArea,
    name_label: Label,
    sub_label: Label,
    incoming_buttons: gtk4::Box,
    active_buttons: gtk4::Box,
    answer_btn: gtk4::Button,
    decline_btn: gtk4::Button,
    mute_btn: gtk4::Button,
    end_btn: gtk4::Button,
    layer: Option<&'static LayerShellLib>,
    ui: Arc<Mutex<PillUi>>,
    timer_id: Arc<Mutex<Option<glib::SourceId>>>,
    anim_id: Arc<Mutex<Option<glib::SourceId>>>,
    top_margin: i32,
    top_right: bool,
}

fn initials(caller: &CallerInfo) -> String {
    let name = caller.name.as_deref().unwrap_or("").trim();
    let parts: Vec<&str> = name.split_whitespace().collect();
    let s: String = match parts.len() {
        0 => String::new(),
        1 => parts[0].chars().take(2).collect(),
        _ => format!(
            "{}{}",
            parts[0].chars().next().unwrap_or('?'),
            parts[1].chars().next().unwrap_or('?')
        ),
    };
    s.to_uppercase()
}

fn avatar_hue(caller: &CallerInfo) -> (f64, f64, f64) {
    let seed = caller
        .display_name()
        .bytes()
        .fold(5381u64, |acc, b| acc.wrapping_mul(33).wrapping_add(b as u64));
    let hue = (seed % 360) as f64 / 360.0;
    // derive two pleasant purple/blue-leaning colors
    let (r, g, b) = hsl_to_rgb(hue, 0.45, 0.45);
    (r, g, b)
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |mut t: f64| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

pub const PILL_CSS: &str = r#"
.pill-window { background: transparent; }
.pill {
  background: linear-gradient(rgba(28,31,66,0.92), rgba(14,16,38,0.97));
  border-radius: 30px;
  border: 1px solid rgba(146,156,255,0.35);
  padding: 10px 16px 10px 12px;
  box-shadow: 0 10px 36px rgba(0,0,0,0.55);
}
.caller-name { color: #f3f5ff; font-size: 17px; font-weight: 700; }
.call-sub { color: rgba(196,204,244,0.9); font-size: 12px; }
.pill button {
  border-radius: 9999px;
  min-width: 50px;
  min-height: 50px;
  padding: 0px;
  margin-left: 8px;
  border: none;
  box-shadow: none;
}
.answer-btn { background: #34c759; color: #ffffff; }
.answer-btn:hover { background: #2db94f; }
.decline-btn, .end-btn { background: #ff453a; color: #ffffff; }
.decline-btn:hover, .end-btn:hover { background: #e6392f; }
.mute-btn { background: rgba(126,136,199,0.35); color: #e9ebff; }
.mute-btn.muted { background: #ff9f0a; color: #ffffff; }
.settings-title { font-size: 18px; font-weight: 700; color: #eef0ff; }
.status-line { color: #c9d0f5; font-size: 13px; }
.diag-text { font-family: monospace; font-size: 11px; }
"#;

impl PillWindow {
    pub fn new(
        config: &Config,
        cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
    ) -> Self {
        let window = gtk4::Window::new();
        window.set_decorated(false);
        window.set_resizable(false);
        window.add_css_class("pill-window");
        window.set_type_hint(gdk::SurfaceTypeHint::Dock);
        window.set_accept_focus(false);
        let _ = window.set_focus_on_map(false);

        let pill = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        pill.add_css_class("pill");
        pill.set_halign(gtk4::Align::Center);
        pill.set_valign(gtk4::Align::Start);
        pill.set_margin_start(14);
        pill.set_margin_end(14);

        // Avatar
        let avatar = DrawingArea::new();
        avatar.set_size_request(56, 56);
        avatar.set_valign(gtk4::Align::Center);

        // Text column
        let text_col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let name_label = Label::builder().css_classes(["caller-name"]).build();
        name_label.set_halign(gtk4::Align::Start);
        name_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let sub_label = Label::builder().css_classes(["call-sub"]).build();
        sub_label.set_halign(gtk4::Align::Start);
        sub_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        text_col.append(&name_label);
        text_col.append(&sub_label);

        // Buttons
        let incoming_buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let decline_btn = gtk4::Button::new();
        decline_btn.add_css_class("decline-btn");
        let d_icon = Image::from_icon_name(Some("call-stop-symbolic"));
        d_icon.set_pixel_size(22);
        decline_btn.set_child(Some(&d_icon));
        decline_btn.set_tooltip_text(Some("Decline"));

        let answer_btn = gtk4::Button::new();
        answer_btn.add_css_class("answer-btn");
        let a_icon = Image::from_icon_name(Some("call-start-symbolic"));
        a_icon.set_pixel_size(22);
        answer_btn.set_child(Some(&a_icon));
        answer_btn.set_tooltip_text(Some("Answer"));

        incoming_buttons.append(&decline_btn);
        incoming_buttons.append(&answer_btn);

        let active_buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        let mute_btn = gtk4::Button::new();
        mute_btn.add_css_class("mute-btn");
        let m_icon = Image::from_icon_name(Some("microphone-sensitivity-high-symbolic"));
        m_icon.set_pixel_size(22);
        mute_btn.set_child(Some(&m_icon));
        mute_btn.set_tooltip_text(Some("Mute microphone"));

        let end_btn = gtk4::Button::new();
        end_btn.add_css_class("end-btn");
        let e_icon = Image::from_icon_name(Some("call-stop-symbolic"));
        e_icon.set_pixel_size(22);
        end_btn.set_child(Some(&e_icon));
        end_btn.set_tooltip_text(Some("End call"));

        active_buttons.append(&mute_btn);
        active_buttons.append(&end_btn);

        pill.append(&avatar);
        pill.append(&text_col);
        pill.append(&incoming_buttons);
        pill.append(&active_buttons);

        window.set_child(Some(&pill));
        window.set_width_request(PILL_W);
        window.set_height_request(PILL_H);

        // Avatar drawing.
        let ui_shared = Arc::new(Mutex::new(PillUi {
            mode: Mode::Hidden,
            call_path: String::new(),
            caller: CallerInfo::empty(),
            muted: None,
            started_at: None,
            overlay_dead: false,
        }));
        {
            let ui = ui_shared.clone();
            avatar.set_draw_func(move |_area, cr, w, h| {
                let (initials, (r, g, b)) = {
                    let guard = ui.lock().expect("pill ui lock");
                    (
                        initials(&guard.caller),
                        avatar_hue(&guard.caller),
                    )
                };
                if let Err(_e) = draw_avatar(cr, w as f64, h as f64, &initials, r, g, b) {
                    // Ignore drawing errors; avatar is decorative.
                }
            });
        }

        // Backend selection.
        let layer = match display_backend() {
            Backend::Wayland => match load() {
                Ok(lib) => Some(lib),
                Err(e) => {
                    log_warn!("{e}");
                    log_warn!("falling back to desktop notifications only (no floating pill on Wayland)");
                    None
                }
            },
            Backend::X11 => None,
        };
        let overlay_dead = display_backend() == Backend::Wayland && layer.is_none();
        ui_shared.lock().expect("pill ui lock").overlay_dead = overlay_dead;

        let top_right = config.position == PillPosition::TopRight;
        let top_margin = config.top_margin;

        if let Some(lib) = layer {
            let monitor = pick_monitor();
            lib.apply(&window, monitor.as_ref(), top_margin, top_right);
        }

        // Wire buttons.
        let ui_click = ui_shared.clone();
        {
            let tx = cmd_tx.clone();
            answer_btn.connect_clicked(move |_| {
                if let Some(path) = ui_click.lock().expect("pill ui lock").call_path.clone() {
                    let _ = tx.send(Command::Answer { call_path: path });
                }
            });
        }
        {
            let tx = cmd_tx.clone();
            let ui = ui_shared.clone();
            decline_btn.connect_clicked(move |_| {
                let path = ui.lock().expect("pill ui lock").call_path.clone();
                let _ = tx.send(Command::Decline { call_path: path });
            });
        }
        {
            let tx = cmd_tx.clone();
            let ui = ui_shared.clone();
            end_btn.connect_clicked(move |_| {
                let path = ui.lock().expect("pill ui lock").call_path.clone();
                let _ = tx.send(Command::Hangup { call_path: path });
            });
        }
        {
            let tx = cmd_tx.clone();
            mute_btn.connect_clicked(move |_| {
                let _ = tx.send(Command::ToggleMute);
            });
        }

        let timer_id: Arc<Mutex<Option<glib::SourceId>>> = Arc::new(Mutex::new(None));
        let anim_id: Arc<Mutex<Option<glib::SourceId>>> = Arc::new(Mutex::new(None));

        let win = Self {
            window,
            avatar,
            name_label,
            sub_label,
            incoming_buttons,
            active_buttons,
            answer_btn,
            decline_btn,
            mute_btn,
            end_btn,
            layer,
            ui: ui_shared,
            timer_id,
            anim_id,
            top_margin,
            top_right,
        };
        win.set_mute_visual(MuteState::Off);
        win.incoming_buttons.set_visible(true);
        win.active_buttons.set_visible(false);
        win
    }

    fn stop_timers(&self) {
        if let Some(id) = self.timer_id.lock().expect("timer lock").take() {
            id.remove();
        }
        if let Some(id) = self.anim_id.lock().expect("anim lock").take() {
            id.remove();
        }
    }

    fn set_texts(&self, caller: &CallerInfo, sub: &str) {
        self.name_label.set_text(&caller.display_name());
        self.sub_label.set_text(sub);
        if let Some(num) = caller.display_number() {
            self.name_label.set_tooltip_text(Some(&num));
        } else {
            self.name_label.set_tooltip_text(None::<&str>);
        }
        self.avatar.queue_draw();
    }

    fn show_window_animated(&self) {
        self.stop_timers();
        self.window.set_opacity(0.0);
        if let Some(lib) = self.layer {
            lib.apply(&self.window, pick_monitor().as_ref(), self.top_margin, self.top_right);
            self.window.present();
            self.slide(lib);
        } else {
            // X11: position via geometry on the monitor under the pointer.
            let (x, y) = self.x11_position();
            let _ = self.window.parse_geometry(&format!("{PILL_W}x{PILL_H}+{x}+{y}"));
            self.window.present();
            self.fade_x11();
        }
    }

    fn slide(&self, lib: &'static LayerShellLib) {
        let target = self.top_margin;
        let window = self.window.clone();
        let anim_slot = self.anim_id.clone();
        let start = Instant::now();
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let t = start.elapsed().as_secs_f64() / (ANIM_MS as f64 / 1000.0);
            let t = t.clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t) * (1.0 - t); // ease-out
            let margin = target - ((1.0 - ease) * 36.0) as i32;
            lib.set_top_margin(&window, margin);
            window.set_opacity(ease);
            if t >= 1.0 {
                lib.set_top_margin(&window, target);
                window.set_opacity(1.0);
                *anim_slot.lock().expect("anim lock") = None;
                ControlFlow::Break
            } else {
                ControlFlow::Continue
            }
        });
        *self.anim_id.lock().expect("anim lock") = Some(id);
    }

    fn fade_x11(&self) {
        let window = self.window.clone();
        let anim_slot = self.anim_id.clone();
        let start = Instant::now();
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let t = start.elapsed().as_secs_f64() / (ANIM_MS as f64 / 1000.0);
            let t = t.clamp(0.0, 1.0);
            window.set_opacity(t);
            if t >= 1.0 {
                *anim_slot.lock().expect("anim lock") = None;
                ControlFlow::Break
            } else {
                ControlFlow::Continue
            }
        });
        *self.anim_id.lock().expect("anim lock") = Some(id);
    }

    fn x11_position(&self) -> (i32, i32) {
        let Some(display) = gdk::Display::default() else { return (100, self.top_margin) };
        let monitor = pick_monitor().unwrap_or_else(|| match display.monitor(0) {
            Some(m) => m,
            None => return (0, self.top_margin),
        });
        let geo = monitor.geometry();
        let x = geo.x() + (geo.width() - PILL_W) / 2;
        let y = geo.y() + self.top_margin;
        (x.max(0), y.max(0))
    }

    fn hide_window_animated(&self) {
        self.stop_timers();
        let window = self.window.clone();
        let anim_slot = self.anim_id.clone();
        let start = Instant::now();
        let id = glib::timeout_add_local(Duration::from_millis(16), move || {
            let t = start.elapsed().as_secs_f64() / (ANIM_MS as f64 / 1000.0);
            let t = t.clamp(0.0, 1.0);
            window.set_opacity(1.0 - t);
            if t >= 1.0 {
                window.hide();
                window.set_opacity(1.0);
                *anim_slot.lock().expect("anim lock") = None;
                ControlFlow::Break
            } else {
                ControlFlow::Continue
            }
        });
        *self.anim_id.lock().expect("anim lock") = Some(id);
    }

    pub fn set_mute_visual(&self, state: MuteState) {
        let icon_name = match state {
            MuteState::On => "microphone-sensitivity-muted-symbolic",
            _ => "microphone-sensitivity-high-symbolic",
        };
        let btn = &self.mute_btn;
        let icon = btn.child().and_then(|c| c.downcast::<Image>().ok());
        if let Some(icon) = icon {
            icon.set_from_icon_name(Some(icon_name));
        }
        btn.remove_css_class("muted");
        if matches!(state, MuteState::On) {
            btn.add_css_class("muted");
        }
        btn.set_sensitive(!matches!(state, MuteState::Unavailable));
        btn.set_tooltip_text(Some(match state {
            MuteState::On => "Microphone muted — click to unmute",
            MuteState::Off => "Click to mute the call microphone",
            MuteState::Unavailable => "HFP uplink not identified — mute disabled",
        }));
    }

    fn start_timer(&self) {
        let slot = self.timer_id.clone();
        if let Some(id) = slot.lock().expect("timer lock").take() {
            id.remove();
        }
        let sub = self.sub_label.clone();
        let ui = self.ui.clone();
        let id = glib::timeout_add_local(Duration::from_secs(1), move || {
            let started = ui.lock().expect("pill ui lock").started_at;
            match started {
                Some(t) => {
                    let secs = t.elapsed().as_secs();
                    sub.set_text(&format!("{:02}:{:02}", secs / 60, secs % 60));
                    ControlFlow::Continue
                }
                None => ControlFlow::Break,
            }
        });
        *slot.lock().expect("timer lock") = Some(id);
    }

    /// Apply a directive from the orchestrator.
    pub fn apply(&self, directive: UiDirective) {
        match directive {
            UiDirective::Nothing => {}
            UiDirective::Hide => {
                {
                    let mut ui = self.ui.lock().expect("pill ui lock");
                    ui.mode = Mode::Hidden;
                    ui.started_at = None;
                }
                if self.window.is_visible() {
                    self.hide_window_animated();
                }
            }
            UiDirective::ShowIncoming { call_path, caller, waiting } => {
                self.stop_timers();
                {
                    let mut ui = self.ui.lock().expect("pill ui lock");
                    if ui.overlay_dead {
                        return; // notifications handle it
                    }
                    ui.mode = Mode::Incoming;
                    ui.call_path = call_path;
                    ui.caller = caller.clone();
                    ui.started_at = None;
                }
                self.incoming_buttons.set_visible(true);
                self.active_buttons.set_visible(false);
                self.set_texts(&caller, if waiting { "Call waiting" } else { "Incoming call" });
                self.show_window_animated();
            }
            UiDirective::ShowActive { call_path, caller } => {
                self.stop_timers();
                {
                    let mut ui = self.ui.lock().expect("pill ui lock");
                    if ui.overlay_dead {
                        return;
                    }
                    ui.mode = Mode::Active;
                    ui.call_path = call_path;
                    ui.caller = caller.clone();
                    ui.started_at = Some(Instant::now());
                }
                self.incoming_buttons.set_visible(false);
                self.active_buttons.set_visible(true);
                self.set_texts(&caller, "00:00");
                self.start_timer();
                if !self.window.is_visible() {
                    self.show_window_animated();
                }
            }
            UiDirective::ShowHeld { call_path, caller } => {
                {
                    let mut ui = self.ui.lock().expect("pill ui lock");
                    if ui.overlay_dead {
                        return;
                    }
                    ui.mode = Mode::Held;
                    ui.call_path = call_path;
                    ui.caller = caller.clone();
                    ui.started_at = None;
                }
                self.incoming_buttons.set_visible(false);
                self.active_buttons.set_visible(true);
                self.set_texts(&caller, "On hold");
                if !self.window.is_visible() {
                    self.show_window_animated();
                }
            }
            UiDirective::ShowEnded { call_path, caller } => {
                self.stop_timers();
                {
                    let mut ui = self.ui.lock().expect("pill ui lock");
                    if ui.overlay_dead {
                        return;
                    }
                    ui.mode = Mode::Ended;
                    ui.call_path = call_path;
                    ui.caller = caller.clone();
                    ui.started_at = None;
                }
                self.incoming_buttons.set_visible(false);
                self.active_buttons.set_visible(false);
                self.set_texts(&caller, "Call ended");
                if !self.window.is_visible() {
                    self.show_window_animated();
                }
                // UI-side hide matches the orchestrator's Hide directive.
                let window = self.window.clone();
                let ui = self.ui.clone();
                let id = glib::timeout_add_local(Duration::from_millis(ENDED_HIDE_MS), move || {
                    let mode = ui.lock().expect("pill ui lock").mode.clone();
                    if mode == Mode::Ended {
                        window.hide();
                    }
                    ControlFlow::Break
                });
                *self.timer_id.lock().expect("timer lock") = Some(id);
            }
        }
    }

    /// Config changed: reposition.
    pub fn reposition(&self, config: &Config) {
        self.top_margin = config.top_margin;
        self.top_right = config.position == PillPosition::TopRight;
        if let Some(lib) = self.layer {
            lib.apply(&self.window, pick_monitor().as_ref(), self.top_margin, self.top_right);
        }
    }

    /// Test hook: is the underlying window visible?
    #[cfg(test)]
    pub fn is_visible_for_test(&self) -> bool {
        self.window.is_visible()
    }
}

enum Backend {
    Wayland,
    X11,
}

fn display_backend() -> Backend {
    // Prefer the actual GDK display class over session env vars.
    if let Some(display) = gdk::Display::default() {
        let name = display.type_().name();
        if name.contains("Wayland") {
            return Backend::Wayland;
        }
        if name.contains("X11") {
            return Backend::X11;
        }
    }
    match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => Backend::Wayland,
        _ => Backend::X11,
    }
}

/// The monitor under the pointer (fallback: primary).
fn pick_monitor() -> Option<gdk::Monitor> {
    let display = gdk::Display::default()?;
    if let Some(seat) = display.default_seat() {
        if let Some(pointer) = seat.pointer() {
            if let Some((x, y)) = pointer.position() {
                if let Some(m) = display.monitor_at_point(x as i32, y as i32) {
                    return Some(m);
                }
            }
        }
    }
    display.primary_monitor().or_else(|| display.monitor(0))
}

fn draw_avatar(
    cr: &gtk4::cairo::Context,
    w: f64,
    h: f64,
    initials: &str,
    r: f64,
    g: f64,
    b: f64,
) -> Result<(), Box<dyn std::error::Error>> {
    let cx = w / 2.0;
    let cy = h / 2.0;
    let radius = w.min(h) / 2.0 - 2.0;
    cr.set_source_rgba(r, g, b, 1.0);
    cr.arc(cx, cy, radius, 0.0, std::f64::consts::PI * 2.0);
    cr.fill()?;

    if initials.is_empty() {
        // Phone glyph fallback: a simple handset-ish circle.
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.9);
        cr.arc(cx, cy, radius * 0.45, 0.0, std::f64::consts::PI * 2.0);
        cr.stroke()?;
        return Ok(());
    }

    cr.set_source_rgba(1.0, 1.0, 1.0, 0.96);
    cr.select_font_face("Sans", gtk4::cairo::FontSlant::Normal, gtk4::cairo::FontWeight::Bold);
    cr.set_font_size(radius * 0.75);
    let te = cr.text_extents(initials)?;
    cr.move_to(
        cx - te.width() / 2.0 - te.x_bearing(),
        cy - te.height() / 2.0 - te.y_bearing(),
    );
    cr.show_text(initials)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CallerInfo;

    #[test]
    fn initials_logic() {
        let c = CallerInfo::empty().with_name(Some("Alice Morgan".into()));
        assert_eq!(initials(&c), "AM");
        let c = CallerInfo::empty().with_name(Some("Cher".into()));
        assert_eq!(initials(&c), "CH");
        let c = CallerInfo::empty().with_number(Some("+1555".into()));
        assert_eq!(initials(&c), "");
    }

    #[test]
    fn avatar_hue_deterministic() {
        let c = CallerInfo::empty().with_name(Some("Bob".into()));
        assert_eq!(avatar_hue(&c), avatar_hue(&c));
    }
}
