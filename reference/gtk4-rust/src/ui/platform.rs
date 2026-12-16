//! Small platform helpers the GTK4 bindings do not expose.
//!
//! GTK 4.24 no longer offers `gtk_window_set_keep_above()` and friends, so
//! the X11 floating window gets its EWMH hints set directly: skip-taskbar,
//! skip-pager and a zero user time through GDK's X11 entry points, and
//! "always on top" plus the notification window type through the X server.

use std::cell::OnceCell;
use std::os::raw::{c_int, c_ulong, c_void};

use gtk::glib::object::ObjectType;
use gtk::prelude::*;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageData, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _,
    EventMask, PropMode, CLIENT_MESSAGE_EVENT,
};
use x11rb::rust_connection::RustConnection;

extern "C" {
    fn gdk_x11_surface_get_xid(surface: *mut c_void) -> c_ulong;
    fn gdk_x11_surface_set_user_time(surface: *mut c_void, timestamp: c_ulong);
    fn gdk_x11_surface_set_skip_taskbar_hint(surface: *mut c_void, setting: c_int);
    fn gdk_x11_surface_set_skip_pager_hint(surface: *mut c_void, setting: c_int);
}

thread_local! {
    /// One X server connection for all window requests of the interface
    /// thread, opened the first time it is needed.
    static X11: OnceCell<Option<(RustConnection, usize)>> = const { OnceCell::new() };
}

fn with_x11<R>(request: impl FnOnce(&RustConnection, usize) -> R) -> Option<R> {
    X11.with(|cell| {
        cell.get_or_init(|| x11rb::connect(None).ok())
            .as_ref()
            .map(|(connection, screen)| request(connection, *screen))
    })
}

fn atom(connection: &RustConnection, name: &[u8]) -> Option<u32> {
    connection
        .intern_atom(false, name)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.atom)
}

/// The X11 window id of a GTK window (realising it if needed), or `None` on
/// other backends.
pub fn xid(window: &gtk::Window) -> Option<u64> {
    let is_x11 = gtk::prelude::WidgetExt::display(window).backend().is_x11();
    if !is_x11 {
        return None;
    }
    gtk::prelude::WidgetExt::realize(window);
    let surface = window.surface()?;
    let pointer = <gtk::gdk::Surface as ObjectType>::as_ptr(&surface).cast::<c_void>();
    // SAFETY: the surface is a live `GdkSurface` of the X11 backend.
    let xid = unsafe { gdk_x11_surface_get_xid(pointer) };
    (xid != 0).then_some(xid as u64)
}

/// Marks the window as a background notification: not in the taskbar or
/// pager, never focused, and always above ordinary windows.
///
/// Call before the window is shown (it realises the window); [`raise_above`]
/// re-applies the stacking hint once it is mapped.
pub fn apply_x11_hints(window: &gtk::Window) {
    let Some(xid) = xid(window) else {
        return;
    };
    let Some(surface) = window.surface() else {
        return;
    };
    let pointer = <gtk::gdk::Surface as ObjectType>::as_ptr(&surface).cast::<c_void>();
    // SAFETY: `xid` returned a window id, so this is a live X11 `GdkSurface`.
    unsafe {
        gdk_x11_surface_set_skip_taskbar_hint(pointer, 1);
        gdk_x11_surface_set_skip_pager_hint(pointer, 1);
        // A zero user time tells the window manager not to focus the window
        // when it appears.
        gdk_x11_surface_set_user_time(pointer, 0);
    }
    with_x11(|connection, _| {
        let (
            Some(state),
            Some(above),
            Some(skip_taskbar),
            Some(skip_pager),
            Some(window_type),
            Some(notification),
        ) = (
            atom(connection, b"_NET_WM_STATE"),
            atom(connection, b"_NET_WM_STATE_ABOVE"),
            atom(connection, b"_NET_WM_STATE_SKIP_TASKBAR"),
            atom(connection, b"_NET_WM_STATE_SKIP_PAGER"),
            atom(connection, b"_NET_WM_WINDOW_TYPE"),
            atom(connection, b"_NET_WM_WINDOW_TYPE_NOTIFICATION"),
        )
        else {
            return;
        };
        // 32-bit properties are sent as native-endian 4-byte values.
        let atoms = |values: &[u32]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect()
        };
        let window = xid as u32;
        let _ = connection.change_property(
            PropMode::REPLACE,
            window,
            state,
            AtomEnum::ATOM,
            32,
            3,
            &atoms(&[above, skip_taskbar, skip_pager]),
        );
        let _ = connection.change_property(
            PropMode::REPLACE,
            window,
            window_type,
            AtomEnum::ATOM,
            32,
            1,
            &atoms(&[notification]),
        );
        let _ = connection.flush();
    });
}

/// Moves an X11 window to a position given in logical pixels.
///
/// GTK 4.24 no longer has `gtk_window_move()`, so the request goes to the X
/// server directly; a window manager that honours `ConfigureRequest` (KWin
/// does) moves the window, and without a window manager it is placed exactly.
pub fn move_window(window: &gtk::Window, x: i32, y: i32) {
    let Some(xid) = xid(window) else {
        return;
    };
    let scale = window
        .surface()
        .map(|surface| surface.scale())
        .unwrap_or(1.0)
        .max(1.0);
    with_x11(|connection, _| {
        let _ = connection.configure_window(
            xid as u32,
            &ConfigureWindowAux {
                x: Some((f64::from(x) * scale).round() as i32),
                y: Some((f64::from(y) * scale).round() as i32),
                ..ConfigureWindowAux::default()
            },
        );
        let _ = connection.flush();
    });
}

/// Asks the window manager to keep an already mapped window above others.
pub fn raise_above(window: &gtk::Window) {
    let Some(xid) = xid(window) else {
        return;
    };
    with_x11(|connection, screen| {
        let (Some(state), Some(above)) = (
            atom(connection, b"_NET_WM_STATE"),
            atom(connection, b"_NET_WM_STATE_ABOVE"),
        ) else {
            return;
        };
        let Some(root) = connection.setup().roots.get(screen).map(|s| s.root) else {
            return;
        };
        let event = ClientMessageEvent {
            response_type: CLIENT_MESSAGE_EVENT,
            format: 32,
            sequence: 0,
            window: xid as u32,
            type_: state,
            data: ClientMessageData::from([1u32, above, 0, 0, 0]),
        };
        let _ = connection.send_event(
            false,
            root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        );
        let _ = connection.flush();
    });
}
