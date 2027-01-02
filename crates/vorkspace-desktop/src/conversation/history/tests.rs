use super::*;
use std::sync::Mutex;
use vorkspace_core::{store::Store, transcript::Row};

#[test]
fn cold_history_only_offers_recovery_for_the_latest_interrupted_send() {
    let cx = &mut vorkui::TestAppContext::new();
    for (next, expected) in [
        ("interrupted", true),
        ("delivered", true),
        ("uncertain", false),
        ("failed", false),
        ("stopped", false),
    ] {
        let mut db = Store::test(Path::new(":memory:")).unwrap();
        let mut session = db.create("claude", "/work").unwrap();
        let id = session.id;
        let input = |key: &str, text: &str| vorkspace_core::store::SubmissionInput {
            attempt_id: key.into(),
            user_turn_id: key.into(),
            payload_json: serde_json::json!({"text":text}).to_string(),
            user_turn: Some(serde_json::json!({"id":key,"role":"user","text":text})),
        };
        let row = |role: &str, text: &str| Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        };
        let mut rows = vec![row("user", "Build the index")];
        db.reserve_local_submission(id, input("first", "Build the index"))
            .unwrap();
        db.dispatch_local_submission("first").unwrap();
        if next == "delivered" {
            db.begin_live_input(
                &db.test_source(id).unwrap(),
                "first",
                input("followup", "Include hidden files"),
            )
            .unwrap();
            db.settle_local_submission("followup", "completed", None)
                .unwrap();
            rows.push(row("user", "Include hidden files"));
        }
        db.settle_local_submission(
            "first",
            "interrupted",
            (next == "stopped").then(|| "Stopped".into()),
        )
        .unwrap();
        rows.push(row("error", vorkspace_core::transcript::INTERRUPTED_REPLY));
        db.write_rows(id, 0, &rows).unwrap();
        session.has_messages = true;
        if matches!(next, "failed" | "uncertain") {
            db.reserve_local_submission(id, input("retry", "Make a summary"))
                .unwrap();
            db.dispatch_local_submission("retry").unwrap();
            db.settle_local_submission("retry", next, None).unwrap();
            if next == "uncertain" {
                db.acknowledge_local_submission(id, "retry").unwrap();
            }
        }
        let store = Arc::new(Mutex::new(db));
        let chat = cx.new_entity(|cx| Conversation::new(session, store, cx));
        chat.update(cx, |chat, cx| chat.load(cx));
        cx.foreground_executor()
            .clone()
            .block_test(cx.condition(&chat, |chat, _| {
                chat.composer_draft.ready_for_replacement() && chat.history_ready()
            }));
        chat.update(cx, |chat, cx| {
            assert_eq!(
                chat.turn_state(),
                TurnState::Idle,
                "loading cannot settle work again"
            );
            assert_eq!(
                chat.failure_notice(cx).is_some(),
                expected,
                "next = {next:?}"
            );
            assert!(chat.input.read(cx).content.is_empty());
        });
    }
}

#[test]
fn cold_history_restores_composer_text_and_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    let project = tempfile::tempdir().unwrap();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let path = project.path().to_str().unwrap();
    let occupied = store.create("codex", path).unwrap();
    let empty = store.create("codex", path).unwrap();
    store
        .save_composer_draft(
            occupied.id,
            "unsent",
            &serde_json::json!({
                "cwd": path, "text": "Keep my cold draft",
                "selectionStart": 4, "selectionEnd": 11,
                "attachments": [],
            }),
        )
        .unwrap();
    let store = Arc::new(Mutex::new(store));
    for (summary, draft) in [(occupied, "Keep my cold draft"), (empty, "")] {
        let chat = cx.new_entity(|cx| Conversation::new(summary, store.clone(), cx));
        chat.update(cx, |chat, cx| {
            chat.load_complete(cx);
        });
        let executor = cx.foreground_executor().clone();
        executor.block_test(cx.condition(&chat, |chat, _| {
            chat.composer_draft.ready_for_replacement() && chat.history_ready()
        }));
        chat.read_with(cx, |chat, cx| {
            assert_eq!(chat.input.read(cx).content, draft);
            let selection = if draft.is_empty() { 0..0 } else { 4..11 };
            assert_eq!(chat.input.read(cx).selection_utf16(), selection);
        });
    }
}

