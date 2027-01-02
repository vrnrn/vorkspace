use super::*;

fn indexed_conversation(
    dir: &tempfile::TempDir,
    rows: usize,
) -> (vorkspace_core::store::Store, i64) {
    let store =
        vorkspace_core::store::Store::open_vorkspace(&dir.path().join("history.db")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks: Vec<_> = (0..rows)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("needle {i}")})
        })
        .collect();
    store.seed_blocks(id, &blocks).unwrap();
    (store, id)
}

#[test]
fn indexed_bot_pages_reveal_saved_global_rows_and_keep_scroll_anchor() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let (store, id) = indexed_conversation(&dir, 70);
    let mut page = store.indexed_history_page(id, None, 10).unwrap();
    assert_eq!(page.global_start, 50);
    let prepared = PreparedHistory::new(std::mem::take(&mut page.rows));
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let view = cx.new_entity(|_| TranscriptView::new());
    let key = view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        view.install_storage_history(page, prepared, store.clone(), id, cx);
        assert_eq!(view.source.len(), 20);
        assert_eq!(view.storage_origin(), Some(50));
        view.list.pause_following_tail();
        view.list.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(7.),
        });
        let key = view.rows[4].key;
        view.expanded.insert(2);
        view.expanded_prompts.insert(2);
        key
    });
    let poison = store.clone();
    let _ = std::thread::spawn(move || {
        let _guard = poison.lock().unwrap();
        panic!("simulate a temporarily unavailable store");
    })
    .join();
    view.update(cx, |view, cx| view.load_older_history(cx));
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(view.storage_origin(), Some(50));
        assert!(view.storage_history.as_ref().unwrap().error.is_some());
        assert!(view.storage_has_older());
    });
    store.clear_poison();
    view.update(cx, |view, cx| {
        view.load_older_history(cx);
        view.load_older_history(cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(view.storage_origin(), Some(30));
        assert_eq!(view.source.len(), 40);
        assert!(view.expanded.contains(&22));
        assert!(view.expanded_prompts.contains(&22));
        let offset = view.list.logical_scroll_top();
        assert_eq!(view.rows[offset.item_ix].key, (key.0 + 20, key.1));
        assert_eq!(offset.offset_in_item, px(7.));
        view.reveal_storage_search(1, "needle", cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(view.storage_origin(), Some(0));
        let hit = view.search_match.as_ref().unwrap();
        assert_eq!(
            (hit.start, hit.pattern.as_ref().unwrap().as_str()),
            (1, "needle")
        );
        assert_eq!(view.source.len(), 70);
    });
}

fn long_bot(turns: usize) -> Vec<Row> {
    (0..turns).flat_map(|turn| [
            Row { role: "user".into(), text: format!("Question {turn}"), first: true, sent_at: Some(turn as u64) },
            Row { role: "assistant".into(), text: format!("Answer **{turn}**.\n\nA second paragraph with [a link](https://example.com)."), first: true, sent_at: None },
        ]).collect()
}

#[test]
fn snapshot_tail_shorter_than_the_bot_page_reveals_the_retained_prefix() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        let rows = long_bot(25);
        view.install_prepared_history(PreparedHistory::new(rows.clone()), cx);
        assert_eq!(view.history_start, 30);
        view.install_rows(rows[..2].to_vec(), cx);
        assert_eq!(view.source_rows(), &rows[..2]);
        assert_eq!(view.history_start, 0);
        assert!(
            view.rows
                .iter()
                .any(|row| matches!(&row.body, Body::Markdown(markdown)
                if crate::markdown::selection_text(markdown).contains("Answer 0.")))
        );
        assert!(view.rows.iter().all(|row| row.key.0 < 2));
    });
}

