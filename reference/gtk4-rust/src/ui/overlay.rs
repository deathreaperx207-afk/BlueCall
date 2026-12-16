//! The floating call controller: a compact pill at the bottom-right corner
//! that expands into a small phone-shaped card.
//!
//! The controller never takes keyboard focus and never opens the dialer. It
//! is driven entirely by [`Event`]s through a dispatch callback, so call
//! actions are never delayed by animation.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk;
use gtk::prelude::*;
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

use super::anim::{lerp, FrameClock, Spring};
use super::icons::{Icon, IconView, Rgba};
use super::placement::{layer_margins, window_origin, Rect};
use super::platform;
use super::theme;
use super::widgets::{
    avatar, circle_button, icon_button, label, labelled_button, on_click, TimerView,
};
use super::workarea::{self, WorkAreaSource};
use crate::config::{MonitorChoice, Position, Settings};
use crate::core::event::{Event, ToastKind};
use crate::core::model::AudioRoute;
use crate::core::state::{AppState, CallPhase, CallView};
use crate::core::time::Timestamp;

/// Callback used by the interface to send events to the application.
pub type Dispatch = Rc<dyn Fn(Event)>;

/// Which windowing mechanism the controller uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Wayland `zwlr_layer_shell_v1` (supported by KWin and other compositors).
    LayerShell,
    /// An ordinary undecorated, always-on-top X11 window.
    X11,
}

impl Backend {
    pub fn detect() -> Self {
        let wayland = gdk::Display::default()
            .map(|display| display.backend().is_wayland())
            .unwrap_or(false);
        if wayland && gtk4_layer_shell::is_supported() {
            Backend::LayerShell
        } else {
            Backend::X11
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Backend::LayerShell => "Wayland layer-shell",
            Backend::X11 => "X11 window",
        }
    }
}

#[derive(Clone)]
struct Placement {
    monitor: Rect,
    work_area: Rect,
    position: Position,
    margin_horizontal: i32,
    margin_vertical: i32,
    monitor_object: Option<gdk::Monitor>,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            monitor: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            work_area: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            position: Position::BottomRight,
            margin_horizontal: 24,
            margin_vertical: 24,
            monitor_object: None,
        }
    }
}

struct Anim {
    progress: Spring,
    appear: Spring,
    clock: FrameClock,
    tick: Option<gtk::TickCallbackId>,
    reduced_motion: bool,
    /// The controller is animating out and must be hidden when it settles.
    hiding: bool,
    /// Counts hide requests, so the deadline of one cannot end a later one.
    hide_serial: u32,
    visible: bool,
}

impl Anim {
    /// The controller is gone; the next call starts from the pill again.
    fn finish_hide(&mut self) {
        self.hiding = false;
        self.visible = false;
        self.appear.jump_to(0.0);
        self.progress.jump_to(0.0);
    }
}

/// Longest the exit animation may take before the controller's window is
/// unmapped regardless. The animation runs on frame ticks, which a compositor
/// stops sending to a surface it is not showing (a locked or sleeping screen).
const HIDE_DEADLINE: Duration = Duration::from_millis(1_500);

struct Pill {
    root: gtk::Box,
    avatar_slot: gtk::Box,
    title: gtk::Label,
    status: gtk::Label,
    ringing: gtk::Box,
    active: gtk::Box,
    expand_button: gtk::Button,
}

struct Expanded {
    root: gtk::Box,
    avatar_slot: gtk::Box,
    name: gtk::Label,
    number: gtk::Label,
    status: gtk::Label,
    timer: TimerView,
    waiting: gtk::Box,
    waiting_title: gtk::Label,
    controls: gtk::Box,
    mute_button: gtk::Button,
    mute_icon: IconView,
    mute_caption: gtk::Label,
    transfer_button: gtk::Button,
    transfer_icon: IconView,
    transfer_caption: gtk::Label,
    incoming: gtk::Box,
    end: gtk::Box,
    link_status: gtk::Label,
    link_icon: IconView,
}

/// Keys of the data last rendered, so avatars are only rebuilt on change.
#[derive(Default)]
struct Rendered {
    title: String,
    photo: Option<usize>,
}

/// A short message (a failed action, a hint) shown in place of the status
/// lines for a few seconds.
#[derive(Default)]
struct Notice {
    text: Option<String>,
    generation: u64,
    /// The regular texts to restore when the notice expires.
    pill_status: String,
    link_text: String,
}

