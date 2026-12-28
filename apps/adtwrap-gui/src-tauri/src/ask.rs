//! A question in Windows' own message box where Cancel is the button Enter presses. The dialog
//! plugin always gives that to the first button, which would confirm by accident.

use std::ffi::c_void;

const MB_OKCANCEL: u32 = 0x0000_0001;
const MB_ICONWARNING: u32 = 0x0000_0030;
const MB_DEFBUTTON2: u32 = 0x0000_0100;
const IDOK: i32 = 1;

#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
}

/// Shows `text` with OK and Cancel over the main window, which waits for the answer; whether
/// OK was pressed. Cancel, Esc, closing the box and a box that cannot be shown are all no.
/// Not for the main thread.
pub fn ok_or_cancel(window: Option<&tauri::WebviewWindow>, title: &str, text: &str) -> bool {
    // A zero would end the text early and hide the rest of it.
    let wide = |s: &str| -> Vec<u16> {
        s.replace('\0', " ")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect()
    };
    let (title, text) = (wide(title), wide(text));
    let owner = window
        .and_then(|w| w.hwnd().ok())
        .map_or(std::ptr::null_mut(), |h| h.0);
    // SAFETY: both texts end with a zero and outlive the call, and the owner is null or a
    // window handle, which Windows checks.
    let pressed = unsafe {
        MessageBoxW(
            owner,
            text.as_ptr(),
            title.as_ptr(),
            MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2,
        )
    };
    pressed == IDOK
}
