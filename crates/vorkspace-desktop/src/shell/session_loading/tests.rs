use super::*;
use vorkspace_core::store::Store;

#[test]
fn a_title_change_updates_the_catalog_without_revisiting_chat_visibility() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, id) = crate::shell::tests::window(cx);
    cx.run_until_parked();
    let before = window
        .update(cx, |shell, _, cx| {
            shell.sessions[&id].update(cx, |view, cx| view.rename("New title".into(), cx));
            shell.session_history.clock
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.session_summary(id, cx).unwrap().title, "New title");
            assert_eq!(shell.session_history.clock, before);
        })
        .unwrap();
}

#[test]
fn project_sidebar_lists_current_sessions_without_materializing_them() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut summaries = Vec::new();
    let mut expected = HashSet::new();
    for _ in 0..7 {
        let mut summary = store.create("codex", "/work/project").unwrap();
        summary.has_messages = true;
        summary.updated_at = vorkspace_core::time::now_ms();
        expected.insert(summary.id);
        summaries.push(summary);
    }
    // History outside the shared folders stays listed. Only new work needs access.
    let mut other = store
        .create("codex", "/work/unlisted-other-project")
        .unwrap();
    other.has_messages = true;
    expected.insert(other.id);
    summaries.push(other);
    let database = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(database, summaries, "/work/project".into(), None, cx))
        })
        .unwrap()
    });
    window
        .update(cx, |shell, _, cx| {
            let entities = shell.sessions.len();
            assert_eq!(
                shell
                    .sidebar_session_ids(cx)
                    .into_iter()
                    .collect::<HashSet<_>>(),
                expected
            );
            assert_eq!(
                shell.sessions.len(),
                entities,
                "counting and narrowing history stays metadata-only"
            );
            assert!(
                !shell
                    .workspace
                    .projects
                    .contains(&"/work/unlisted-other-project".into()),
                "a session cwd must not invent a project rail entry"
            );
        })
        .unwrap();
}

