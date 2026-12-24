//! Sparkle owns verification, staged installation and relaunch. Development
//! bundles have no feed or framework and never check the production channel.
mod macos {
    use objc2::{
        msg_send,
        rc::Retained,
        runtime::{AnyClass, AnyObject},
    };
    use objc2_foundation::{NSBundle, NSString};

    pub(super) struct Updater {
        _framework: Retained<NSBundle>,
        _controller: Retained<AnyObject>,
    }
    impl vorkui::Global for Updater {}
    pub(super) fn start(cx: &mut vorkui::App) {
        let bundle = NSBundle::mainBundle();
        if bundle
            .objectForInfoDictionaryKey(&NSString::from_str("SUFeedURL"))
            .is_none()
        {
            return;
        }
        let path = format!(
            "{}/Contents/Frameworks/Sparkle.framework",
            bundle.bundlePath()
        );
        let Some(framework) = NSBundle::bundleWithPath(&NSString::from_str(&path)) else {
            return;
        };
        unsafe {
            if framework.loadAndReturnError().is_err() {
                return;
            }
            let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else {
                return;
            };
            let allocated: objc2::rc::Allocated<AnyObject> = msg_send![class, alloc];
            let controller: Option<Retained<AnyObject>> = msg_send![allocated, initWithStartingUpdater: true, updaterDelegate: std::ptr::null::<AnyObject>(), userDriverDelegate: std::ptr::null::<AnyObject>()];
            if let Some(controller) = controller {
                let updater: Retained<AnyObject> = msg_send![&controller, updater];
                // Sparkle may have a saved interval preference. Vorkspace owns the
                // one launch check, Sparkle still verifies and installs the release.
                let scheduled: bool = msg_send![&updater, automaticallyChecksForUpdates];
                if scheduled {
                    let _: () = msg_send![&updater, setAutomaticallyChecksForUpdates: false];
                }
                let can_check: bool = msg_send![&updater, canCheckForUpdates];
                if can_check {
                    let _: () = msg_send![&updater, checkForUpdatesInBackground];
                }
                cx.set_global(Updater {
                    _framework: framework,
                    _controller: controller,
                });
            }
        }
    }
}
pub fn start(cx: &mut vorkui::App) {
    macos::start(cx);
}
