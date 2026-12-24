use super::Forwarding;
use objc2::{MainThreadMarker, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSResponder, NSView};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ptr::{self, NonNull},
    rc::Rc,
};
use vorkui::Window;

/// A window-local monitor reaches VorkUI even when WKWebView is
/// AppKit's first responder. VorkUI still translates the original NSEvent, so
/// keyboard layouts and configured shortcuts use its normal matching rules.
pub(super) struct NativeKeys {
    monitor: Retained<AnyObject>,
}
impl NativeKeys {
    pub(super) fn new(window: &Window, forwarding: Rc<Forwarding>) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
        let native_window = view.window()?;
        let block = block2::RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            let original = event.as_ptr();
            let event = unsafe { event.as_ref() };
            if forwarding.native.get()
                || !event
                    .window(main)
                    .is_some_and(|w| ptr::eq(&*w, &*native_window))
            {
                return original;
            }
            let in_chord = forwarding
                .chord_deadline
                .get()
                .is_some_and(|until| std::time::Instant::now() < until);
            if !in_chord
                && !event.modifierFlags().intersects(
                    NSEventModifierFlags::Command
                        | NSEventModifierFlags::Control
                        | NSEventModifierFlags::Option
                        | NSEventModifierFlags::Function,
                )
            {
                return original;
            }
            let responder = native_window.firstResponder();
            if responder.as_ref().is_none_or(|r| {
                ptr::eq(
                    (&**r as *const NSResponder).cast::<()>(),
                    (&*view as *const NSView).cast::<()>(),
                )
            }) {
                return original;
            }
            forwarding.handled.set(false);
            forwarding.native.set(true);
            // VKSurface's ordinary key equivalent requires first-responder status.
            // Route through its translator without taking focus from the native child.
            let _: bool = unsafe { msg_send![&view, routeKey: event, down: true] };
            forwarding.native.set(false);
            if forwarding.handled.get() {
                ptr::null_mut()
            } else {
                original
            }
        });
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block)
        }?;
        Some(Self { monitor })
    }
}
impl Drop for NativeKeys {
    fn drop(&mut self) {
        unsafe { NSEvent::removeMonitor(&self.monitor) };
    }
}
