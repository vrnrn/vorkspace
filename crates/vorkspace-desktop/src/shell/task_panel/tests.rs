use super::*;
use vorkui::VisualTestContext;

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing control: {selector}"))
        .center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
}

#[test]
fn the_panel_follows_the_bot_in_view_and_floats_when_the_window_is_narrow() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, _, session) = super::super::tests::window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.set_sidebar_visible(false);
            shell.sessions[&session].update(cx, |view, _| view.summary.has_messages = true);
            shell.open(session, w, cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1440.), px(900.)));
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    let row = Box::leak(format!("rail-session-{session}").into_boxed_str());
    assert!(visual.debug_bounds("task-panel").is_some());
    assert!(visual.debug_bounds(row).is_some());
    assert!(
        visual.debug_bounds("task-panel-documents").is_none(),
        "the user's own tasks have no Bot documents"
    );

    window
        .update(visual, |shell, w, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(w, cx);
                bots.dismiss_settings(w, cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(window, visual);
    assert!(
        visual.debug_bounds(row).is_none(),
        "a Bot lists only the work it delegated"
    );
    click(visual, "task-panel-documents");
    assert!(visual.debug_bounds("bot-documents-empty").is_some());
    // The activity shortcut must switch to sessions even if the panel is open.
    window
        .update(visual, |shell, _, cx| shell.show_task_panel(cx))
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-documents-empty").is_none());
    assert!(visual.debug_bounds("rail-sessions").is_some());
    click(visual, "task-panel-settings");
    assert!(visual.debug_bounds("bot-settings-dialog").is_some());
    click(visual, "bot-settings-close");

    // One button closes and reopens it from the same place.
    let toggle = visual.debug_bounds("task-panel-toggle").unwrap();
    let panel = visual.debug_bounds("task-panel-frame").unwrap();
    assert_eq!(panel.right(), px(1440.));
    assert_eq!(
        panel.top(),
        px(TITLE_BAR_HEIGHT),
        "the title row is above it"
    );
    assert!(toggle.bottom() <= panel.top());
    click(visual, "task-panel-toggle");
    assert_eq!(visual.debug_bounds("task-panel-toggle").unwrap(), toggle);
    assert!(visual.debug_bounds("task-panel-frame").is_none());
    click(visual, "task-panel-toggle");
    assert!(visual.debug_bounds("task-panel-frame").is_some());

    // Closing the docked panel is remembered. A narrow window floats it.
    click(visual, "task-panel-toggle");
    assert!(visual.debug_bounds("task-panel").is_none());
    let chat = visual.debug_bounds("bot-chat-transcript").unwrap();
    visual.simulate_resize(vorkui::size(px(740.), px(800.)));
    visual.run_until_parked();
    assert!(visual.debug_bounds("task-panel").is_none());
    click(visual, "bot-face-open-island");
    let panel = visual.debug_bounds("task-panel").unwrap();
    assert!(panel.right() <= px(740.));
    assert!(chat.size.width > px(0.));
    click(visual, "task-panel-toggle");
    assert!(visual.debug_bounds("task-panel").is_none());
}