/// The floating call controller.
pub struct FloatingController {
    window: gtk::Window,
    fixed: gtk::Fixed,
    card: gtk::Box,
    stack: gtk::Stack,
    radius: gtk::CssProvider,
    pill: Pill,
    expanded: Expanded,
    click_away: Option<gtk::Window>,
    anim: Rc<RefCell<Anim>>,
    placement: Rc<RefCell<Placement>>,
    rendered: RefCell<Rendered>,
    notice: Rc<RefCell<Notice>>,
    backend: Backend,
}

impl FloatingController {
    pub fn new(dispatch: Dispatch) -> Self {
        let backend = Backend::detect();
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_resizable(true);
        window.set_hide_on_close(true);
        window.set_focus_visible(false);
        window.add_css_class("blu-overlay");
        window.set_title(Some("BlueCall"));

        let fixed = gtk::Fixed::new();
        window.set_child(Some(&fixed));

        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("call-card");
        card.add_css_class("blu-root");
        card.set_overflow(gtk::Overflow::Hidden);
        card.set_size_request(theme::PILL_WIDTH, theme::PILL_HEIGHT);
        fixed.put(&card, theme::SHADOW_PAD as f64, theme::SHADOW_PAD as f64);

        // The corner radius animates with the card, so it lives in its own
        // stylesheet layered above the design system.
        let radius = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &radius,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }

        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        card.append(&stack);

        let pill = Self::build_pill(&dispatch);
        let expanded = Self::build_expanded(&dispatch);
        stack.add_named(&pill.root, Some("pill"));
        stack.add_named(&expanded.root, Some("card"));
        stack.set_visible_child_name("pill");

        let click_away =
            (backend == Backend::LayerShell).then(|| Self::build_click_away(&dispatch));

