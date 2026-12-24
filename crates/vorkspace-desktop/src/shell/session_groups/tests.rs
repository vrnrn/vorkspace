use super::*;
use vorkui::{TestAppContext, WindowHandle};

#[test]
fn a_failed_pin_transaction_restores_both_durable_values() {
    let cx = &mut vorkui::TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().to_str().unwrap();
    let file = directory.path().join("history.db");
    let store = vorkspace_core::store::Store::test(&file).unwrap();
    let first = store.create("codex", project).unwrap();
    let second = store.create("codex", project).unwrap();
    let ids = [first.id, second.id];
    let store = Arc::new(Mutex::new(store));
    let source = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    store.clone(),
                    vec![first.clone(), second.clone()],
                    project.into(),
                    None,
                    cx,
                )
            })
        })
        .unwrap()
    });
    let inject = rusqlite::Connection::open(file).unwrap();
    inject
        .execute_batch(&format!(
            "CREATE TRIGGER reject_pin BEFORE UPDATE OF pinned ON sessions
         WHEN OLD.id='{}' BEGIN SELECT RAISE(ABORT,'injected pin failure'); END;",
            second.id
        ))
        .unwrap();
    source
        .update(cx, |shell, _, cx| {
            shell.edit_session_metadata(ids.to_vec(), SessionEdit::Pin(true), cx);
            assert!(shell.session_metadata(second.id, cx).summary.pinned);
        })
        .unwrap();
    cx.run_until_parked();
    source
        .update(cx, |shell, _, cx| {
            assert!(!shell.session_metadata(first.id, cx).summary.pinned);
            assert!(!shell.session_metadata(second.id, cx).summary.pinned);
        })
        .unwrap();
    source
        .update(cx, |shell, _, _| {
            assert!(
                shell
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("injected pin failure")
            );
        })
        .unwrap();
}

fn setup(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    cx.update(|cx| {
        crate::shell::bind_keys(cx);
        crate::input::bind(cx);
        crate::popover::bind(cx);
    });
    let (window, a, b) = crate::shell::tests::window(cx);
    window
        .update(cx, |shell, _, cx| {
            for id in [a, b] {
                shell.sessions[&id].update(cx, |session, _| {
                    session.summary.cwd = shell.workspace.project.clone();
                    session.summary.has_messages = true;
                });
            }
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    (window, a, b)
}

#[test]
fn delete_confirmation_cancels_and_uses_selection_snapshot() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.sidebar.selected_sessions.clear();
            shell.sidebar.selected_sessions.insert(a);
            shell.delete_sidebar_selection(w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert!(shell.has_session(a, cx));
            shell.delete_sidebar_selection(w, cx);
            shell.sidebar.selected_sessions.clear();
            shell.sidebar.selected_sessions.insert(b);
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(!shell.has_session(a, cx));
            assert!(shell.has_session(b, cx));
        })
        .unwrap();
}

fn detach_file(
    shell: &mut Shell,
    owner: i64,
    path: &std::path::Path,
    w: &mut Window,
    cx: &mut Context<Shell>,
) {
    shell.open(owner, w, cx);
    shell.open_file(
        crate::file_tools::file_pane::FileTab {
            cwd: shell.workspace.project.clone(),
            path: path.to_string_lossy().to_string(),
        },
        w,
        cx,
    );
    let pane = shell.independent_file_pane(owner, cx).unwrap();
    assert_eq!(shell.workspace.file_owners[&pane], owner);
    assert_ne!(pane, owner);
}

#[test]
fn delete_rechecks_detached_panes_after_confirmation() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = setup(cx);
    let file = tempfile::NamedTempFile::new().unwrap();
    window
        .update(cx, |shell, w, cx| {
            shell.request_delete_sessions(vec![a], w, cx);
            detach_file(shell, a, file.path(), w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.has_session(a, cx));
            assert!(shell.error.as_deref().unwrap().contains("close its files"));
        })
        .unwrap();
}

