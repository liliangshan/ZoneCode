use super::{AppHandle, Uuid, resolve};
use std::{
    ffi::{CStr, CString, c_char},
    sync::OnceLock,
};

static APP: OnceLock<AppHandle> = OnceLock::new();
unsafe extern "C" {
    fn zc_install(callback: extern "C" fn(*const c_char, i32)) -> i32;
    fn zc_notify(id: *const c_char, title: *const c_char, body: *const c_char);
}

/// The native delegate returns only the opaque request identifier, never deserializes a navigation payload.
extern "C" fn response(key: *const c_char, clicked: i32) {
    if key.is_null() {
        return;
    }
    // SAFETY: the delegate retains the NSString through this call; copy the UUID before returning.
    let text = unsafe { CStr::from_ptr(key) };
    if let Some(app) = APP.get()
        && let Ok(s) = text.to_str()
        && let Ok(id) = Uuid::parse_str(s)
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || resolve(&handle, id, clicked == 1));
    }
}

pub(super) fn install(app: &AppHandle) {
    // SAFETY: setup runs once on the AppKit thread and the callback lives for the application lifetime.
    if unsafe { zc_install(response) } == 1 {
        let _ = APP.set(app.clone());
    }
}

pub(super) fn send(id: Uuid, title: &str, body: &str) -> bool {
    if APP.get().is_none() {
        return false;
    }
    let (Ok(id), Ok(title), Ok(body)) = (
        CString::new(id.to_string()),
        CString::new(title),
        CString::new(body),
    ) else {
        return false;
    };
    // SAFETY: the Objective-C bridge copies all three UTF-8 inputs before dispatching asynchronously.
    unsafe {
        zc_notify(id.as_ptr(), title.as_ptr(), body.as_ptr());
    }
    true
}
