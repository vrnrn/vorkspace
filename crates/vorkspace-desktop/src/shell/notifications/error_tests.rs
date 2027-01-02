use super::*;
use vorkui::VisualTestContext;

#[test]
fn saving_history_with_an_open_file_cache_preserves_unsent_input() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let mut store = vorkspace_core::store::Store::open_vorkspace(&path).unwrap();
    let project = directory.path().to_string_lossy().to_string();
    let mut summary = store.create("codex", &project).unwrap();
    let id = summary.id;
    let mut history = vorkspace_core::transcript::Transcript::default();
    history.begin("user");
    history.append("Already saved history");
    store.write_rows(id, 0, &history.rows).unwrap();
    summary.has_messages = true;
    let mut workspace = Workspace::default();
    workspace.add_project(&project);
    workspace.open(id);
    let saved = serde_json::to_string(&workspace).unwrap();
    let store = Arc::new(Mutex::new(store));
    let db = store.clone();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(db, vec![summary], project, Some(saved), cx))
        })
        .unwrap()
    });
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            shell.sessions[&id].update(cx, |view, cx| {
                view.input.update(cx, |input, cx| {
                    input.set_text("Keep this unsent input".into(), cx)
                });
            });
        })
        .unwrap();
    visual.run_until_parked();
    visual.executor().advance_clock(Duration::from_millis(500));
    visual.run_until_parked();
    locked(&store)
        .unwrap()
        .write_rows(id, history.rows.len(), &[])
        .unwrap();
    // The attachment-cache owner creates its table on first startup.
    vorkspace_core::store::Store::open_vorkspace(&path)
        .unwrap()
        .start_attachment_cache()
        .unwrap();
    let from = history.begin("assistant");
    history.append("Answer saved while the window stayed open");
    locked(&store)
        .unwrap()
        .write_rows(id, from, &history.rows[from..])
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("app-error").is_none());
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(
                shell.sessions[&id].read(cx).input.read(cx).content,
                "Keep this unsent input"
            );
        })
        .unwrap();
    let reopened = vorkspace_core::store::Store::read_vorkspace(&path).unwrap();
    assert_eq!(reopened.load(id).unwrap().rows, history.rows);
    assert_eq!(
        reopened.composer_draft(id).unwrap().unwrap().payload["text"],
        "Keep this unsent input"
    );
}

#[test]
fn workspace_save_retries_the_latest_edit_and_only_asks_for_help_if_still_blocked() {
    for (edited, prolonged) in [(false, false), (true, false), (false, true)] {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, _, _) = crate::shell::tests::window(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let store = window
            .update(visual, |shell, _, _| shell.store.clone())
            .unwrap();
        locked(&store)
            .unwrap()
            .fail_setting_for_test(Some(("workspace", "SQLite error /private/storage")));
        let edit = |name: &str, visual: &mut VisualTestContext| {
            window
                .update(visual, |shell, _, cx| {
                    shell.workspace.preferences.profile_name = name.into();
                    shell.save_layout(cx);
                })
                .unwrap();
            visual.run_until_parked();
        };
        edit("Sam", visual);
        assert!(visual.debug_bounds("app-error").is_none());
        assert!(visual.debug_bounds("retry-workspace-save").is_none());
        if edited {
            edit("Jamie", visual);
        }
        if !prolonged {
            locked(&store).unwrap().fail_setting_for_test(None);
        }
        visual.executor().advance_clock(Duration::from_millis(300));
        visual.run_until_parked();
        assert!(visual.debug_bounds("app-error").is_none());
        if prolonged {
            let retry = visual.debug_bounds("retry-workspace-save").unwrap();
            locked(&store).unwrap().fail_setting_for_test(None);
            visual.simulate_click(retry.center(), Default::default());
            visual.run_until_parked();
        }
        assert!(visual.debug_bounds("retry-workspace-save").is_none());
        let saved = locked(&store).unwrap().ui_state().unwrap().unwrap();
        let saved: Workspace = serde_json::from_str(&saved).unwrap();
        assert_eq!(
            saved.preferences.profile_name,
            if edited { "Jamie" } else { "Sam" }
        );
    }
}

#[test]
fn error_cards_share_top_right_stack_and_dismiss_independently() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = crate::shell::tests::window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let body = visual.debug_bounds("main-pane-frame").unwrap();
    window
        .update(visual, |shell, _, cx| {
            shell.error = Some("Could not save workspace".into());
            shell
                .notification_state
                .file_error
                .update(cx, |notice, cx| {
                    notice.set_message(Some("Could not rename file".into()), cx);
                });
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let app = visual.debug_bounds("app-error").unwrap();
    let file = visual.debug_bounds("file-action-error").unwrap();
    let panel = visual.debug_bounds("task-panel-frame").unwrap();
    assert_eq!(app.top(), px(TITLE_BAR_HEIGHT + 12.));
    assert_eq!(app.right(), panel.left() - px(12.));
    assert_eq!(app.size.width, px(360.));
    assert_eq!(file.size.width, app.size.width);
    assert_eq!(file.right(), app.right());
    assert_eq!(file.top(), app.bottom() + px(8.));
    assert_eq!(visual.debug_bounds("main-pane-frame").unwrap(), body);

    let close = visual.debug_bounds("dismiss-error").unwrap();
    visual.simulate_click(close.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("app-error").is_none());
    assert_eq!(
        visual.debug_bounds("file-action-error").unwrap().top(),
        px(TITLE_BAR_HEIGHT + 12.)
    );

    let toggle = visual.debug_bounds("task-panel-toggle").unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("task-panel-frame").is_none());
    let viewport = window.update(visual, |_, w, _| w.viewport_size()).unwrap();
    let file = visual.debug_bounds("file-action-error").unwrap();
    assert_eq!(file.right(), viewport.width - px(12.));

    visual.simulate_resize(vorkui::size(px(300.), px(800.)));
    visual.run_until_parked();
    visual.refresh().unwrap();
    let file = visual.debug_bounds("file-action-error").unwrap();
    assert_eq!(file.left(), px(12.));
    assert_eq!(file.right(), px(288.));
    let close = visual.debug_bounds("dismiss-file-action-error").unwrap();
    visual.simulate_click(close.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("file-action-error").is_none());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.error.is_none());
            assert!(!shell.notification_state.file_error.read(cx).is_visible());
        })
        .unwrap();
}