#[test]
fn stale_history_refresh_preserves_chat_scroll() {
    let cx = &mut vorkui::TestAppContext::new();
    for bot in [false, true] {
        for following in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = Store::open_vorkspace(&dir.path().join("history.db")).unwrap();
            let session = store.create("codex", "/project").unwrap();
            let id = session.id;
            let rows: Vec<_> = (0..30)
                .flat_map(|turn| {
                    [
                        Row {
                            role: "user".into(),
                            text: format!("Question {turn}"),
                            first: true,
                            sent_at: None,
                        },
                        Row {
                            role: "assistant".into(),
                            text: format!("Answer {turn}.\n\n{}", "More detail.\n\n".repeat(4)),
                            first: true,
                            sent_at: None,
                        },
                    ]
                })
                .collect();
            store.write_rows(id, 0, &rows).unwrap();
            let store = Arc::new(Mutex::new(store));
            let chat = cx.new_entity(|cx| Conversation::new(session, store.clone(), cx));
            chat.update(cx, |chat, cx| {
                if bot {
                    chat.configure_bot(
                        &vorkspace_core::bot::Bot::default(),
                        dir.path().to_owned(),
                        cx,
                    );
                }
                chat.load(cx);
            });
            cx.run_until_parked();
            let transcript = chat.read_with(cx, |chat, _| chat.transcript.clone());
            // Open an older Bot page before the refresh. It must remain
            // open along with the reader's position within it.
            if bot {
                chat.update(cx, |chat, cx| {
                    chat.reveal_search(0, "Question 0".into(), cx)
                });
                cx.run_until_parked();
            }
            let window = cx.update(|cx| {
                cx.open_window(
                    vorkui::WindowOptions {
                        window_bounds: Some(vorkui::WindowBounds::Windowed(vorkui::Bounds::new(
                            vorkui::point(px(0.), px(0.)),
                            vorkui::size(px(900.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    |_, _| transcript.clone(),
                )
                .unwrap()
            });
            transcript.update(cx, |view, cx| {
                if following {
                    view.list.follow_tail();
                } else {
                    view.list.scroll_to(vorkui::ListOffset {
                        item_ix: 6,
                        offset_in_item: px(7.),
                    });
                }
                cx.notify();
            });
            cx.refresh().unwrap();
            cx.run_until_parked();
            let before = transcript.read_with(cx, |view, _| view.list.logical_scroll_top());
            assert_eq!(
                transcript.read_with(cx, |view, _| view.list.is_following_tail()),
                following
            );
            store
                .lock()
                .unwrap()
                .write_rows(
                    id,
                    rows.len(),
                    &[Row {
                        role: "user".into(),
                        text: "Message saved by another view".into(),
                        first: true,
                        sent_at: None,
                    }],
                )
                .unwrap();
            chat.update(cx, |chat, cx| chat.refresh_if_stale(cx));
            cx.run_until_parked();
            window.update(cx, |_, _, cx| cx.notify()).unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
            transcript.read_with(cx, |view, _| {
                assert_eq!(view.source_rows().len(), rows.len() + 1);
                assert_eq!(view.list.is_following_tail(), following);
                if !following {
                    let after = view.list.logical_scroll_top();
                    assert_eq!(after.item_ix, before.item_ix, "bot={bot}");
                    assert_eq!(after.offset_in_item, before.offset_in_item, "bot={bot}");
                }
            });
        }
    }
}

#[test]
fn stale_history_refresh_cannot_replace_a_newer_turn() {
    let cx = &mut vorkui::TestAppContext::new();
    for running in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open_vorkspace(&dir.path().join("history.db")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        let id = session.id;
        let row = |role: &str, text: &str| Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        };
        store.write_rows(id, 0, &[row("user", "Question")]).unwrap();
        let store = Arc::new(Mutex::new(store));
        let chat = cx.new_entity(|cx| Conversation::new(session, store.clone(), cx));
        chat.update(cx, |chat, cx| chat.load(cx));
        cx.run_until_parked();
        store
            .lock()
            .unwrap()
            .write_rows(id, 1, &[row("assistant", "Previously saved answer")])
            .unwrap();
        chat.update(cx, |chat, cx| {
            chat.refresh_if_stale(cx);
            // Admit a turn before the asynchronous refresh can publish.
            // It may even finish before that older read returns.
            chat.submission_generation += 1;
            chat.set_running_for_test(running);
            chat.transcript.update(cx, |view, cx| {
                view.patch(
                    1,
                    vec![row("user", "New question"), row("assistant", "New answer")],
                    cx,
                );
            });
        });
        cx.run_until_parked();
        chat.read_with(cx, |chat, cx| {
            let rows = chat.transcript.read(cx).source_rows();
            assert_eq!(rows.len(), 3, "running={running}");
            assert_eq!(rows[1].text, "New question");
            assert_eq!(rows[2].text, "New answer");
        });
    }
}

#[test]
fn partial_history_allows_settings_and_send_without_expanding_the_transcript() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    let original = session.id;
    let conn = rusqlite::Connection::open(&path).unwrap();
    let blocks: Vec<_> = (0..50)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("message {i}")})
        })
        .collect();
    store.seed_blocks(id, &blocks).unwrap();
    let store = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, store.clone(), cx));
    chat.update(cx, |chat, cx| {
        chat.allow_storage_paging = true;
        chat.configure_bot(
            &vorkspace_core::bot::Bot::default(),
            dir.path().to_owned(),
            cx,
        );
        chat.load(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.history_partial);
        assert_eq!(chat.transcript.read(cx).source_rows().len(), 20);
        assert_eq!(chat.bot_row_origin(cx), 30);
        assert_eq!(chat.bot_row_count(cx), 50);
        assert!(!chat.history_ready());
        chat.load(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.history_partial, "display demand keeps the saved page");
        assert_eq!(chat.transcript.read(cx).source_rows().len(), 20);
        chat.settings.model = Some("chosen".into());
        chat.save_settings(cx);
        assert!(!chat.history_loading());
        chat.input.update(cx, |input, cx| {
            input.set_text("Test a partial page".into(), cx)
        });
        chat.send(cx);
        assert!(chat.responding());
        assert!(chat.history_partial);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.history_partial);
        assert!(!chat.responding());
        assert_eq!(chat.input.read(cx).content, "Test a partial page");
        chat.load_complete(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, _| assert!(chat.history_ready()));
    let rows = store.lock().unwrap().load(id).unwrap().rows;
    assert!(rows.len() >= 50);
    assert_eq!(rows[0].text, "message 0");
    chat.update(cx, |chat, cx| {
        chat.transcript.update(cx, |view, cx| {
            view.patch(
                50,
                vec![Row {
                    role: "user".into(),
                    text: "unsaved needle".into(),
                    first: true,
                    sent_at: None,
                }],
                cx,
            )
        });
        let hits = vorkspace_core::search::messages(
            &chat.summary,
            chat.transcript.read(cx).source_rows(),
            &vorkspace_core::search::literal("unsaved needle").unwrap(),
            &std::sync::atomic::AtomicBool::new(false),
        );
        assert!(hits.iter().any(|hit| hit.target
            == vorkspace_core::search::Target::Message {
                session: id,
                row: 50
            }));
    });
    let reopened = store
        .lock()
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == id)
        .unwrap();
    let second = cx.new_entity(|cx| Conversation::new(reopened, store.clone(), cx));
    second.update(cx, |chat, cx| {
        chat.allow_storage_paging = true;
        chat.configure_bot(
            &vorkspace_core::bot::Bot::default(),
            dir.path().to_owned(),
            cx,
        );
        chat.load(cx);
    });
    cx.run_until_parked();
    second.update(cx, |chat, _| assert!(chat.history_partial));
    conn.execute("UPDATE session_blocks SET block_json=json_set(block_json,'$.text','external needle') WHERE session_id=?1 AND position=0", [&original]).unwrap();
    second.update(cx, |chat, cx| {
        chat.reveal_search(0, "external needle".into(), cx)
    });
    cx.run_until_parked();
    second.update(cx, |chat, cx| {
        assert_eq!(chat.bot_row_origin(cx), 0, "earlier turns load in pages");
        assert_eq!(
            chat.transcript.read(cx).source_rows()[0].text,
            "external needle"
        );
        assert!(chat.pending_search.is_none());
    });
}