#[test]
fn shorter_prepared_snapshot_removes_tail_and_keeps_open_page_and_reading_anchor() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        view.install_prepared_history(PreparedHistory::new(long_bot(25)), cx);
        view.load_older_history(cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert_eq!(view.history_start, 10);
        view.list.pause_following_tail();
        let item_ix = view.rows.iter().position(|row| row.key.0 == 11).unwrap();
        view.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(7.),
        });
        let key = view.rows[item_ix].key;
        let mut replacement = long_bot(20);
        // This lies before the newly prepared recent page, so its reused
        // parser must accept the replacement source rather than retain
        // the old Markdown tree.
        replacement[11].text = "Changed **older** answer.".into();
        view.install_prepared_history(PreparedHistory::new(replacement.clone()), cx);
        assert_eq!(view.source_rows(), replacement);
        assert_eq!(view.history_start, 10, "the opened older page stays open");
        assert_eq!(view.messages[0].start, 10);
        assert!(view.rows.iter().any(|row| row.key.0 == 11
            && matches!(&row.body, Body::Markdown(markdown)
                    if crate::markdown::selection_text(markdown) == "Changed older answer.")));
        assert!(
            view.rows.iter().all(|row| row.key.0 < 40),
            "deleted rows cannot linger for exit animations"
        );
        assert!(view.motions.is_empty());
        assert!(!view.list.is_following_tail());
        let restored = view.list.logical_scroll_top();
        assert_eq!(view.rows[restored.item_ix].key, key);
        assert_eq!(restored.offset_in_item, px(7.));
    });
}

#[test]
fn empty_prepared_snapshot_clears_source_rows_and_stale_interaction_state() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.install_prepared_history(PreparedHistory::new(long_bot(2)), cx);
        view.turns.insert(1, Default::default());
        view.expanded.insert(1);
        view.list.pause_following_tail();
        view.list.scroll_to(ListOffset {
            item_ix: view.rows.len() - 1,
            offset_in_item: px(3.),
        });
        view.install_prepared_history(PreparedHistory::new(vec![]), cx);
        assert!(view.source.is_empty());
        assert_eq!(view.source_bytes, 0);
        assert!(view.messages.is_empty());
        assert!(view.rows.is_empty());
        assert!(view.turns.is_empty());
        assert!(view.expanded.is_empty());
        assert!(view.motions.is_empty());
        assert_eq!(view.list.item_count(), 1, "only the empty footer remains");
        assert_eq!(view.list.logical_scroll_top().item_ix, 0);
        assert!(!view.list.is_following_tail());
    });
}

#[test]
fn long_conversations_prepare_recent_turns_and_accept_live_patches() {
    let cx = &mut vorkui::TestAppContext::new();
    for bot in [false, true] {
        let source = long_bot(5_000);
        let prepared = PreparedHistory::new(source);
        assert_eq!(prepared.parsers.len(), PAGE_TURNS);
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            if bot {
                view.bot_mode("visor", 0xffffff, "Bot");
            }
            view.install_prepared_history(prepared, cx);
            assert_eq!(view.source.len(), 10_000);
            assert_eq!(view.messages.len(), PAGE_TURNS * 2);
            assert!(
                view.rows.len() < 100,
                "initial layout must depend on the recent page"
            );
            assert_eq!(view.messages[0].start, 9_980);
            assert_eq!(
                view.source[0].text, "Question 0",
                "the archived source remains available"
            );
            view.streaming = true;
            let mut next = long_bot(1);
            next[0].text = "New question".into();
            next[1].text = "New answer".into();
            view.patch(10_000, next, cx);
            assert_eq!(view.source.len(), 10_002);
            assert!(view.messages.len() <= (PAGE_TURNS + 1) * 2);
            assert_eq!(view.messages.last().unwrap().start, 10_001);
            assert_eq!(view.source[0].text, "Question 0");
        });
    }
}