        let controller = Self {
            window,
            fixed,
            card,
            stack,
            radius,
            pill,
            expanded,
            click_away,
            anim: Rc::new(RefCell::new(Anim {
                progress: Spring::snappy(0.0),
                appear: Spring::snappy(0.0),
                clock: FrameClock::default(),
                tick: None,
                reduced_motion: false,
                hiding: false,
                hide_serial: 0,
                visible: false,
            })),
            placement: Rc::new(RefCell::new(Placement::default())),
            rendered: RefCell::new(Rendered::default()),
            notice: Rc::new(RefCell::new(Notice::default())),
            backend,
        };
        controller.apply_backend();
        controller
    }

    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// The controller's window (used by development screenshots).
    pub fn window(&self) -> &gtk::Window {
        &self.window
    }

    fn apply_backend(&self) {
        match self.backend {
            Backend::LayerShell => {
                self.window.init_layer_shell();
                self.window.set_namespace(Some("bluecall-call"));
                self.window.set_layer(Layer::Overlay);
                self.window.set_keyboard_mode(KeyboardMode::None);
                self.window.set_exclusive_zone(0);
                self.anchors(Position::BottomRight);
            }
            // The X11 hints need a realised window; they are applied the
            // first time the controller is shown so that an idle BlueCall
            // holds no window resources.
            Backend::X11 => {}
        }
    }

    fn anchors(&self, position: Position) {
        if self.backend != Backend::LayerShell {
            return;
        }
        for (edge, on) in [
            (
                Edge::Top,
                matches!(position, Position::TopLeft | Position::TopRight),
            ),
            (
                Edge::Bottom,
                matches!(position, Position::BottomLeft | Position::BottomRight),
            ),
            (
                Edge::Left,
                matches!(position, Position::TopLeft | Position::BottomLeft),
            ),
            (
                Edge::Right,
                matches!(position, Position::TopRight | Position::BottomRight),
            ),
        ] {
            self.window.set_anchor(edge, on);
        }
    }

    fn build_pill(dispatch: &Dispatch) -> Pill {
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        root.add_css_class("pill");
        root.set_size_request(theme::PILL_WIDTH, theme::PILL_HEIGHT);
        root.set_valign(gtk::Align::Center);

        let avatar_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        avatar_slot.set_valign(gtk::Align::Center);
        root.append(&avatar_slot);

        let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        let title = super::widgets::ellipsized_label("", "pill-title");
        let status = super::widgets::ellipsized_label("", "pill-status");
        text.append(&title);
        text.append(&status);
        root.append(&text);

        // Tapping the pill (anywhere but its buttons) expands it.
        {
            let on_text = dispatch.clone();
            on_click(&text, move |_, _| on_text(Event::OverlayToggleRequested));
            let on_avatar = dispatch.clone();
            on_click(&avatar_slot, move |_, _| {
                on_avatar(Event::OverlayToggleRequested)
            });
        }

        let ringing = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        ringing.set_valign(gtk::Align::Center);
        let (decline, _) = circle_button(Icon::PhoneDown, "small", "red");
        let (answer, _) = circle_button(Icon::Phone, "small", "green");
        {
            let on_decline = dispatch.clone();
            decline.connect_clicked(move |_| on_decline(Event::UserDecline));
            let on_answer = dispatch.clone();
            answer.connect_clicked(move |_| on_answer(Event::UserAnswer));
        }
        ringing.append(&decline);
        ringing.append(&answer);
        root.append(&ringing);

        let active = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        active.set_valign(gtk::Align::Center);
        let (expand_button, _) =
            icon_button(Icon::ChevronUp, 20, &["round", "small"], Rgba::SECONDARY);
        let (end_button, _) = circle_button(Icon::PhoneDown, "small", "red");
        {
            let on_expand_button = dispatch.clone();
            expand_button.connect_clicked(move |_| on_expand_button(Event::OverlayExpandRequested));
            let on_end_button = dispatch.clone();
            end_button.connect_clicked(move |_| on_end_button(Event::UserHangup));
        }
        active.append(&expand_button);
        active.append(&end_button);
        root.append(&active);

        Pill {
            root,
            avatar_slot,
            title,
            status,
            ringing,
            active,
            expand_button,
        }
    }

    fn build_expanded(dispatch: &Dispatch) -> Expanded {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("pane");
        root.set_size_request(theme::CARD_WIDTH, theme::CARD_HEIGHT);
        root.set_valign(gtk::Align::Center);
        root.set_halign(gtk::Align::Center);

        // Collapse control.
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        top.set_halign(gtk::Align::Center);
        top.set_margin_top(6);
        let (collapse, _) =
            icon_button(Icon::ChevronDown, 20, &["round", "small"], Rgba::SECONDARY);
        collapse.set_tooltip_text(Some("Collapse"));
        {
            let on_collapse = dispatch.clone();
            collapse.connect_clicked(move |_| on_collapse(Event::OverlayCollapseRequested));
        }
        top.append(&collapse);
        root.append(&top);

        let avatar_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        avatar_slot.set_halign(gtk::Align::Center);
        avatar_slot.set_margin_top(2);
        root.append(&avatar_slot);

        let name = label("", "card-title");
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        name.set_max_width_chars(22);
        name.set_margin_top(10);
        root.append(&name);

        let number = label("", "card-number");
        number.set_ellipsize(gtk::pango::EllipsizeMode::End);
        number.set_margin_top(2);
        root.append(&number);

        let status = label("", "card-status");
        status.set_margin_top(8);
        root.append(&status);
        let timer = TimerView::new("card-timer");
        timer.widget().set_margin_top(6);
        root.append(timer.widget());

        // Waiting call banner.
        let waiting = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        waiting.add_css_class("waiting-banner");
        waiting.set_margin_start(18);
        waiting.set_margin_end(18);
        waiting.set_margin_top(8);
        let waiting_title = super::widgets::ellipsized_label("", "row-title");
        let (w_answer, _) = circle_button(Icon::Phone, "small", "green");
        let (w_decline, _) = circle_button(Icon::PhoneDown, "small", "red");
        {
            let on_w_answer = dispatch.clone();
            w_answer.connect_clicked(move |_| on_w_answer(Event::UserAnswer));
            let on_w_decline = dispatch.clone();
            w_decline.connect_clicked(move |_| on_w_decline(Event::UserDecline));
        }
        let waiting_text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        waiting_text.set_valign(gtk::Align::Center);
        waiting_text.set_hexpand(true);
        let waiting_caption = super::widgets::ellipsized_label("Call waiting", "row-sub");
        waiting_text.append(&waiting_title);
        waiting_text.append(&waiting_caption);
        waiting.append(&waiting_text);
        waiting.append(&w_answer);
        waiting.append(&w_decline);
        root.append(&waiting);

        // Controls: mute and audio transfer. The card deliberately has no
        // keypad; tones are sent from the dialer's keypad during a call.
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 34);
        controls.set_halign(gtk::Align::Center);
        controls.set_margin_top(14);
        let (mute_cell, mute_button, mute_icon, mute_caption) =
            labelled_button(Icon::Mic, "Mute", "surface");
        let (transfer_cell, transfer_button, transfer_icon, transfer_caption) =
            labelled_button(Icon::Smartphone, "To phone", "surface");
        {
            let on_mute_button = dispatch.clone();
            mute_button.connect_clicked(move |_| on_mute_button(Event::UserMuteToggled));
            let on_transfer_button = dispatch.clone();
            transfer_button
                .connect_clicked(move |_| on_transfer_button(Event::UserTransferToggled));
        }
        controls.append(&mute_cell);
        controls.append(&transfer_cell);
        root.append(&controls);

        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_vexpand(true);
        root.append(&spacer);

        // Bottom actions.
        let incoming = gtk::Box::new(gtk::Orientation::Horizontal, 34);
        incoming.set_halign(gtk::Align::Center);
        let (decline, _) = circle_button(Icon::PhoneDown, "large", "red");
        decline.set_tooltip_text(Some("Decline"));
        let (answer, _) = circle_button(Icon::Phone, "large", "green");
        answer.set_tooltip_text(Some("Answer"));
        {
            let on_decline = dispatch.clone();
            decline.connect_clicked(move |_| on_decline(Event::UserDecline));
            let on_answer = dispatch.clone();
            answer.connect_clicked(move |_| on_answer(Event::UserAnswer));
        }
        incoming.append(&decline);
        incoming.append(&answer);
        root.append(&incoming);

        let end = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        end.set_halign(gtk::Align::Center);
        let (end_button, _) = circle_button(Icon::PhoneDown, "large", "red");
        end_button.set_tooltip_text(Some("End call"));
        {
            let on_end_button = dispatch.clone();
            end_button.connect_clicked(move |_| on_end_button(Event::UserHangup));
        }
        end.append(&end_button);
        root.append(&end);

        let link = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        link.set_halign(gtk::Align::Center);
        link.set_margin_top(8);
        link.set_margin_bottom(10);
        let link_icon = IconView::new(Icon::Bluetooth, 14, Rgba::SECONDARY);
        let link_status = label("", "link-status");
        // Notices can be a sentence long; they wrap instead of widening the card.
        link_status.set_wrap(true);
        link_status.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        link_status.set_lines(2);
        link_status.set_ellipsize(gtk::pango::EllipsizeMode::End);
        link_status.set_max_width_chars(40);
        link_status.set_justify(gtk::Justification::Center);
        link.append(link_icon.widget());
        link.append(&link_status);
        root.append(&link);

        Expanded {
            root,
            avatar_slot,
            name,
            number,
            status,
            timer,
            waiting,
            waiting_title,
            controls,
            mute_button,
            mute_icon,
            mute_caption,
            transfer_button,
            transfer_icon,
            transfer_caption,
            incoming,
            end,
            link_status,
            link_icon,
        }
    }

    fn build_click_away(dispatch: &Dispatch) -> gtk::Window {
        let window = gtk::Window::new();
        window.set_decorated(false);
        window.set_hide_on_close(true);
        window.add_css_class("blu-overlay");
        window.set_title(Some("BlueCall"));
        let surface = gtk::Box::new(gtk::Orientation::Vertical, 0);
        window.set_child(Some(&surface));
        window.init_layer_shell();
        window.set_namespace(Some("bluecall-click-away"));
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        let dispatch = dispatch.clone();
        on_click(&surface, move |_, _| {
            dispatch(Event::OverlayCollapseRequested)
        });
        window
    }

    // ----------------------------------------------------------------- layout

    /// Applies the placement settings and (re)positions the controller.
    pub fn configure(&self, settings: &Settings) {
        let monitor = pick_monitor(&settings.monitor);
        let monitor_rect = monitor
            .as_ref()
            .map(workarea::monitor_rect)
            .unwrap_or_default();
        let mut work_area = monitor_rect;
        let mut have_work_area = false;
        match self.backend {
            // The compositor keeps a layer surface clear of panels by itself
            // unless it is told to ignore them (exclusive zone -1).
            Backend::LayerShell => {
                have_work_area = settings.respect_work_area;
                self.window
                    .set_exclusive_zone(if settings.respect_work_area { 0 } else { -1 });
            }
            Backend::X11 => {
                if let (Some(monitor), true) = (&monitor, settings.respect_work_area) {
                    let work = workarea::query(monitor);
                    work_area = work.rect;
                    have_work_area = work.source == WorkAreaSource::NetWorkArea;
                }
            }
        }
        if !have_work_area && settings.panel_offset > 0 {
            // Without work-area data the user's panel offset applies, on the
            // edge the controller sits at.
            let offset = settings.panel_offset.min(work_area.height - 1).max(0);
            work_area.height -= offset;
            if matches!(settings.position, Position::TopLeft | Position::TopRight) {
                work_area.y += offset;
            }
        }
        {
            let mut placement = self.placement.borrow_mut();
            placement.monitor = monitor_rect;
            placement.work_area = work_area;
            placement.position = settings.position;
            placement.margin_horizontal = settings.margin_horizontal;
            placement.margin_vertical = settings.margin_vertical;
            placement.monitor_object = monitor.clone();
        }
        self.anchors(settings.position);
        if let (Some(monitor), Some(away)) = (&monitor, &self.click_away) {
            away.set_monitor(Some(monitor));
        }
        self.apply_placement();
    }

    fn apply_placement(&self) {
        let placement = self.placement.borrow().clone();
        let pad = theme::SHADOW_PAD;
        let margin_h = (placement.margin_horizontal - pad).max(0);
        let margin_v = (placement.margin_vertical - pad).max(0);
        match self.backend {
            Backend::LayerShell => {
                if let Some(monitor) = &placement.monitor_object {
                    self.window.set_monitor(Some(monitor));
                }
                let (top, bottom, left, right) = layer_margins(
                    placement.monitor,
                    placement.work_area,
                    placement.position,
                    margin_h,
                    margin_v,
                );
                self.window.set_margin(Edge::Top, top);
                self.window.set_margin(Edge::Bottom, bottom);
                self.window.set_margin(Edge::Left, left);
                self.window.set_margin(Edge::Right, right);
            }
            Backend::X11 => {
                if !self.window.is_realized() {
                    return;
                }
                let (width, height) = self.card_size();
                let (x, y) = window_origin(
                    placement.monitor,
                    placement.work_area,
                    placement.position,
                    (width + 2 * pad, height + 2 * pad),
                    margin_h,
                    margin_v,
                );
                platform::move_window(&self.window, x, y);
            }
        }
    }

    fn card_size(&self) -> (i32, i32) {
        let t = self.anim.borrow().progress.value.clamp(0.0, 1.0);
        (
            lerp(theme::PILL_WIDTH as f64, theme::CARD_WIDTH as f64, t).round() as i32,
            lerp(theme::PILL_HEIGHT as f64, theme::CARD_HEIGHT as f64, t).round() as i32,
        )
    }

    // -------------------------------------------------------------- visibility

    /// Shows the controller (with an entrance animation unless motion is
    /// reduced) or starts its exit animation.
    pub fn set_visible(&self, visible: bool, reduced_motion: bool) {
        let mut anim = self.anim.borrow_mut();
        anim.reduced_motion = reduced_motion;
        if visible {
            let was_visible = anim.visible;
            if anim.hiding {
                // A new call cut the exit short. Whatever the card looked
                // like when the last call ended, this one starts as the pill.
                anim.progress.set_target(0.0);
            }
            anim.hiding = false;
            anim.visible = true;
            if !was_visible {
                anim.appear.jump_to(0.0);
            }
            anim.appear.set_target(1.0);
            drop(anim);
            if !was_visible {
                self.apply_frame(0.0);
            }
            if self.backend == Backend::X11 && !self.window.is_realized() {
                platform::apply_x11_hints(&self.window);
            }
            self.window.set_visible(true);
            self.apply_placement();
            if self.backend == Backend::X11 {
                platform::raise_above(&self.window);
            }
        } else {
            if !anim.visible {
                return;
            }
            anim.hiding = true;
            anim.hide_serial = anim.hide_serial.wrapping_add(1);
            let serial = anim.hide_serial;
            anim.appear.set_target(0.0);
            drop(anim);
            // Nothing catches the pointer on behalf of a controller that is
            // on its way out.
            self.set_outside_click_capture(false);
            let anim_cell = self.anim.clone();
            let window = self.window.clone();
            gtk::glib::timeout_add_local_once(HIDE_DEADLINE, move || {
                let mut anim = anim_cell.borrow_mut();
                if !anim.hiding || anim.hide_serial != serial {
                    return;
                }
                anim.finish_hide();
                drop(anim);
                window.set_visible(false);
            });
        }
        self.start_tick();
    }

    pub fn is_visible(&self) -> bool {
        self.anim.borrow().visible
    }

    /// Expands into the phone card or collapses back into the pill.
    pub fn set_expanded(&self, expanded: bool, reduced_motion: bool) {
        {
            let mut anim = self.anim.borrow_mut();
            anim.reduced_motion = reduced_motion;
            anim.progress.set_target(if expanded { 1.0 } else { 0.0 });
            if anim.reduced_motion {
                anim.progress.snap();
                anim.appear.snap();
            }
        }
        self.apply_frame(0.0);
        self.start_tick();
    }

    /// Maps or unmaps the full-screen surface that catches clicks outside the
    /// expanded card. `wanted` is derived from the application state after
    /// every event; a controller that is hidden, or on its way out, never
    /// catches the pointer.
    pub fn set_outside_click_capture(&self, wanted: bool) {
        let Some(away) = &self.click_away else {
            return;
        };
        let wanted = wanted && {
            let anim = self.anim.borrow();
            anim.visible && !anim.hiding
        };
        if away.is_visible() != wanted {
            away.set_visible(wanted);
        }
    }

    fn start_tick(&self) {
        let mut anim = self.anim.borrow_mut();
        if anim.tick.is_some() {
            return;
        }
        let anim_cell = self.anim.clone();
        let card = self.card.clone();
        let stack = self.stack.clone();
        let pill = self.pill.root.clone();
        let expanded = self.expanded.root.clone();
        let radius = self.radius.clone();
        let fixed = self.fixed.clone();
        let window = self.window.clone();
        let controller_backend = self.backend;
        let placement = self.placement.clone();
        let tick = self.card.add_tick_callback(move |_, _| {
            let dt = anim_cell.borrow().clock.tick();
            let mut anim = anim_cell.borrow_mut();
            if anim.reduced_motion {
                anim.progress.snap();
                anim.appear.snap();
            } else {
                anim.progress.step(dt);
                anim.appear.step(dt);
            }
            let moving = !anim.progress.is_settled() || !anim.appear.is_settled();
            let finished_hiding = anim.hiding && anim.appear.is_settled();
            if finished_hiding {
                anim.finish_hide();
            }
            let t = anim.progress.value.clamp(0.0, 1.0);
            let a = anim.appear.value.clamp(0.0, 1.0);
            drop(anim);

            let width = lerp(theme::PILL_WIDTH as f64, theme::CARD_WIDTH as f64, t).round() as i32;
            let height =
                lerp(theme::PILL_HEIGHT as f64, theme::CARD_HEIGHT as f64, t).round() as i32;
            card.set_size_request(width, height);
            // A window only grows on its own; ask for the size explicitly so
            // that it also shrinks back around the pill.
            window.set_default_size(
                width + 2 * theme::SHADOW_PAD,
                height + 2 * theme::SHADOW_PAD,
            );
            card.set_opacity(a);
            fixed.move_(
                &card,
                theme::SHADOW_PAD as f64,
                theme::SHADOW_PAD as f64 + (1.0 - a) * 14.0,
            );
            pill.set_opacity(1.0 - t);
            expanded.set_opacity(t);
            pill.set_visible(t < 0.999);
            expanded.set_visible(t > 0.001);
            stack.set_visible_child_name(if t < 0.5 { "pill" } else { "card" });
            let corner = lerp(theme::PILL_RADIUS as f64, theme::CARD_RADIUS as f64, t).round();
            radius.load_from_string(&format!(".call-card {{ border-radius: {corner}px; }}"));
            if controller_backend == Backend::X11 {
                let (x, y) = window_origin(
                    placement.borrow().monitor,
                    placement.borrow().work_area,
                    placement.borrow().position,
                    (
                        width + 2 * theme::SHADOW_PAD,
                        height + 2 * theme::SHADOW_PAD,
                    ),
                    (placement.borrow().margin_horizontal - theme::SHADOW_PAD).max(0),
                    (placement.borrow().margin_vertical - theme::SHADOW_PAD).max(0),
                );
                platform::move_window(&window, x, y);
            }
            if finished_hiding {
                window.set_visible(false);
            }
            if moving || finished_hiding {
                gtk::glib::ControlFlow::Continue
            } else {
                // The callback removes itself; forget it so a later
                // animation can start a new one.
                anim_cell.borrow_mut().tick = None;
                gtk::glib::ControlFlow::Break
            }
        });
        anim.tick = Some(tick);
    }

    fn apply_frame(&self, _dt: f64) {
        let t = self.anim.borrow().progress.value.clamp(0.0, 1.0);
        let (width, height) = self.card_size();
        self.card.set_size_request(width, height);
        self.window.set_default_size(
            width + 2 * theme::SHADOW_PAD,
            height + 2 * theme::SHADOW_PAD,
        );
        self.pill.root.set_opacity(1.0 - t);
        self.expanded.root.set_opacity(t);
        self.pill.root.set_visible(t < 0.999);
        self.expanded.root.set_visible(t > 0.001);
        self.stack
            .set_visible_child_name(if t < 0.5 { "pill" } else { "card" });
        let corner = lerp(theme::PILL_RADIUS as f64, theme::CARD_RADIUS as f64, t).round();
        self.radius
            .load_from_string(&format!(".call-card {{ border-radius: {corner}px; }}"));
    }

    // ------------------------------------------------------------------ render

    /// Renders the current call. Only widgets whose data changed are touched.
    pub fn update(&self, view: &CallView, state: &AppState, now: Timestamp) {
        let elapsed = view
            .active_since
            .map(|since| now.saturating_since(since).as_secs())
            .unwrap_or(0);
        let status_text = match view.phase {
            CallPhase::Ringing => "Incoming call".to_string(),
            CallPhase::Dialing => "Calling…".to_string(),
            CallPhase::Active => format!("Connected · {}", super::format_mm_ss(elapsed)),
            CallPhase::Held => format!("On hold · {}", super::format_mm_ss(elapsed)),
            CallPhase::Ended => {
                if state.ended.as_ref().is_some_and(|e| e.lost) {
                    "Call disconnected".to_string()
                } else {
                    "Call ended".to_string()
                }
            }
        };
        let ringing = view.phase == CallPhase::Ringing;
        let connected = matches!(view.phase, CallPhase::Active | CallPhase::Held);
        let ended = view.phase == CallPhase::Ended;

        // --- pill
        // A second caller is announced on the collapsed pill too.
        let pill_text = match &view.waiting {
            Some(waiting) => format!("Call waiting · {}", waiting.title),
            None => status_text.clone(),
        };
        let notice = {
            let mut notice = self.notice.borrow_mut();
            notice.pill_status = pill_text.clone();
            notice.text.clone()
        };
        self.pill.title.set_text(&view.title);
        self.pill
            .status
            .set_text(notice.as_deref().unwrap_or(&pill_text));
        self.pill.ringing.set_visible(ringing);
        self.pill.active.set_visible(!ringing && !ended);
        self.pill
            .expand_button
            .set_visible(connected || view.phase == CallPhase::Dialing);

        // --- expanded card
        self.expanded.name.set_text(&view.title);
        match &view.number {
            Some(number) => {
                self.expanded.number.set_text(number);
                self.expanded.number.set_visible(true);
            }
            None => self.expanded.number.set_visible(false),
        }
        self.expanded.status.set_visible(!connected);
        self.expanded.status.set_text(&status_text);
        self.expanded.timer.widget().set_visible(connected);
        if connected {
            self.expanded.timer.set_duration(elapsed);
        }
        self.expanded.incoming.set_visible(ringing);
        self.expanded.end.set_visible(!ringing && !ended);
        self.expanded.controls.set_visible(connected);

        // --- waiting call
        match &view.waiting {
            Some(waiting) => {
                self.expanded.waiting_title.set_text(&waiting.title);
                self.expanded.waiting.set_visible(true);
            }
            None => self.expanded.waiting.set_visible(false),
        }
        // The banner takes the avatar's place so the card keeps its size.
        self.expanded
            .avatar_slot
            .set_visible(view.waiting.is_none());

        // --- mute
        let mute = &state.mute;
        self.expanded.mute_button.set_sensitive(mute.available);
        self.expanded
            .mute_button
            .set_tooltip_text(mute.reason.as_deref());
        self.expanded
            .mute_icon
            .set_icon(if mute.muted { Icon::MicOff } else { Icon::Mic });
        self.expanded
            .mute_icon
            .set_color(if mute.muted { Rgba::BLACK } else { Rgba::WHITE });
        self.expanded
            .mute_caption
            .set_text(if mute.muted { "Unmute" } else { "Mute" });
        if mute.muted {
            self.expanded.mute_button.add_css_class("on");
        } else {
            self.expanded.mute_button.remove_css_class("on");
        }

        // --- transfer
        let transfer = &state.transfer;
        self.expanded
            .transfer_button
            .set_sensitive(transfer.supported && !transfer.busy);
        // The button names the action; the status line names where the
        // audio currently is.
        let (icon, caption, action) = if transfer.busy {
            (
                Icon::Transfer,
                match transfer.target {
                    Some(AudioRoute::Phone) => "To phone…",
                    Some(AudioRoute::Laptop) => "To laptop…",
                    _ => "Moving…",
                },
                None,
            )
        } else {
            match transfer.route {
                AudioRoute::Laptop => (
                    Icon::Smartphone,
                    "To phone",
                    Some("Transfer the call audio to the phone"),
                ),
                AudioRoute::Phone | AudioRoute::Unknown => (
                    Icon::Laptop,
                    "To laptop",
                    Some("Transfer the call audio to this laptop"),
                ),
            }
        };
        let tooltip = match (&transfer.reason, &transfer.last_error) {
            (Some(reason), _) => Some(reason.as_str()),
            (None, Some(error)) => Some(error.as_str()),
            _ => action,
        };
        self.expanded.transfer_button.set_tooltip_text(tooltip);
        self.expanded.transfer_icon.set_icon(icon);
        self.expanded.transfer_caption.set_text(caption);
        let on_phone = !transfer.busy && transfer.route == AudioRoute::Phone;
        if on_phone {
            self.expanded.transfer_button.add_css_class("on");
        } else {
            self.expanded.transfer_button.remove_css_class("on");
        }
        self.expanded
            .transfer_icon
            .set_color(if on_phone { Rgba::BLACK } else { Rgba::WHITE });

        // --- Bluetooth / HFP link status
        let link_text = if ended {
            String::new()
        } else if state.hfp_connected() {
            match (connected, transfer.route) {
                (true, AudioRoute::Laptop) => "HFP connected · Audio on laptop".to_string(),
                (true, AudioRoute::Phone) => "HFP connected · Audio on phone".to_string(),
                _ => "HFP connected".to_string(),
            }
        } else {
            state.link_status().label().to_string()
        };
        self.expanded
            .link_status
            .set_text(notice.as_deref().unwrap_or(&link_text));
        self.notice.borrow_mut().link_text = link_text;
        self.expanded.link_icon.set_color(if state.hfp_connected() {
            Rgba::GREEN
        } else {
            Rgba::SECONDARY
        });

        // --- avatars (rebuilt only when the identity changes)
        let photo = self.photo_key(state, view);
        let mut rendered = self.rendered.borrow_mut();
        if rendered.title != view.title || rendered.photo != photo {
            rendered.title = view.title.clone();
            rendered.photo = photo;
            replace_child(
                &self.pill.avatar_slot,
                avatar(40, &view.title, photo_bytes(state, view)),
            );
            replace_child(
                &self.expanded.avatar_slot,
                avatar(72, &view.title, photo_bytes(state, view)),
            );
        }
    }

    /// Shows a short message in the status lines (the controller has no
    /// separate toast surface), then restores the regular texts.
    pub fn toast(&self, message: &str, kind: ToastKind) {
        let generation = {
            let mut notice = self.notice.borrow_mut();
            notice.generation += 1;
            notice.text = Some(message.to_string());
            notice.generation
        };
        let class = match kind {
            ToastKind::Info => "info",
            ToastKind::Warning => "warning",
            ToastKind::Error => "error",
        };
        let labels = [self.pill.status.clone(), self.expanded.link_status.clone()];
        for label in &labels {
            for other in ["info", "warning", "error"] {
                label.remove_css_class(other);
            }
            label.add_css_class(class);
            label.set_text(message);
        }
        let notice = self.notice.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(3600), move || {
            let mut notice = notice.borrow_mut();
            if notice.generation != generation {
                return;
            }
            notice.text = None;
            for label in &labels {
                for other in ["info", "warning", "error"] {
                    label.remove_css_class(other);
                }
            }
            labels[0].set_text(&notice.pill_status);
            labels[1].set_text(&notice.link_text);
        });
    }

    fn photo_key(&self, state: &AppState, view: &CallView) -> Option<usize> {
        let photo = photo_bytes(state, view)?;
        Some(photo.as_ptr() as usize ^ photo.len())
    }
}