#[test]
fn history_eviction_keeps_live_state_and_pins_drafts_running_and_failed_saves() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let chat = cx.new_entity(|cx| Conversation::new(session, Arc::new(Mutex::new(store)), cx));
    chat.update(cx, |chat, cx| {
        chat.loaded = true;
        chat.status = "Ready".into();
        chat.settings.revision = 7;
        chat.settings.model = Some("chosen-model".into());
        chat.transcript.update(cx, |view, cx| {
            view.visible(false, cx);
            view.patch(
                0,
                vec![Row {
                    role: "assistant".into(),
                    text: "Saved answer".into(),
                    first: true,
                    sent_at: None,
                }],
                cx,
            );
        });
        chat.set_running_for_test(true);
        assert!(!chat.unload_history(cx));
        chat.set_running_for_test(false);
        chat.status = "Could not save history".into();
        assert!(!chat.unload_history(cx));
        chat.status = "Ready".into();
        chat.attachments.push("/tmp/unsent-image.png".into());
        assert!(!chat.unload_history(cx));
        chat.attachments.clear();
        chat.input
            .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
        assert!(!chat.unload_history(cx));
        assert_eq!(chat.input.read(cx).content, "Unsent draft");
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        assert!(chat.unload_history(cx));
        assert!(!chat.history_loaded());
        assert!(chat.loaded, "composer/settings lifecycle remains loaded");
        assert_eq!(chat.settings.revision, 7);
        assert_eq!(chat.settings.model.as_deref(), Some("chosen-model"));
        assert_eq!(chat.history_weight(cx), 0);
    });
}

