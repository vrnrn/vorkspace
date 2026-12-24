//! What VoiceOver hears for events that arrive between frames.

#[test]
fn an_input_request_between_frames_is_spoken_once() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, session) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            let chat = shell.sessions.get(&session).unwrap().clone();
            let title = chat.update(cx, |chat, _| {
                chat.request_approval_for_test("request", "Run tests?");
                chat.summary.title.clone()
            });
            shell.notification_session_changed(session, cx);
            shell.notification_session_changed(session, cx);
            assert_eq!(
                shell.notification_state.spoken,
                [format!("{title} needs your input: Run tests?")]
            );
        })
        .unwrap();
}

#[test]
fn a_request_in_a_visible_conversation_never_doubles_as_a_toast() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, session) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, window, cx| {
            let chat = shell.sessions.get(&session).unwrap().clone();
            chat.update(cx, |chat, _| {
                chat.request_approval_for_test("request", "Run tests?")
            });
            // The conversation is on screen in an active window, but the
            // keyboard is elsewhere: its inline card already asks.
            shell.window.active = true;
            window.blur(cx);
            shell.notification_session_changed(session, cx);
            shell.sync_notices(cx);
            assert!(shell.notification_state.approvals.read(cx).is_empty());
            // Away from the window, the toast is how the request reaches you.
            shell.window.active = false;
            shell.sync_notices(cx);
            assert!(!shell.notification_state.approvals.read(cx).is_empty());
        })
        .unwrap();
}

#[test]
fn scrolling_a_split_pane_onscreen_replaces_its_approval_toast() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, hidden, focused) = crate::shell::tests::same_project_window(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(vorkui::px(700.), vorkui::px(800.)));
    window
        .update(visual, |shell, w, cx| {
            shell.open(focused, w, cx);
            shell
                .workspace
                .place(hidden, focused, vorkspace_model::pane_layout::Edge::Right);
            shell.workspace.open(focused);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.notice_session_visible(hidden, cx));
            shell.sessions[&hidden].update(cx, |chat, _| {
                chat.request_approval_for_test("request", "Run tests?");
            });
            shell.window.active = true;
            shell.notification_session_changed(hidden, cx);
            shell.sync_notices(cx);
            assert!(!shell.notification_state.approvals.read(cx).is_empty());
        })
        .unwrap();

    let scroll = visual.debug_bounds("pane-scroll-right").unwrap();
    // One click moves 70% of the viewport. The pane fits after the second.
    visual.simulate_click(scroll.center(), Default::default());
    visual.simulate_click(scroll.center(), Default::default());
    visual.refresh().unwrap();
    window
        .update(visual, |shell, _, cx| {
            assert!(
                shell.notice_session_visible(hidden, cx),
                "viewport {:?}, canvas {:?}, offset {:?}, panes {:?}",
                shell.panes.viewport.get(),
                shell.panes.bounds.get(),
                shell.panes.scroll.offset(),
                shell.workspace.layout(focused).leaves(),
            );
            shell.window.active = true;
            shell.sync_notices(cx);
            assert!(shell.notification_state.approvals.read(cx).is_empty());
        })
        .unwrap();
}

#[test]
fn releasing_one_chat_updates_pending_notices_without_waiting_for_render() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, first, second) = crate::shell::tests::same_project_window(cx);
    window
        .update(cx, |shell, _, cx| {
            for id in [first, second] {
                shell.sessions[&id].update(cx, |chat, _| {
                    chat.request_approval_for_test("shared-request", "Run tests?");
                });
                shell.notification_session_changed(id, cx);
            }
            assert_eq!(shell.notification_state.badge, 2);
            shell.release_live_session(first, cx);
            assert_eq!(shell.notification_state.badge, 1);
            assert!(
                shell
                    .notification_state
                    .pending_input_sessions
                    .contains(&second)
            );
            assert!(
                !shell
                    .notification_state
                    .pending_input_sessions
                    .contains(&first)
            );
        })
        .unwrap();
}