#[test]
fn internal_bot_reports_also_keep_the_initial_display_bounded() {
    let cx = &mut vorkui::TestAppContext::new();
    let mut rows = long_bot(1_000);
    for row in &mut rows {
        if row.is_prompt() {
            row.role = "bot-system".into();
        }
    }
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        view.install_prepared_history(PreparedHistory::new(rows), cx);
        assert_eq!(view.messages.len(), PAGE_TURNS * 2);
        assert_eq!(view.messages[0].start, 1_980);
        assert!(view.rows.len() < 100);
        assert!(
            view.rows
                .iter()
                .any(|row| matches!(row.body, Body::WorkLine { .. }))
        );
        assert_eq!(view.source.len(), 2_000);
    });
}

#[test]
fn bot_group_cache_follows_changed_prompt_boundaries() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        let mut rows = long_bot(2);
        rows[2].role = "bot-system".into();
        view.patch(0, rows, cx);
        assert_eq!(view.bot_group_start(3), 1);
        let mut prompt = view.source[2].clone();
        prompt.role = "user".into();
        view.patch(2, vec![prompt], cx);
        assert_eq!(view.bot_group_start(3), 3);
    });
}

#[test]
fn older_bot_pages_preserve_the_reading_anchor_and_search_reaches_archived_rows() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    let (key, offset) = view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        view.install_prepared_history(PreparedHistory::new(long_bot(35)), cx);
        view.list.pause_following_tail();
        let offset = ListOffset {
            item_ix: 4,
            offset_in_item: px(7.),
        };
        view.list.scroll_to(offset);
        let key = view.rows[4].key;
        view.load_older_history(cx);
        view.load_older_history(cx);
        (key, offset.offset_in_item)
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| {
        assert!(!view.history_loading);
        assert_eq!(
            view.messages[0].start, 30,
            "one request adds ten earlier turns"
        );
        let restored = view.list.logical_scroll_top();
        assert_eq!(view.rows[restored.item_ix].key, key);
        assert_eq!(restored.offset_in_item, offset);
        view.reveal_search(1, "Answer", cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let hit = view.search_match.as_ref().unwrap();
        assert_eq!(
            (hit.start, hit.pattern.as_ref().unwrap().as_str()),
            (1, "Answer")
        );
        assert!(view.messages.iter().any(|message| message.start == 1));
        assert_eq!(view.source.len(), 70);
    });
}

#[test]
fn replacing_history_discards_an_in_flight_bot_page() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("visor", 0xffffff, "Bot");
        view.install_prepared_history(PreparedHistory::new(long_bot(25)), cx);
        view.load_older_history(cx);
        view.install_rows(long_bot(1), cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert!(!view.history_loading);
        assert_eq!(view.source.len(), 2);
        assert_eq!(view.messages.len(), 2);
        assert_eq!(view.history_start, 0);
    });
    view.update(cx, |view, cx| view.install_rows(Vec::new(), cx));
    view.update(cx, |view, _| {
        assert!(view.source.is_empty() && view.messages.is_empty());
        assert_eq!(view.history_start, 0);
    });
}

fn rows() -> Vec<Row> {
    vec![
        Row {
            role: "user".into(),
            text: "Find the needle".into(),
            first: true,
            sent_at: Some(7),
        },
        Row {
            role: "assistant".into(),
            text: "needle answer\n\nsecond paragraph".into(),
            first: true,
            sent_at: Some(8),
        },
    ]
}

#[test]
fn suspended_history_releases_payload_and_restores_search_folds_and_scroll() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.visible(false, cx);
        let original = rows();
        view.patch(0, original.clone(), cx);
        view.reveal_search(1, "needle", cx);
        view.work_folds.insert(1, false);
        let offset = view.list.logical_scroll_top();
        let key = view.rows.get(offset.item_ix).unwrap().key;
        assert!(view.history_weight() > 0);
        let epoch = view.source_revision;
        assert!(view.suspend_history(cx));
        assert!(view.source.is_empty() && view.rows.is_empty() && view.messages.is_empty());
        assert_eq!(view.history_weight(), 0);
        assert_ne!(view.source_revision, epoch);
        assert!(!view.suspend_history(cx));
        view.restore_history(original.clone(), cx);
        assert_eq!(view.source.len(), original.len());
        assert_eq!(view.source[0].sent_at, Some(7));
        let hit = view.search_match.as_ref().unwrap();
        assert_eq!(
            (hit.start, hit.pattern.as_ref().unwrap().as_str()),
            (1, "needle")
        );
        assert!(view.expanded.contains(&1));
        assert_eq!(view.work_folds.get(&1), Some(&false));
        assert!(!view.list.is_following_tail());
        let restored = view.list.logical_scroll_top();
        assert_eq!(view.rows[restored.item_ix].key, key);
        assert_eq!(restored.offset_in_item, offset.offset_in_item);
    });
}

