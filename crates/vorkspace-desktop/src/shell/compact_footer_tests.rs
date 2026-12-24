//! Compact rail resources and Settings share the same footer.
use super::*;
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle, size};

fn shell(cx: &mut TestAppContext) -> (tempfile::TempDir, WindowHandle<Shell>) {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Mutex::new(
        Store::test(&directory.path().join("native.sqlite")).unwrap(),
    ));
    cx.update(|cx| {
        crate::shell::bind_keys(cx);
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(store, Vec::new(), String::new(), None, cx))
        })
        .unwrap()
    });
    (directory, window)
}

fn settle(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    });
    visual.run_until_parked();
}

fn near(a: Pixels, b: Pixels) {
    assert!((a - b).abs() <= px(0.7), "{a:?} != {b:?}");
}

#[test]
fn compact_footer_centers_controls_through_zoom_and_expansion() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_directory, window) = shell(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(1400.), px(1000.)));
    for scale in [75, 100, 150] {
        window
            .update(visual, |shell, _, cx| {
                shell.workspace.preferences.ui_scale = scale;
                shell.workspace.project_rail_open = false;
                shell.workspace.preferences.collapsed_project_rail = "compact".into();
                shell.invalidate_chrome(cx);
                cx.notify();
            })
            .unwrap();
        settle(visual);
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        let settings = visual.debug_bounds("classic-rail-settings").unwrap();
        near(settings.center().x, rail.center().x);
        near(settings.size.width, px(32.));
        near(settings.size.height, px(32.));
        let running = visual.debug_bounds("running-work-button").unwrap();
        near(running.center().x, rail.center().x);
        near(running.size.width, px(32.));
        near(running.size.height, px(32.));
        near(settings.top() - running.bottom(), px(4.));
        window
            .update(visual, |shell, _, cx| shell.toggle_project_rail(cx))
            .unwrap();
        settle(visual);
        let settings = visual.debug_bounds("classic-rail-settings").unwrap();
        let running = visual.debug_bounds("running-work-button").unwrap();
        let rail = visual.debug_bounds("classic-project-rail").unwrap();
        near(settings.left() - rail.left(), px(8.));
        near(rail.right() - running.right(), px(8.));
        near(running.left() - settings.right(), px(4.));
        near(running.center().y, settings.center().y);
        near(running.size.width, px(32.));
        near(running.size.height, settings.size.height);
    }
}

fn activate(visual: &mut VisualTestContext, key: &str) {
    let keystroke = vorkui::Keystroke::parse(key).unwrap();
    visual.simulate_event(vorkui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
    });
    visual.simulate_event(vorkui::KeyUpEvent { keystroke });
    settle(visual);
}

#[test]
fn compact_footer_keeps_click_and_keyboard_activation() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_directory, window) = shell(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.project_rail_open = false;
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    visual.simulate_resize(size(px(1400.), px(1000.)));
    settle(visual);
    let running = visual.debug_bounds("running-work-button").unwrap();
    visual.simulate_click(running.center(), Default::default());
    settle(visual);
    window
        .update(visual, |shell, window, cx| {
            assert!(shell.resources.read(cx).is_open());
            shell
                .resources
                .update(cx, |monitor, cx| monitor.close(window, cx));
        })
        .unwrap();
    settle(visual);
    activate(visual, "space");
    window
        .update(visual, |shell, window, cx| {
            assert!(shell.resources.read(cx).is_open());
            shell
                .resources
                .update(cx, |monitor, cx| monitor.close(window, cx));
        })
        .unwrap();
    settle(visual);
    activate(visual, "tab");
    activate(visual, "enter");
    window
        .update(visual, |shell, _, _| {
            assert!(shell.pages.settings.is_some())
        })
        .unwrap();
}
