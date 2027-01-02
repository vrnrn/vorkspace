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
    let applied = window.set_background_blur(radius.min(100));
    // An AppKit material supplies a fallback if the requested native blur is unavailable.
    window.set_background_appearance(if applied || radius == 0 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Blurred
    });
}
