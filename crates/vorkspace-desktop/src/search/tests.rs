use super::*;
use std::sync::Mutex;
use vorkspace_core::{
    store::{Store, locked},
    transcript::Row,
};

#[test]
fn removing_partial_live_source_keeps_saved_global_search_hits() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let view = cx.new_entity(|cx| {
        SearchView::new(
            "/project".into(),
            Arc::new(Mutex::new(store)),
            Sources {
                summaries: vec![session.clone()],
                ..Default::default()
            },
            Scope::All,
            cx,
        )
    });
    let transcript = cx.new_entity(|_| TranscriptView::new());
    let row = |text: &str| Row {
        role: "user".into(),
        text: text.into(),
        first: true,
        sent_at: None,
    };
    transcript.update(cx, |chat, cx| chat.patch(0, vec![row("needle before")], cx));
    view.update(cx, |view, cx| {
        view.scope = Scope::Conversations;
        view.query = "needle".into();
        view.live.insert(session.id, transcript.downgrade());
        view.start(cx);
        // Change the live row before the previous query can publish its hit.
        transcript.update(cx, |chat, cx| chat.patch(0, vec![row("needle after")], cx));
        view.update_session(session.clone(), Some(transcript.downgrade()), cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(view.local.len(), 1);
        assert_eq!(view.local[0].title, "needle after");
        view.remote.push(
            search::message_hit(
                &session,
                50,
                "user",
                "needle saved",
                &search::literal("needle").unwrap(),
                false,
            )
            .unwrap(),
        );
        view.update_session(session.clone(), None, cx);
        assert!(!view.live.contains_key(&session.id));
        assert!(view.local.is_empty());
        assert!(view.hits.iter().any(|hit| hit.target
            == Target::Message {
                session: session.id,
                row: 50
            }));
        assert!(!view.hits.iter().any(|hit| hit.target
            == Target::Message {
                session: session.id,
                row: 0
            }));
    });
}

#[test]
fn session_renames_override_saved_titles_and_refresh_message_labels() {
    let cx = &mut vorkui::TestAppContext::new();
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut known = store.create("codex", "/project").unwrap();
    known.title = "Needle before".into();
    known.has_messages = true;
    store.title(known.id, &known.title).unwrap();
    store
        .write_rows(
            known.id,
            0,
            &[Row {
                role: "assistant".into(),
                text: "Needle in message".into(),
                first: true,
                sent_at: None,
            }],
        )
        .unwrap();
    let other = store.create("claude", "/project").unwrap();
    store.title(other.id, "Needle elsewhere").unwrap();
    let view = cx.new_entity(|cx| {
        SearchView::new(
            "/project".into(),
            Arc::new(Mutex::new(store)),
            Sources {
                summaries: vec![known.clone()],
                ..Default::default()
            },
            Scope::Conversations,
            cx,
        )
    });
    view.update(cx, |view, cx| {
        view.restore_draft(("needle".into(), Scope::Conversations), cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert!(
            view.hits
                .iter()
                .any(|h| h.target == Target::Conversation(known.id))
        );
        known.title = "Changed".into();
        view.update_session(known.clone(), None, cx);
    });
    cx.run_until_parked();
    let check = |view: &SearchView| {
        assert!(
            !view
                .hits
                .iter()
                .any(|h| h.target == Target::Conversation(known.id))
        );
        assert!(
            view.hits
                .iter()
                .any(|h| h.target == Target::Conversation(other.id))
        );
        assert!(
            view.hits
                .iter()
                .any(|h| h.title == "Needle in message" && h.meta == "Changed")
        );
    };
    view.update(cx, |view, cx| {
        check(view);
        // A saved read can finish after a more recent live title arrives.
        view.start(cx);
    });
    cx.run_until_parked();
    view.read_with(cx, |view, _| check(view));
}

#[test]
fn deleting_a_session_retires_its_inflight_saved_search() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let view = cx.new_entity(|cx| {
        SearchView::new(
            "/project".into(),
            Arc::new(Mutex::new(store)),
            Sources {
                summaries: vec![session.clone()],
                ..Default::default()
            },
            Scope::All,
            cx,
        )
    });
    view.update(cx, |view, cx| {
        view.restore_draft(("needle".into(), Scope::Conversations), cx);
    });
    view.update(cx, |view, cx| {
        view.start(cx);
        let previous = view.cancel.clone();
        locked(&view.store).unwrap().delete(session.id).unwrap();
        view.forget_session(session.id, cx);
        assert!(previous.load(Ordering::Acquire));
        assert!(!view.cancel.load(Ordering::Acquire));
        assert_eq!(view.draft(cx), ("needle".into(), Scope::Conversations));
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, _| view.hits.is_empty()));
}