#[test]
fn bulk_delete_keeps_guarded_session_and_deletes_the_other() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = setup(cx);
    let file = tempfile::NamedTempFile::new().unwrap();
    window
        .update(cx, |shell, w, cx| {
            detach_file(shell, a, file.path(), w, cx);
            shell.request_delete_sessions(vec![a, b], w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.has_session(a, cx));
            assert!(!shell.has_session(b, cx));
            assert!(shell.error.as_deref().unwrap().contains("close its files"));
        })
        .unwrap();
}

#[test]
fn deleting_session_cannot_reopen() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.open(a, w, cx);
            shell.delete_session(a, w, cx);
            shell.open(a, w, cx);
            assert_ne!(shell.workspace.active, Some(a));
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn stale_confirmation_does_not_delete_reused_id() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.request_delete_sessions(vec![a], w, cx);
            // Simulate removal and reuse while consent is pending.
            let summary = shell.session_summary(a, cx).unwrap().clone();
            shell.workspace.close(a);
            shell.forget_session(a, cx);
            shell.add(summary, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.has_session(a, cx));
            assert!(
                shell
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("confirm deletion again")
            );
        })
        .unwrap();
}

#[test]
fn menu_delete_confirms_multiple_sessions() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.sidebar.selected_sessions.extend([a, b]);
            shell.run_session_menu(a, "delete", w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Delete");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(!shell.has_session(a, cx));
            assert!(!shell.has_session(b, cx));
        })
        .unwrap();
}

#[test]
fn session_actions_are_enabled_and_bulk_selection_shapes_the_menu() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, b) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            let items = shell.session_menu_items(a, cx);
            for item in items {
                if let MenuItem::Action(action) = item {
                    assert!(!action.disabled, "{} must be usable", action.label);
                }
            }
            shell.select_sidebar_session(
                a,
                vorkui::Modifiers {
                    platform: true,
                    ..Default::default()
                },
                w,
                cx,
            );
            shell.select_sidebar_session(
                b,
                vorkui::Modifiers {
                    shift: true,
                    ..Default::default()
                },
                w,
                cx,
            );
            assert_eq!(shell.sidebar.selected_sessions.len(), 2);
            let actions: Vec<_> = shell
                .session_menu_items(a, cx)
                .into_iter()
                .filter_map(|item| match item {
                    MenuItem::Action(action) => Some(action.id),
                    _ => None,
                })
                .collect();
            assert!(
                !actions
                    .iter()
                    .any(|id| id == "rename" || id == "copy-session-id")
            );
            shell.run_menu(MenuTarget::Session(a), "pin", None, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.sessions[&a].read(cx).summary.pinned);
            assert!(shell.sessions[&b].read(cx).summary.pinned);
            let stored = locked(&shell.store).unwrap().sessions().unwrap();
            assert!(stored.iter().all(|s| s.pinned));
        })
        .unwrap();
}

#[test]
fn session_rename_accepts_enter_and_escape_cancels() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, a, _) = setup(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.run_menu(MenuTarget::Session(a), "rename", None, w, cx);
            shell
                .sidebar
                .renaming
                .as_ref()
                .unwrap()
                .input
                .update(cx, |i, cx| i.set_text("First name".into(), cx));
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.sessions[&a].read(cx).summary.title, "First name");
            let saved = locked(&shell.store).unwrap().sessions().unwrap();
            assert_eq!(
                saved.iter().find(|s| s.id == a).unwrap().title,
                "First name"
            );
            shell.run_menu(MenuTarget::Session(a), "rename", None, w, cx);
            shell
                .sidebar
                .renaming
                .as_ref()
                .unwrap()
                .input
                .update(cx, |i, cx| i.set_text("Discard".into(), cx));
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.sidebar.renaming.is_none());
            assert_eq!(shell.sessions[&a].read(cx).summary.title, "First name");
        })
        .unwrap();
}