#[test]
fn visible_and_running_histories_are_pinned() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.patch(0, rows(), cx);
        assert!(!view.suspend_history(cx));
        view.visible(false, cx);
        view.streaming = true;
        assert!(!view.suspend_history(cx));
        view.streaming = false;
        assert!(view.suspend_history(cx));
        view.restore_history(Vec::new(), cx);
        assert!(view.source.is_empty());
        assert!(view.history_position.is_none());
    });
}

#[test]
fn a_suspended_window_returns_with_its_state_after_the_conversation_grew() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let block = |i: usize| {
        let role = if i.is_multiple_of(2) {
            "user"
        } else {
            "assistant"
        };
        serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("text {i}")})
    };
    store
        .seed_blocks(id, &(0..50).map(block).collect::<Vec<_>>())
        .unwrap();
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let read = || {
        let store = vorkspace_core::store::locked(&store).unwrap();
        let mut page = store.indexed_history_page(id, None, 10).unwrap();
        let prepared = PreparedHistory::new(std::mem::take(&mut page.rows));
        (page, prepared)
    };
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        let (page, prepared) = read();
        view.install_storage_history(page, prepared, store.clone(), id, cx);
        assert_eq!(view.storage_origin(), Some(30));
        // Global rows 31 and 45. The first falls out of the next window.
        view.expanded.extend([1, 15]);
        view.visible = false;
        view.list.follow_tail();
        assert!(view.suspend_history(cx));
        assert_eq!(view.storage_origin(), None);
        assert_eq!(view.suspended_anchor(), None);
    });
    vorkspace_core::store::locked(&store)
        .unwrap()
        .seed_blocks(id, &(0..54).map(block).collect::<Vec<_>>())
        .unwrap();
    view.update(cx, |view, cx| {
        let (page, prepared) = read();
        view.restore_storage_history(page, prepared, store.clone(), id, cx);
        assert_eq!(view.storage_origin(), Some(34));
        assert_eq!(view.source.last().unwrap().text, "text 53");
        assert_eq!(view.expanded, HashSet::from([11]));
        assert!(view.list.is_following_tail());

        // A reader who left higher up needs those rows, by their place in the
        // whole conversation.
        view.list.pause_following_tail();
        let item_ix = view.rows.iter().position(|row| row.key.0 == 4).unwrap();
        view.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(3.),
        });
        assert!(view.suspend_history(cx));
        assert_eq!(view.suspended_anchor(), Some(38));
        let rows = vorkspace_core::store::locked(&store)
            .unwrap()
            .load(id)
            .unwrap()
            .rows;
        view.restore_prepared_history(PreparedHistory::for_restore(rows, Some(38)), cx);
        let top = view.list.logical_scroll_top();
        assert_eq!(view.rows[top.item_ix].key.0, 38);
        assert_eq!(top.offset_in_item, px(3.));
        assert!(view.expanded.contains(&45));
    });
}

