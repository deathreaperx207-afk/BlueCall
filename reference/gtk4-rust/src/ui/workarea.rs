//! Work-area discovery for the floating controller.
//!
//! The controller must stay clear of panels and docks. On Wayland that is the
//! compositor's job: a layer surface with an exclusive zone of 0 is placed
//! inside the area that panels leave free, so nothing has to be measured
//! here. On X11 the window manager publishes the work area as
//! `_NET_WORKAREA` on the root window; when it cannot be read the whole
//! monitor is used and the user's panel height setting applies instead.

use gtk::gdk;
use gtk::prelude::*;

use super::placement::Rect;

/// Where a work area came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkAreaSource {
    /// `_NET_WORKAREA` from the X server (or XWayland).
    NetWorkArea,
    /// No work-area information; the full monitor is assumed.
    MonitorGeometry,
}

impl WorkAreaSource {
    pub fn label(self) -> &'static str {
        match self {
            WorkAreaSource::NetWorkArea => "_NET_WORKAREA",
            WorkAreaSource::MonitorGeometry => "monitor geometry (no work-area data)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkArea {
    pub rect: Rect,
    pub source: WorkAreaSource,
}

impl WorkArea {
    pub fn of_monitor(monitor: Rect) -> Self {
        Self {
            rect: monitor,
            source: WorkAreaSource::MonitorGeometry,
        }
    }
}

/// The logical-pixel rectangle of a GDK monitor.
pub fn monitor_rect(monitor: &gdk::Monitor) -> Rect {
    let geometry = monitor.geometry();
    Rect {
        x: geometry.x(),
        y: geometry.y(),
        width: geometry.width(),
        height: geometry.height(),
    }
}

/// Reads `_NET_WORKAREA` for the monitor, if the X server (or XWayland) can be
/// reached and the published rectangle overlaps the monitor.
pub fn query(monitor: &gdk::Monitor) -> WorkArea {
    let fallback = monitor_rect(monitor);
    let scale = monitor.scale_factor().max(1);
    match read_net_workarea() {
        Some(area) => match_area(area, fallback, scale),
        None => WorkArea::of_monitor(fallback),
    }
}

/// The `_NET_WORKAREA` rectangle of the current virtual desktop.
///
/// Window managers publish one rectangle per virtual desktop, in device
/// pixels and spanning every monitor.
fn read_net_workarea() -> Option<Rect> {
    let display_name = std::env::var("DISPLAY").ok()?;
    if display_name.is_empty() {
        return None;
    }
    use x11rb::connection::Connection as _;
    let (connection, screen_num) = x11rb::connect(Some(&display_name)).ok()?;
    let root = connection.setup().roots[screen_num].root;
    let cardinals = |name: &[u8]| -> Option<Vec<u32>> {
        // Neither property is a predefined atom.
        let atom = x11rb::protocol::xproto::intern_atom(&connection, false, name)
            .ok()?
            .reply()
            .ok()?
            .atom;
        let reply = x11rb::protocol::xproto::get_property(
            &connection,
            false,
            root,
            atom,
            x11rb::protocol::xproto::AtomEnum::CARDINAL,
            0,
            1024,
        )
        .ok()?
        .reply()
        .ok()?;
        if reply.format != 32 {
            return None;
        }
        Some(
            reply
                .value
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_ne_bytes(*c))
                .collect(),
        )
    };
    let areas = cardinals(b"_NET_WORKAREA")?;
    let current = cardinals(b"_NET_CURRENT_DESKTOP")
        .and_then(|values| values.first().copied())
        .unwrap_or(0);
    pick_desktop(&areas, current)
}