#[test]
fn app_search_debounce_scope_keyboard_and_stale_results() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("needle.ts"),
        "const value = 'needle content';\n",
    )
    .unwrap();
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut session = store.create("codex", "/another-project").unwrap();
    store.title(session.id, "Needle conversation").unwrap();
    session.title = "Needle conversation".into();
    store
        .write_rows(
            session.id,
            0,
            &[Row {
                role: "user".into(),
                text: "saved needle message".into(),
                first: true,
                sent_at: None,
            }],
        )
        .unwrap();
    let cwd = dir.path().to_string_lossy().into_owned();
    let window = cx.update(|cx| {
        input::bind(cx);
        crate::shell::bind_keys(cx);
        cx.open_window(Default::default(), |w, cx| {
            let view = cx.new_entity(|cx| {
                SearchView::new(
                    cwd,
                    Arc::new(Mutex::new(store)),
                    Sources {
                        summaries: vec![session],
                        projects: vec![dir.path().to_string_lossy().into_owned()],
                        ..Default::default()
                    },
                    Scope::All,
                    cx,
                )
            });
            w.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });
    cx.run_until_parked();
    {
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert_eq!(
            visual
                .debug_bounds("app-search-header")
                .unwrap()
                .size
                .height,
            px(36.)
        );
        assert_eq!(
            visual
                .debug_bounds("app-search-scopes")
                .unwrap()
                .size
                .height,
            px(36.)
        );
        for (selector, (_, label)) in [
            "app-search-scope-0",
            "app-search-scope-1",
            "app-search-scope-2",
            "app-search-scope-3",
            "app-search-scope-4",
        ]
        .into_iter()
        .zip(Scope::ALL)
        {
            let width = window
                .update(visual, |_, window, _| {
                    let mut font = window.text_style().font();
                    font.weight = vorkui::FontWeight::MEDIUM;
                    window
                        .text_system()
                        .shape_line(
                            label.into(),
                            px(page::LABEL_SIZE),
                            &[vorkui::TextRun {
                                len: label.len(),
                                font,
                                ..Default::default()
                            }],
                            None,
                        )
                        .width
                })
                .unwrap();
            assert!(
                visual.debug_bounds(selector).unwrap().size.width >= width - px(1.),
                "scope tabs must fit their shaped labels without the old pill padding: {label}"
            );
        }
        let files = visual.debug_bounds("app-search-scope-2").unwrap();
        visual.simulate_click(files.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |view, _, cx| {
                assert_eq!(view.scope, Scope::Files);
                view.select_scope(Scope::All, cx);
            })
            .unwrap();
    }
    cx.simulate_input(window.into(), "needle");
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.hits.len(), 2); // Title and file name are immediate.
            assert!(view.sessions_loading && view.files_loading);
        })
        .unwrap();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| {
            assert!(!view.sessions_loading && !view.files_loading);
            assert!(
                view.hits
                    .iter()
                    .any(|h| matches!(h.target, Target::Message { .. }))
            );
            assert!(view.hits.iter().any(|h| matches!(
                h.target,
                Target::File {
                    location: Some((1, 16)),
                    ..
                }
            )));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "up");
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.active, view.hits.len() - 1)
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "down");
    window
        .update(cx, |view, _, _| assert_eq!(view.active, 0))
        .unwrap();
    window
        .update(cx, |view, _, cx| view.select_scope(Scope::Files, cx))
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert!(
                view.hits
                    .iter()
                    .all(|h| matches!(h.target, Target::File { .. }))
            );
            let stale = view.cancel.clone();
            view.input
                .update(cx, |i, cx| i.set_text("absent".into(), cx));
            // Changed is delivered after this update.
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1))
                    .await;
                assert!(stale.load(Ordering::Acquire));
            })
            .detach();
        })
        .unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| assert!(view.hits.is_empty()))
        .unwrap();
}