#[test]
fn a_search_match_stays_on_its_message_after_the_window_is_released() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks: Vec<_> = (0..50)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("text {i}")})
        })
        .collect();
    store.seed_blocks(id, &blocks).unwrap();
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        let mut page = store
            .lock()
            .unwrap()
            .indexed_history_page(id, None, 10)
            .unwrap();
        let prepared = PreparedHistory::new(std::mem::take(&mut page.rows));
        view.install_storage_history(page, prepared, store.clone(), id, cx);
        view.reveal_storage_search(41, "text", cx);
        let at = view.search_match.as_ref().unwrap().start;
        assert_eq!(view.source[at].text, "text 41");
        view.visible = false;
        assert!(view.suspend_history(cx));
        let anchor = view.suspended_anchor();
        assert!(anchor.is_some());
        let rows = store.lock().unwrap().load(id).unwrap().rows;
        view.restore_prepared_history(PreparedHistory::for_restore(rows, anchor), cx);
        let at = view.search_match.as_ref().unwrap().start;
        assert_eq!(view.source[at].text, "text 41");
    });
}

#[test]
fn a_slow_page_cannot_restore_a_dismissed_or_superseded_search() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let (store, id) = indexed_conversation(&dir, 80);
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    for dismiss in [true, false] {
        let mut page = store
            .lock()
            .unwrap()
            .indexed_history_page(id, None, 10)
            .unwrap();
        let prepared = PreparedHistory::new(std::mem::take(&mut page.rows));
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.install_storage_history(page, prepared, store.clone(), id, cx);
            assert_eq!(view.storage_origin(), Some(60));
            view.reveal_storage_search(1, "needle 1", cx);
            if dismiss {
                view.clear_search_match(cx);
            } else {
                view.reveal_storage_search(79, "needle 79", cx);
            }
        });
        cx.run_until_parked();
        view.update(cx, |view, _| {
            let origin = view.storage_origin().unwrap();
            assert_eq!(
                view.search_match_row().map(|at| at + origin),
                (!dismiss).then_some(79)
            );
            assert_eq!(origin, 40, "finish only the page already in progress");
        });
    }
}

#[test]
fn a_refreshed_page_extends_the_window_without_moving_the_reader() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let (store, id) = indexed_conversation(&dir, 70);
    let mut page = store.indexed_history_page(id, None, 10).unwrap();
    let prepared = PreparedHistory::new(std::mem::take(&mut page.rows));
    let store = std::sync::Arc::new(std::sync::Mutex::new(store));
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.install_storage_history(page, prepared, store.clone(), id, cx);
        view.load_older_history(cx);
    });
    cx.run_until_parked();
    let grown: Vec<_> = (0..74)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            let more = if i == 69 { " and more" } else { "" };
            serde_json::json!({"id":format!("block-{i}"),"role":role,"text":format!("needle {i}{more}")})
        })
        .collect();
    let read = |blocks: &[serde_json::Value]| {
        let store = store.lock().unwrap();
        store.seed_blocks(id, blocks).unwrap();
        store.indexed_history_page(id, None, 10).unwrap()
    };
    let mut page = read(&grown);
    view.update(cx, |view, cx| {
        view.list.pause_following_tail();
        view.list.scroll_to(ListOffset {
            item_ix: 4,
            offset_in_item: px(7.),
        });
        let key = view.rows[4].key;
        assert!(view.refresh_storage_history(&mut page, cx));
        assert_eq!(view.storage_origin(), Some(30));
        assert_eq!(view.source.len(), 44);
        assert_eq!(view.source[39].text, "needle 69 and more");
        assert_eq!(view.source[43].text, "needle 73");
        let offset = view.list.logical_scroll_top();
        assert_eq!(view.rows[offset.item_ix].key, key);
        assert_eq!(offset.offset_in_item, px(7.));
    });
    // A conversation that lost rows or was rewritten is not a continuation.
    let mut shorter = read(&grown[..72]);
    let mut rewritten = read(&[serde_json::json!({"id":"new","role":"user","text":"Other"})]);
    view.update(cx, |view, cx| {
        assert!(!view.refresh_storage_history(&mut shorter, cx));
        assert!(!view.refresh_storage_history(&mut rewritten, cx));
        assert_eq!(view.source.len(), 44);
    });
}
