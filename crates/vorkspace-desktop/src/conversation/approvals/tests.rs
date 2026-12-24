use super::*;
use std::{sync::Mutex, time::Duration};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let summary = store.create("codex", "/tmp").unwrap();
    cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                view.loaded = true;
                view.summary.has_messages = true;
                view.set_running_for_test(true);
                view
            })
        })
        .unwrap()
    })
}

fn request(id: &str, can_remember: bool) -> Approval {
    Approval {
        id: id.into(),
        title: "Run a command?".into(),
        detail: "git status --short".into(),
        can_remember,
    }
}

#[test]
fn approval_shelf_slides_up_without_moving_the_composer_or_replaying_on_redraw() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    let input = visual.debug_bounds("composer-box").unwrap();
    window
        .update(visual, |view, _, cx| {
            view.approvals.clear();
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    window
        .update(visual, |view, _, cx| {
            view.approvals.push_back(request("first", true));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let start = visual.debug_bounds("approval-shelf").unwrap();
    assert!((start.top() - input.top()).abs() < px(1.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

    window
        .update(visual, |view, _, cx| {
            view.approval_ui.elapsed(Duration::from_millis(40));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let middle = visual.debug_bounds("approval-shelf").unwrap();
    assert!(middle.top() < start.top() - px(5.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

    window
        .update(visual, |view, _, cx| {
            view.approval_ui.elapsed(Duration::from_secs(1));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    let settled = visual.debug_bounds("approval-shelf").unwrap();
    assert!(settled.top() < middle.top() - px(5.));
    assert_eq!(settled.bottom(), input.top());
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
    window.update(visual, |_, _, cx| cx.notify()).unwrap();
    visual.refresh().unwrap();
    assert_eq!(visual.debug_bounds("approval-shelf").unwrap(), settled);
    vorkspace_ui::clock::use_test_clock(cx);
    window
        .update(visual, |view, _, cx| {
            view.approvals.clear();
            view.approvals.push_back(request("approval", true));
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("approval-shelf").unwrap().size.height > px(60.));
    assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
}

#[test]
fn approval_shelf_buttons_resolve_each_request_with_the_selected_decision() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = conversation(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let (send, receive) = std::sync::mpsc::channel();
    window
        .update(cx, |view, _, cx| {
            view.turn.connect_for_test(send);
            view.approvals.extend([
                request("once", true),
                request("session", true),
                request("denied", false),
            ]);
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    for (button, id) in [
        ("approval-allow", "once"),
        ("approval-session", "session"),
        ("approval-deny", "denied"),
    ] {
        if id == "denied" {
            assert!(visual.debug_bounds("approval-session").is_none());
        }
        vorkspace_ui::clock::settle_animations(window, visual);
        let bounds = visual.debug_bounds(button).unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        visual.refresh().unwrap();
        let control = receive.try_recv().unwrap();
        assert_eq!(control.id, id);
        assert!(matches!(
            (id, control.decision),
            ("once", Decision::Allow) | ("session", Decision::Session) | ("denied", Decision::Deny)
        ));
        assert!(receive.try_recv().is_err());
    }
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(visual.debug_bounds("approval-shelf").is_none());
    window
        .read_with(visual, |view, _| assert!(view.approvals.is_empty()))
        .unwrap();
}