#[test]
fn reactivating_search_keeps_the_previous_file_listing_while_it_refreshes() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kept.rs"), "").unwrap();
    let cwd = dir.path().to_string_lossy().into_owned();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let view = cx.update(|cx| {
        input::bind(cx);
        cx.new_entity(|cx| {
            SearchView::new(
                cwd,
                Arc::new(Mutex::new(store)),
                Sources::default(),
                Scope::All,
                cx,
            )
        })
    });
    view.update(cx, |view, cx| view.set_active(Some(Sources::default()), cx));
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.files.len()), 1);
    // Hidden searches release the replaceable directory snapshot, keeping
    // only their draft and the bounded listing needed for instant file hits.
    view.update(cx, |view, cx| {
        let session = locked(&view.store)
            .unwrap()
            .create("codex", "/project")
            .unwrap();
        view.update_session(session, None, cx);
        view.set_active(None, cx);
        assert!(view.catalog_task.is_none());
        assert!(view.summaries.is_empty());
        view.set_active(Some(Sources::default()), cx);
        assert!(view.listing_pending);
        assert_eq!(view.files.len(), 1);
    });
    cx.run_until_parked();
    assert_eq!(view.read_with(cx, |view, _| view.files.len()), 1);
}

#[test]
fn file_contents_uses_full_project_results_and_retires_old_filters() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src/generated")).unwrap();
    std::fs::write(
        dir.path().join("src/kept.txt"),
        format!(
            "needle1\nbeforeNeedle1\nNeedle1tail\n{}",
            "é Needle7\n".repeat(505)
        ),
    )
    .unwrap();
    std::fs::write(dir.path().join("src/generated/ignored.txt"), "Needle1\n").unwrap();
    std::fs::write(dir.path().join("outside.txt"), "Needle1\n").unwrap();
    let cwd = dir.path().to_string_lossy().into_owned();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let window = cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new_entity(|cx| {
                SearchView::new(
                    cwd,
                    Arc::new(Mutex::new(store)),
                    Sources::default(),
                    Scope::FileContents,
                    cx,
                )
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });
    let view = window.root(cx).unwrap();
    let filters = FileFilters {
        flags: FileSearchFlags {
            case_sensitive: true,
            whole_word: true,
            regex: true,
        },
        include: "src".into(),
        exclude: "src/generated".into(),
    };
    view.update(cx, |view, cx| {
        view.restore_file_filters(filters, cx);
        view.restore_draft(("Needle[0-9]".into(), Scope::FileContents), cx);
        assert!(!view.listing_pending);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.hits.len(), 500);
        assert!(view.truncated.1);
        assert_eq!(view.hits[0].meta, "src/kept.txt:4");
        assert!(view.hits.iter().all(|hit| matches!(
            hit.target,
            Target::File {
                location: Some((_, 3)),
                ..
            }
        )));
    });
    let clicked = {
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("app-search-row-0").is_some());
        assert!(visual.debug_bounds("app-search-row-499").is_none());
        visual.simulate_keystrokes("up");
        visual.run_until_parked();
        assert!(visual.debug_bounds("app-search-row-499").is_some());
        assert!(visual.debug_bounds("app-search-row-0").is_none());
        view.read_with(visual, |view, _| assert_eq!(view.active, 499));
        visual.simulate_keystrokes("down");
        visual.run_until_parked();
        assert!(visual.debug_bounds("app-search-row-0").is_some());
        assert!(visual.debug_bounds("app-search-row-499").is_none());
        visual.simulate_keystrokes("up");
        visual.run_until_parked();
        let row = visual.debug_bounds("app-search-row-498").unwrap();
        visual.simulate_click(row.center(), Default::default());
        view.update(visual, |view, cx| {
            assert_eq!(view.active, 498);
            let clicked = view.hits[view.active].id.clone();
            view.set_active(None, cx);
            assert!(view.hits.is_empty());
            view.set_active(Some(Sources::default()), cx);
            clicked
        })
    };
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    {
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("app-search-row-498").is_some());
        view.read_with(visual, |view, _| {
            assert_eq!(view.hits[view.active].id, clicked);
        });
        visual.simulate_keystrokes("down");
        view.read_with(visual, |view, _| assert_eq!(view.active, 499));
    }
    view.update(cx, |view, cx| {
        view.input
            .update(cx, |input, cx| input.set_text("Needle7".into(), cx));
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert_eq!(view.hits.len(), 500);
        assert_eq!(view.active, 0);
    });
    view.update(cx, |view, cx| {
        let stale = view.cancel.clone();
        view.exclude
            .update(cx, |input, cx| input.set_text("src".into(), cx));
        view.restore_draft(("[".into(), Scope::FileContents), cx);
        assert!(stale.load(Ordering::Acquire));
        assert!(view.hits.is_empty());
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    view.read_with(cx, |view, _| {
        assert!(!view.files_loading);
        assert!(
            view.error
                .as_ref()
                .is_some_and(|error| error.contains("unclosed"))
        );
        assert!(view.hits.is_empty());
    });
}