#[test]
fn hidden_conversations_do_not_queue_prompt_or_settings_changes() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let chat = cx.new_entity(|cx| Conversation::new(session, Arc::new(Mutex::new(store)), cx));
    chat.update(cx, |chat, cx| {
        chat.loaded = true;
        chat.history_unloaded = true;
        // Keep the test's restore under its own control; no provider runs.
        chat.history_read = history::ReadState::Reading;
        chat.settings.revision = 17;
        chat.settings.model = Some("original-model".into());
        chat.input
            .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
        let transfer = Settings {
            revision: 99,
            model: Some("new-model".into()),
            ..Default::default()
        };
        chat.install_transfer(transfer, cx);
        assert!(!chat.responding());
        assert_eq!(chat.settings.revision, 17);
        assert_eq!(chat.selected_model(), Some("original-model"));
        assert_eq!(chat.input.read(cx).content, "Unsent draft");
        assert!(
            chat.bot_post_reports(&[("assistant", "Report")], cx)
                .is_err()
        );
        assert!(chat.transcript.read(cx).source_rows().is_empty());
        chat.send(cx);
        assert!(!chat.responding());
        assert!(!chat.composer_draft.submitting());
        chat.attachments.push("/tmp/new-composer-image.png".into());
        assert_eq!(chat.input.read(cx).content, "Unsent draft");
        assert_eq!(
            chat.attachments,
            vec![std::path::PathBuf::from("/tmp/new-composer-image.png")]
        );
    });
}

fn saved_chat(turns: usize, cx: &mut vorkui::TestAppContext) -> (Database, Entity<Conversation>) {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let blocks: Vec<_> = (0..turns * 2)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("message {i}")})
        })
        .collect();
    store.seed_blocks(session.id, &blocks).unwrap();
    let store = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, store.clone(), cx));
    chat.update(cx, |chat, cx| chat.load(cx));
    cx.run_until_parked();
    (store, chat)
}

fn rows(chat: &Entity<Conversation>, cx: &mut vorkui::TestAppContext) -> usize {
    chat.update(cx, |chat, cx| chat.transcript.read(cx).source_rows().len())
}

#[test]
fn project_chats_open_and_return_with_recent_turns() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_, chat) = saved_chat(25, cx);
    assert_eq!(rows(&chat, cx), 20);
    for complete in [false, true] {
        chat.update(cx, |chat, cx| {
            assert!(chat.history_partial);
            chat.transcript
                .update(cx, |view, cx| view.visible(false, cx));
            assert!(chat.unload_history(cx), "a window can leave memory");
            assert_eq!(chat.history_weight(cx), 0);
            chat.load(cx);
            if complete {
                // The recent turns are already on their way.
                chat.load_complete(cx);
            }
        });
        cx.run_until_parked();
        assert_eq!(rows(&chat, cx), if complete { 50 } else { 20 });
        chat.update(cx, |chat, _| assert_eq!(chat.history_partial, !complete));
    }
}

