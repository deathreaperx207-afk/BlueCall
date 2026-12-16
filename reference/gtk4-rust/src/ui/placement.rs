//! Pure geometry for the floating controller.

use crate::config::Position;

/// A rectangle in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && x < self.right() as f64
            && y >= self.y as f64
            && y < self.bottom() as f64
    }
}

/// Where the controller's outer window (card plus shadow padding) goes.
///
/// `monitor` is the whole output, `work_area` the part not covered by panels.
/// Margins are measured from the work area's edges.
pub fn window_origin(
    monitor: Rect,
    work_area: Rect,
    position: Position,
    size: (i32, i32),
    margin_horizontal: i32,
    margin_vertical: i32,
) -> (i32, i32) {
    let (width, height) = size;
    let x = match position {
        Position::BottomRight | Position::TopRight => work_area.right() - width - margin_horizontal,
        Position::BottomLeft | Position::TopLeft => work_area.x + margin_horizontal,
    };
    let y = match position {
        Position::BottomRight | Position::BottomLeft => {
            work_area.bottom() - height - margin_vertical
        }
        Position::TopRight | Position::TopLeft => work_area.y + margin_vertical,
    };
    // Never leave the monitor, whatever the panel layout reports.
    let x = x.clamp(monitor.x, (monitor.right() - width).max(monitor.x));
    let y = y.clamp(monitor.y, (monitor.bottom() - height).max(monitor.y));
    (x, y)
}

/// Margins to give a layer-shell surface that is anchored to `position`.
///
/// Layer-shell margins are measured from the output edges, so the part of the
/// output covered by a panel has to be added.
pub fn layer_margins(
    monitor: Rect,
    work_area: Rect,
    position: Position,
    margin_horizontal: i32,
    margin_vertical: i32,
) -> (i32, i32, i32, i32) {
    let left = work_area.x - monitor.x + margin_horizontal;
    let right = monitor.right() - work_area.right() + margin_horizontal;
    let top = work_area.y - monitor.y + margin_vertical;
    let bottom = monitor.bottom() - work_area.bottom() + margin_vertical;
    match position {
        Position::BottomRight => (0, bottom, 0, right),
        Position::BottomLeft => (0, bottom, left, 0),
        Position::TopRight => (top, 0, 0, right),
        Position::TopLeft => (top, 0, left, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }
    }

    #[test]
    fn bottom_right_uses_the_work_area() {
        let work = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1036, // a 44 px panel at the bottom
        };
        let (x, y) = window_origin(monitor(), work, Position::BottomRight, (360, 120), 24, 24);
        assert_eq!(x, 1920 - 360 - 24);
        assert_eq!(y, 1036 - 120 - 24);
    }

    #[test]
    fn other_corners_and_secondary_monitors() {
        let second = Rect {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
        };
        let work = Rect {
            x: 1920,
            y: 40,
            width: 2560,
            height: 1400,
        };
        assert_eq!(
            window_origin(second, work, Position::TopLeft, (100, 50), 10, 10),
            (1930, 50)
        );
        assert_eq!(
            window_origin(second, work, Position::BottomLeft, (100, 50), 10, 10),
            (1930, 1440 - 50 - 10)
        );
        assert_eq!(
            window_origin(second, work, Position::TopRight, (100, 50), 10, 10),
            (1920 + 2560 - 100 - 10, 50)
        );
    }

    #[test]
    fn the_window_never_leaves_the_monitor() {
        // A work area larger than the monitor must not push the card outside.
        let huge = Rect {
            x: -500,
            y: -500,
            width: 5000,
            height: 5000,
        };
        let (x, y) = window_origin(monitor(), huge, Position::BottomRight, (400, 500), 30, 30);
        assert_eq!((x, y), (1920 - 400, 1080 - 500));
        // A card larger than the monitor is pinned to the top-left corner.
        let (x, y) = window_origin(
            monitor(),
            monitor(),
            Position::BottomRight,
            (3000, 2000),
            0,
            0,
        );
        assert_eq!((x, y), (0, 0));
    }

    #[test]
    fn layer_margins_add_the_panel_thickness() {
        let work = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1036,
        };
        // (top, bottom, left, right)
        assert_eq!(
            layer_margins(monitor(), work, Position::BottomRight, 24, 24),
            (0, 44 + 24, 0, 24)
        );
        let docked = Rect {
            x: 80,
            y: 40,
            width: 1760,
            height: 960,
        };
        assert_eq!(
            layer_margins(monitor(), docked, Position::TopLeft, 20, 20),
            (40 + 20, 0, 80 + 20, 0)
        );
        assert_eq!(
            layer_margins(monitor(), docked, Position::TopRight, 20, 20),
            (40 + 20, 0, 0, 80 + 20)
        );
        assert_eq!(
            layer_margins(monitor(), docked, Position::BottomLeft, 20, 20),
            (0, 80 + 20, 80 + 20, 0)
        );
    }

    #[test]
    fn rect_helpers() {
        let r = Rect {
            x: 10,
            y: 20,
            width: 100,
            height: 50,
        };
        assert_eq!(r.right(), 110);
        assert_eq!(r.bottom(), 70);
        assert!(r.contains(10.0, 20.0));
        assert!(r.contains(109.9, 69.9));
        assert!(!r.contains(110.0, 60.0));
        assert!(!r.contains(9.9, 60.0));
    }
}