/// The rectangle for `desktop` in a `_NET_WORKAREA` value, falling back to
/// the first desktop when the index is out of range.
fn pick_desktop(values: &[u32], desktop: u32) -> Option<Rect> {
    let rects = values.as_chunks::<4>().0;
    let r = rects.get(desktop as usize).or_else(|| rects.first())?;
    Some(Rect {
        x: i32::try_from(r[0]).ok()?,
        y: i32::try_from(r[1]).ok()?,
        width: i32::try_from(r[2]).ok()?,
        height: i32::try_from(r[3]).ok()?,
    })
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    (right > x && bottom > y).then_some(Rect {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

fn pixels(rect: Rect) -> i64 {
    i64::from(rect.width) * i64::from(rect.height)
}

/// The part of the desktop work area that lies on `monitor`, in logical
/// pixels.
///
/// X11 work areas are in device pixels; XWayland may report logical pixels
/// instead, depending on the compositor's scaling. The interpretation whose
/// overlap covers at least half of the monitor is used: a real work area
/// always does, and a logical-pixel rectangle read as device pixels never
/// does at scale 2 or more. Without such an overlap the whole monitor is
/// assumed.
fn match_area(area: Rect, monitor: Rect, scale: i32) -> WorkArea {
    let scale = scale.max(1);
    let device = Rect {
        x: monitor.x * scale,
        y: monitor.y * scale,
        width: monitor.width * scale,
        height: monitor.height * scale,
    };
    let covering =
        |bounds: Rect| intersect(area, bounds).filter(|part| 2 * pixels(*part) >= pixels(bounds));
    if let Some(part) = covering(device) {
        // Round inwards so the result never reaches under a panel.
        let x = (part.x + scale - 1) / scale;
        let y = (part.y + scale - 1) / scale;
        return WorkArea {
            rect: Rect {
                x,
                y,
                width: part.right() / scale - x,
                height: part.bottom() / scale - y,
            },
            source: WorkAreaSource::NetWorkArea,
        };
    }
    match covering(monitor) {
        Some(rect) if scale > 1 => WorkArea {
            rect,
            source: WorkAreaSource::NetWorkArea,
        },
        _ => WorkArea::of_monitor(monitor),
    }
}

/// A human-readable description of the monitors for diagnostics.
///
/// `with_work_area` adds the `_NET_WORKAREA` data used on X11; on Wayland the
/// compositor handles panels itself and the data would only mislead.
pub fn describe(monitors: &gtk::gio::ListModel, with_work_area: bool) -> String {
    let mut lines = Vec::new();
    for index in 0..monitors.n_items() {
        let Some(monitor) = monitors.item(index).and_downcast::<gdk::Monitor>() else {
            continue;
        };
        let name = monitor
            .connector()
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("monitor {index}"));
        let rect = monitor_rect(&monitor);
        let mut line = format!(
            "{name}: {}x{}+{}+{} scale {}",
            rect.width,
            rect.height,
            rect.x,
            rect.y,
            monitor.scale_factor(),
        );
        if with_work_area {
            let area = query(&monitor);
            line.push_str(&format!(
                " work area {}x{}+{}+{} ({})",
                area.rect.width,
                area.rect.height,
                area.rect.x,
                area.rect.y,
                area.source.label()
            ));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        "no monitors".to_string()
    } else {
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_bottom_panel_is_cut_from_a_single_monitor() {
        let monitor = rect(0, 0, 1920, 1080);
        let area = match_area(rect(0, 0, 1920, 1036), monitor, 1);
        assert_eq!(area.source, WorkAreaSource::NetWorkArea);
        assert_eq!(area.rect, rect(0, 0, 1920, 1036));
    }

    #[test]
    fn a_desktop_wide_area_is_clipped_to_each_monitor() {
        // Two monitors side by side with a panel along the bottom of both.
        let desktop = rect(0, 0, 3840, 1036);
        let left = match_area(desktop, rect(0, 0, 1920, 1080), 1);
        let right = match_area(desktop, rect(1920, 0, 1920, 1080), 1);
        assert_eq!(left.rect, rect(0, 0, 1920, 1036));
        assert_eq!(right.rect, rect(1920, 0, 1920, 1036));
        assert_eq!(right.source, WorkAreaSource::NetWorkArea);
    }

    #[test]
    fn device_pixel_areas_are_converted_to_logical_pixels() {
        let monitor = rect(0, 0, 1280, 800);
        // A 45 px (device) top panel: the odd edge rounds inwards.
        let area = match_area(rect(0, 45, 2560, 1555), monitor, 2);
        assert_eq!(area.source, WorkAreaSource::NetWorkArea);
        assert_eq!(area.rect, rect(0, 23, 1280, 777));
    }

    #[test]
    fn logical_pixel_areas_are_not_scaled_twice() {
        let monitor = rect(0, 0, 1280, 800);
        let area = match_area(rect(0, 0, 1280, 756), monitor, 2);
        assert_eq!(area.source, WorkAreaSource::NetWorkArea);
        assert_eq!(area.rect, rect(0, 0, 1280, 756));
    }

    #[test]
    fn an_area_that_misses_the_monitor_falls_back_to_its_geometry() {
        let monitor = rect(1920, 0, 1920, 1080);
        for stray in [rect(0, 0, 1920, 1036), rect(1920, 0, 1920, 100)] {
            let area = match_area(stray, monitor, 1);
            assert_eq!(area.source, WorkAreaSource::MonitorGeometry);
            assert_eq!(area.rect, monitor);
        }
    }

    #[test]
    fn the_current_desktop_selects_its_rectangle() {
        let values = [0, 0, 1920, 1036, 0, 44, 1920, 1036];
        assert_eq!(pick_desktop(&values, 1), Some(rect(0, 44, 1920, 1036)));
        // An out-of-range desktop index uses the first rectangle.
        assert_eq!(pick_desktop(&values, 7), Some(rect(0, 0, 1920, 1036)));
        assert_eq!(pick_desktop(&[0, 0, 1920], 0), None);
        assert_eq!(pick_desktop(&[0, 0, u32::MAX, 10], 0), None);
    }
}