#[test]
fn restoring_large_history_materializes_only_visible_chats() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut summaries = Vec::new();
    for i in 0..1200 {
        let cwd = if i < 1000 {
            "/work/history"
        } else {
            "/work/other"
        };
        let mut session = store.create("codex", cwd).unwrap();
        session.title = format!("Saved conversation {i}");
        session.has_messages = true;
        summaries.push(session);
    }
    let first = summaries[0].id;
    let oldest = summaries[999].id;
    let mut workspace = Workspace::default();
    workspace.open(oldest);
    workspace.open(first);
    workspace
        .unseen_finished
        .insert(oldest, Completion::Unconfirmed);
    let saved = serde_json::to_string(&workspace).unwrap();
    let database = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(database, summaries, "/work/history".into(), Some(saved), cx)
            })
        })
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, window, cx| {
            assert_eq!(shell.directory.summaries().len(), 1200);
            assert_eq!(
                shell.workspace.unseen_finished.get(&oldest),
                Some(&Completion::Unconfirmed)
            );
            assert!(
                window.debug_bounds("session-unconfirmed").is_some(),
                "the restored tab should show Check result"
            );
            assert_eq!(shell.sessions.len(), 1);
            assert_eq!(shell.session_marks.len(), 1);
            assert_eq!(shell.tab_marks.len(), 1);
            assert_eq!(shell.sidebar_session_ids(cx).len(), 1200);
            assert_eq!(shell.visible_tabs(cx).len(), 2);
            assert_eq!(
                shell.tab_copy(oldest, cx).headline,
                "Saved conversation 999"
            );
            shell.sidebar.query = "saved conversation 999".into();
            assert_eq!(shell.sidebar_session_ids(cx), [oldest]);
            assert_eq!(
                shell.sessions.len(),
                1,
                "filtering old history must remain metadata-only"
            );
            shell.sidebar.query.clear();
            shell.run_session_menu(oldest, "pin", window, cx);
            assert!(shell.session_metadata(oldest, cx).summary.pinned);
            assert_eq!(
                shell.sessions.len(),
                1,
                "metadata actions must not construct chats"
            );
            shell.open(oldest, window, cx);
            assert_eq!(shell.workspace.active, Some(oldest));
            assert_eq!(shell.sessions.len(), 2);
        })
        .unwrap();
}
#[test]
fn inactive_history_cache_has_a_count_bound_and_reopens_evicted_history() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, active) = super::super::tests::window(cx);
    let ids = window
        .update(cx, |shell, _, cx| {
            let mut summaries = Vec::new();
            {
                let mut store = locked(&shell.store).unwrap();
                for i in 0..12 {
                    let summary = store.create("codex", "/work/cache").unwrap();
                    store
                        .write_rows(
                            summary.id,
                            0,
                            &[vorkspace_core::transcript::Row {
                                role: "assistant".into(),
                                text: format!("Saved answer {i}"),
                                first: true,
                                sent_at: None,
                            }],
                        )
                        .unwrap();
                    summaries.push(summary);
                }
            }
            let ids = summaries.iter().map(|s| s.id).collect::<Vec<_>>();
            for summary in summaries {
                let id = summary.id;
                shell.add(summary, cx);
                shell.session_history.record_visible(id);
                shell.sessions[&id].update(cx, |view, cx| view.load(cx));
            }
            ids
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, window, cx| {
            let before = shell.session_history.clock;
            shell.update_chat_visibility(cx);
            assert_eq!(shell.session_history.clock, before);
            assert_eq!(shell.workspace.active, Some(active));
            let retained = ids
                .iter()
                .filter(|&&id| shell.sessions[&id].read(cx).history_loaded())
                .count();
            assert!(
                retained <= 4,
                "inactive cache must stay bounded: {retained}"
            );
            assert!(!shell.sessions[&ids[0]].read(cx).history_loaded());
            shell.open(ids[0], window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let chat = shell.sessions[&ids[0]].read(cx);
            assert!(chat.history_loaded());
            assert_eq!(
                chat.transcript.read(cx).source_rows()[0].text,
                "Saved answer 0"
            );
        })
        .unwrap();
}

#[test]
fn handoff_from_a_recent_window_names_files_edited_earlier() {
    use vorkspace_core::transcript::Row;
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, id) = super::super::tests::window(cx);
    let row = |role: &str, text: String| Row {
        role: role.into(),
        text,
        first: true,
        sent_at: None,
    };
    let edit = serde_json::json!({
        "id": "edit", "name": "Edit", "input": r#"{"file_path":"/work/early.rs"}"#,
        "output": "", "state": "completed"
    });
    let mut rows = vec![row("user", "Start".into()), row("tool", edit.to_string())];
    for turn in 0..12 {
        rows.push(row("user", format!("Question {turn}")));
        rows.push(row("assistant", format!("Answer {turn}")));
    }
    let created = window
        .update(cx, |shell, _, cx| {
            shell.share("/work/project", cx);
            let before: HashSet<_> = shell.directory.ordered().iter().copied().collect();
            locked(&shell.store)
                .unwrap()
                .write_rows(id, 0, &rows)
                .unwrap();
            let origin = 6;
            shell.transfer_response(
                Transfer {
                    target: serde_json::from_str(r#"{"provider":"claude"}"#).unwrap(),
                    from: "codex".into(),
                    session: id,
                    origin,
                    history: Arc::new(rows[origin..].to_vec()),
                    end: rows.len() - origin,
                    cwd: "/work/project".into(),
                    title: "Handoff".into(),
                    access: Default::default(),
                },
                cx,
            );
            before
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.error, None);
            let new = shell
                .directory
                .ordered()
                .iter()
                .find(|id| !created.contains(id));
            let store = locked(&shell.store).unwrap();
            let saved = store.agent_preferences(*new.unwrap()).unwrap().unwrap();
            let brief = saved.handoff.unwrap().brief;
            assert!(brief.contains("/work/early.rs"), "{brief}");
            assert!(brief.contains("Question 11"), "{brief}");
        })
        .unwrap();
}
