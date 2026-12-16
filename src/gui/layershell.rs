//! Runtime-dlopen FFI for gtk4-layer-shell.
//!
//! Linking against gtk4-layer-shell at build time would hard-require the
//! development package on every build machine; instead we load
//! `libgtk4-layer-shell.so.N` at runtime and degrade gracefully when it is
//! absent (the C API is small and stable, so a hand-written binding is safe).

use glib::object::ObjectType;
use gtk4::glib;
use libloading::{Library, Symbol};
use std::ffi::CString;
use std::sync::OnceLock;

// GtkLayerShellLayer
const LAYER_TOP: i32 = 2;
// GtkLayerShellEdge
const EDGE_LEFT: i32 = 0;
const EDGE_RIGHT: i32 = 1;
const EDGE_TOP: i32 = 2;
// GtkLayerShellKeyboardMode
const KB_ON_DEMAND: i32 = 2;

type InitFn = unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject);
type SetLayerFn = unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject, layer: i32);
type SetAnchorFn =
    unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject, edge: i32, anchor: i32);
type SetMarginFn =
    unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject, edge: i32, margin: i32);
type SetKbModeFn = unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject, mode: i32);
type SetNamespaceFn =
    unsafe extern "C" fn(win: *mut glib::gobject_ffi::GObject, ns: *const std::os::raw::c_char);
type SetMonitorFn = unsafe extern "C" fn(
    win: *mut glib::gobject_ffi::GObject,
    monitor: *mut glib::gobject_ffi::GObject,
);

pub struct LayerShellLib {
    lib_name: String,
    _lib: Library,
    init: InitFn,
    set_layer: SetLayerFn,
    set_anchor: SetAnchorFn,
    set_margin: SetMarginFn,
    set_kb_mode: SetKbModeFn,
    set_namespace: SetNamespaceFn,
    set_monitor: Option<SetMonitorFn>,
}

unsafe impl Send for LayerShellLib {}
unsafe impl Sync for LayerShellLib {}

const CANDIDATES: &[&str] = &[
    "libgtk4-layer-shell.so.1",
    "libgtk4-layer-shell.so.0",
    "libgtk4-layer-shell.so",
];

/// Probe whether the library can be loaded (used by --diagnose).
pub fn probe() -> Result<String, String> {
    load().map(|l| l.lib_name.clone())
}

static LOADED: OnceLock<Result<&'static LayerShellLib, String>> = OnceLock::new();

/// Load the library once; the handle lives for the whole process.
pub fn load() -> Result<&'static LayerShellLib, String> {
    LOADED
        .get_or_init(|| match try_load() {
            Ok(lib) => Ok(Box::leak(Box::new(lib))),
            Err(e) => Err(e),
        })
        .clone()
}

fn try_load() -> Result<LayerShellLib, String> {
    let mut last_err = String::new();
    for name in CANDIDATES {
        unsafe {
            let lib = match Library::new(name) {
                Ok(l) => l,
                Err(e) => {
                    last_err = format!("{name}: {e}");
                    continue;
                }
            };
            let init: Symbol<InitFn> = match lib.get(b"gtk_layer_init_for_window") {
                Ok(s) => s,
                Err(e) => {
                    last_err = format!("{name}: missing gtk_layer_init_for_window: {e}");
                    continue;
                }
            };
            let init = *init;
            let set_layer: SetLayerFn = lib
                .get(b"gtk_layer_set_layer")
                .map(|s| *s)
                .map_err(|e| format!("{name}: {e}"))?;
            let set_anchor: SetAnchorFn = lib
                .get(b"gtk_layer_set_anchor")
                .map(|s| *s)
                .map_err(|e| format!("{name}: {e}"))?;
            let set_margin: SetMarginFn = lib
                .get(b"gtk_layer_set_margin")
                .map(|s| *s)
                .map_err(|e| format!("{name}: {e}"))?;
            let set_kb_mode: SetKbModeFn = lib
                .get(b"gtk_layer_set_keyboard_mode")
                .map(|s| *s)
                .map_err(|e| format!("{name}: {e}"))?;
            let set_namespace: SetNamespaceFn = lib
                .get(b"gtk_layer_set_namespace")
                .map(|s| *s)
                .map_err(|e| format!("{name}: {e}"))?;
            let set_monitor: Option<SetMonitorFn> =
                lib.get(b"gtk_layer_set_monitor").map(|s| *s).ok();

            let shim = LayerShellLib {
                lib_name: (*name).to_string(),
                _lib: lib,
                init,
                set_layer,
                set_anchor,
                set_margin,
                set_kb_mode,
                set_namespace,
                set_monitor,
            };
            return Ok(shim);
        }
    }
    Err(format!(
        "libgtk4-layer-shell not found ({last_err}); install it with: sudo dnf install gtk4-layer-shell"
    ))
}

impl LayerShellLib {
    /// Configure `window` as a top-layer overlay anchored per `position`.
    pub fn apply(
        &self,
        window: &gtk4::Window,
        monitor: Option<&gtk4::gdk::Monitor>,
        top_margin: i32,
        top_right: bool,
    ) {
        let ptr = window.as_ptr() as *mut glib::gobject_ffi::GObject;
        unsafe {
            (self.init)(ptr);
            (self.set_layer)(ptr, LAYER_TOP);
            if let Some(m) = monitor {
                if let Some(set_monitor) = self.set_monitor {
                    (set_monitor)(ptr, m.as_ptr() as *mut glib::gobject_ffi::GObject);
                }
            }
            (self.set_anchor)(ptr, EDGE_TOP, 1);
            if top_right {
                (self.set_anchor)(ptr, EDGE_RIGHT, 1);
            } else {
                (self.set_anchor)(ptr, EDGE_LEFT, 1);
                (self.set_anchor)(ptr, EDGE_RIGHT, 1);
            }
            (self.set_margin)(ptr, EDGE_TOP, top_margin);
            (self.set_kb_mode)(ptr, KB_ON_DEMAND);
            let ns = CString::new("bluecall").unwrap();
            (self.set_namespace)(ptr, ns.as_ptr());
        }
    }

    /// Update only the top margin (used by the slide-in animation).
    pub fn set_top_margin(&self, window: &gtk4::Window, margin: i32) {
        let ptr = window.as_ptr() as *mut glib::gobject_ffi::GObject;
        unsafe { (self.set_margin)(ptr, EDGE_TOP, margin) };
    }
}