fn photo_bytes<'a>(state: &'a AppState, view: &CallView) -> Option<&'a [u8]> {
    let gateway = view.gateway.as_deref()?;
    let number = view.number.as_deref()?;
    let address = state.gateway_address(gateway)?;
    let contact = state.contacts.get(&address)?.store.match_number(number)?;
    contact.photo.as_deref()
}

fn replace_child(slot: &gtk::Box, child: impl IsA<gtk::Widget>) {
    while let Some(existing) = slot.first_child() {
        slot.remove(&existing);
    }
    slot.append(&child);
}

/// The monitor the controller should appear on.
///
/// "Automatic" uses the first monitor the desktop reports, which is the
/// primary one on KDE Plasma.
pub fn pick_monitor(choice: &MonitorChoice) -> Option<gdk::Monitor> {
    let display = gdk::Display::default()?;
    let monitors = display.monitors();
    let item = |index: u32| monitors.item(index).and_downcast::<gdk::Monitor>();
    let first = || item(0);
    match choice {
        MonitorChoice::Connector(name) => (0..monitors.n_items())
            .filter_map(item)
            .find(|m| m.connector().as_deref() == Some(name.as_str()))
            .or_else(first),
        MonitorChoice::Primary | MonitorChoice::Auto => first(),
    }
}
