//! C ABI used by the Qt application. The Rust runtime and all service actors
//! live in-process; this is not a daemon or a network bridge.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use crate::runtime::{RuntimeHandle, UiCommand};

static LAST_START_STATUS: AtomicI32 = AtomicI32::new(2);

pub struct BlueCallBackend {
    handle: Option<RuntimeHandle>,
}

impl Drop for BlueCallBackend {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            let _ = handle.commands.send(UiCommand::Shutdown);
            handle.runtime.shutdown_timeout(Duration::from_millis(900));
        }
    }
}

#[no_mangle]
pub extern "C" fn bluecall_backend_new() -> *mut BlueCallBackend {
    let result = std::panic::catch_unwind(|| RuntimeHandle::create());
    match result {
        Ok(Ok(handle)) => {
            LAST_START_STATUS.store(0, Ordering::Relaxed);
            Box::into_raw(Box::new(BlueCallBackend { handle: Some(handle) }))
        }
        Ok(Err(error)) => {
            LAST_START_STATUS.store(if error == "already running" { 1 } else { 2 }, Ordering::Relaxed);
            std::ptr::null_mut()
        }
        Err(_) => {
            LAST_START_STATUS.store(2, Ordering::Relaxed);
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "C" fn bluecall_backend_last_start_status() -> c_int {
    LAST_START_STATUS.load(Ordering::Relaxed)
}

#[no_mangle]
pub unsafe extern "C" fn bluecall_backend_send(
    backend: *mut BlueCallBackend,
    command_json: *const c_char,
) -> bool {
    if backend.is_null() || command_json.is_null() {
        return false;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: callers must pass a valid NUL-terminated string for this call.
        let input = unsafe { CStr::from_ptr(command_json) }.to_string_lossy();
        let Ok(command) = serde_json::from_str::<UiCommand>(&input) else {
            return false;
        };
        let handle = unsafe { &*backend };
        handle
            .handle
            .as_ref()
            .is_some_and(|runtime| runtime.commands.send(command).is_ok())
    }))
    .unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn bluecall_backend_snapshot(
    backend: *mut BlueCallBackend,
) -> *mut c_char {
    if backend.is_null() {
        return std::ptr::null_mut();
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handle = unsafe { &*backend };
        let Some(runtime) = handle.handle.as_ref() else {
            return std::ptr::null_mut();
        };
        let value = runtime
            .snapshot
            .lock()
            .map(|snapshot| snapshot.clone())
            .unwrap_or_else(|_| "{}".to_owned());
        CString::new(value)
            .map(CString::into_raw)
            .unwrap_or(std::ptr::null_mut())
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "C" fn bluecall_backend_free_string(value: *mut c_char) {
    if !value.is_null() {
        // SAFETY: `value` must be a pointer returned by `bluecall_backend_snapshot`.
        drop(unsafe { CString::from_raw(value) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn bluecall_backend_free(backend: *mut BlueCallBackend) {
    if !backend.is_null() {
        // SAFETY: `backend` must be returned by `bluecall_backend_new` exactly once.
        drop(unsafe { Box::from_raw(backend) });
    }
}
