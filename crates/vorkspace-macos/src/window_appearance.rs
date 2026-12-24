//! The window owns desktop blur; the renderer owns its saved color and opacity.
use vorkui::{Window, WindowBackgroundAppearance};

pub fn install_dark_appearance() {
    use objc2_app_kit::{NSAppearance, NSAppearanceNameDarkAqua, NSApplication};
    if let Some(main) = objc2::MainThreadMarker::new() {
        let dark = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua });
        NSApplication::sharedApplication(main).setAppearance(dark.as_deref());
    }
}

pub fn apply_blur(window: &mut Window, radius: u32) {
    let applied = macos::set_blur(window, radius.min(100));
    // An AppKit material supplies a fallback if the requested native blur is unavailable.
    window.set_background_appearance(if applied || radius == 0 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Blurred
    });
}

mod macos {
    use super::*;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::OnceLock;

    type Connection = unsafe extern "C" fn() -> i32;
    type SetBlur = unsafe extern "C" fn(i32, i32, i32) -> i32;

    fn functions() -> Option<(Connection, SetBlur)> {
        static FUNCTIONS: OnceLock<Option<(Connection, SetBlur)>> = OnceLock::new();
        *FUNCTIONS.get_or_init(|| unsafe {
            let set = libc::dlsym(
                libc::RTLD_DEFAULT,
                c"CGSSetWindowBackgroundBlurRadius".as_ptr(),
            );
            let mut connection = libc::dlsym(
                libc::RTLD_DEFAULT,
                c"CGSDefaultConnectionForThread".as_ptr(),
            );
            if connection.is_null() {
                connection = libc::dlsym(libc::RTLD_DEFAULT, c"CGSMainConnectionID".as_ptr());
            }
            if set.is_null() || connection.is_null() {
                return None;
            }
            // These WindowServer entry points are optional. Missing support
            // keeps AppKit's blur.
            Some((
                std::mem::transmute::<*mut libc::c_void, Connection>(connection),
                std::mem::transmute::<*mut libc::c_void, SetBlur>(set),
            ))
        })
    }

    pub(super) fn set_blur(window: &Window, radius: u32) -> bool {
        let Some((connection, set)) = functions() else {
            return false;
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return false;
        };
        // VorkUI owns the live content view and invokes this on the UI thread.
        let view = unsafe { &*handle.ns_view.as_ptr().cast::<NSView>() };
        let Some(native) = view.window() else {
            return false;
        };
        let id = native.windowNumber();
        let connection = unsafe { connection() };
        id > 0 && connection != 0 && unsafe { set(connection, id as i32, radius as i32) == 0 }
    }
}