#[test]
fn an_external_edit_reaches_a_paged_chat_when_it_is_shown_again() {
    let cx = &mut vorkui::TestAppContext::new();
    let (store, chat) = saved_chat(25, cx);
    let id = chat.update(cx, |chat, _| chat.summary.id);
    let blocks: Vec<_> = (0..52)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("edited {i}")})
        })
        .collect();
    locked(&store).unwrap().seed_blocks(id, &blocks).unwrap();
    chat.update(cx, |chat, cx| chat.load(cx));
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        let rows = chat.transcript.read(cx).source_rows();
        assert_eq!(rows.last().unwrap().text, "edited 51");
    });
}

#[test]
fn handoff_names_the_same_turn_after_earlier_turns_load() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_, chat) = saved_chat(25, cx);
    let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = sent.clone();
    let _events = cx.update(|cx| {
        cx.subscribe(&chat, move |_, transfer: &Transfer, _| {
            log.borrow_mut().push(transfer.clone())
        })
    });
    for origin in [30, 10] {
        chat.update(cx, |chat, cx| {
            assert_eq!(chat.transcript.read(cx).storage_origin(), Some(origin));
            // The menu was opened on the answer at row 41 of the conversation.
            chat.finish_response_target(41, r#"{"provider":"claude"}"#, cx);
            chat.transcript
                .update(cx, |view, cx| view.reveal_storage_search(11, "message", cx));
        });
        cx.run_until_parked();
    }
    let sent = sent.borrow();
    assert_eq!(sent.len(), 2);
    for (transfer, origin) in sent.iter().zip([30, 10]) {
        assert_eq!(
            (transfer.origin, transfer.origin + transfer.end),
            (origin, 42)
        );
        assert_eq!(transfer.history[transfer.end - 1].text, "message 41");
    }
}

#[test]
fn recovery_keeps_the_failure_and_adopts_a_replaced_thread() {
    // Whole and paged chats recover the same way.
    for turns in [5, 25] {
        let cx = &mut vorkui::TestAppContext::new();
        let (store, chat) = saved_chat(turns, cx);
        chat.update(cx, |chat, cx| {
            chat.turn.state = TurnState::Settled(TurnOutcome::Failed);
            chat.status = "Provider exploded".into();
            locked(&store)
                .unwrap()
                .replace_provider_thread_for_test(chat.summary.id, "replacement");
            chat.recover_history_in_place(cx);
        });
        cx.run_until_parked();
        chat.update(cx, |chat, _| {
            assert_eq!(chat.status, "Provider exploded", "{turns} turns");
            assert_eq!(chat.summary.provider_id.as_deref(), Some("replacement"));
        });
    }
}

#[test]
fn a_failed_full_read_keeps_the_place_when_it_is_retried() {
    let cx = &mut vorkui::TestAppContext::new();
    let (store, chat) = saved_chat(25, cx);
    chat.update(cx, |chat, cx| {
        chat.transcript
            .update(cx, |view, cx| view.reveal_storage_search(35, "message", cx));
        assert!(!chat.transcript.read(cx).list.is_following_tail());
    });
    // The full read fails once.
    let broken = Arc::new(Mutex::new(Store::test(Path::new(":memory:")).unwrap()));
    chat.update(cx, |chat, cx| {
        chat.store = broken.clone();
        let poison = broken.clone();
        let _ = std::thread::spawn(move || {
            let _g = poison.lock().unwrap();
            panic!("poison")
        })
        .join();
        chat.load_complete(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.history_unloaded, "status: {}", chat.status);
        assert_eq!(
            chat.transcript.read(cx).source_rows().len(),
            20,
            "rows still shown"
        );
        chat.store = store.clone();
        chat.load(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(!chat.history_unloaded);
        assert!(
            !chat.transcript.read(cx).list.is_following_tail(),
            "jumped to the end"
        );
    });
}
