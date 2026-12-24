use super::*;

fn source(later: usize) -> Vec<Value> {
    let mut blocks = vec![json!({
        "id":"card", "role":"assistant", "text":"Card preface", "sentAt":123,
        "botCard":{"type":"document","documentId":"design","title":"Old",
            "future":{"opaque":[1,2,3]}},
        "future":{"rich":true}, "turn":{"provider_turn_id":"turn","provider":"codex","model_id":"saved"}
    })];
    blocks.extend((0..later).map(|i| {
        json!({"id":format!("later-{i}"),
            "role":if i % 2 == 0 {"user"} else {"assistant"}, "text":"x".repeat(2048),
            "future":{"ordinal":i}})
    }));
    blocks
}
fn setup(path: &Path, later: usize) -> (Store, i64, Vec<Value>, Value) {
    let store = Store::open_vorkspace(path).unwrap();
    let id = store.create("codex", "/synthetic-card-project").unwrap().id;
    let blocks = source(later);
    store.replace_blocks(id, &blocks).unwrap();
    let history = store.load(id).unwrap();
    let expected = serde_json::from_str(
        &history
            .rows
            .iter()
            .find(|r| r.role == "bot-card")
            .unwrap()
            .text,
    )
    .unwrap();
    (store, id, blocks, expected)
}
fn title(expected: &Value, text: &str) -> Value {
    let mut next = expected.clone();
    next["title"] = json!(text);
    next
}

#[test]
fn card_save_reopen_preserves_rich_owner_later_blocks_receipts_and_references() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cards.db");
    let (store, id, mut blocks, expected) = setup(&path, 32);
    let desired = title(&expected, "New");
    let mut partial = expected.clone();
    partial.as_object_mut().unwrap().remove("future");
    assert!(store
        .refresh_bot_card(id, &partial, &title(&partial, "Partial"))
        .unwrap()
        .is_none());
    store.loaded_revisions.borrow_mut().clear();
    let row = store
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&row.text).unwrap(), desired);
    assert_eq!(row.sent_at, Some(123));
    drop(store);
    let reopened = Store::open_vorkspace(&path).unwrap();
    blocks[0]["botCard"]["title"] = json!("New");
    assert_eq!(reopened.read_blocks(id).unwrap(), blocks);
    let history = reopened.load(id).unwrap();
    assert_eq!(
        history.rows.iter().filter(|r| r.role == "bot-card").count(),
        1
    );
}

#[test]
fn card_cas_rejects_delayed_reply_deletion_replacement_and_reference_change() {
    let (store, id, _, expected) = setup(Path::new(":memory:"), 2);
    let desired = title(&expected, "New");
    store
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .unwrap();
    let changes = store.conn.total_changes();
    assert!(store
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .is_some());
    assert_eq!(store.conn.total_changes(), changes);
    assert!(store
        .refresh_bot_card(id, &expected, &title(&expected, "Delayed"))
        .unwrap()
        .is_none());
    let mut invalid = desired.clone();
    invalid["sessionId"] = json!(123);
    assert!(store.refresh_bot_card(id, &desired, &invalid).is_err());
    store.conn.execute("UPDATE session_blocks SET block_json=json_remove(block_json,'$.botCard') WHERE session_id=?1 AND block_id='card'",[id]).unwrap();
    assert!(store
        .refresh_bot_card(id, &desired, &expected)
        .unwrap()
        .is_none());
    store
        .conn
        .execute(
            "DELETE FROM session_blocks WHERE session_id=?1 AND block_id='card'",
            [id],
        )
        .unwrap();
    assert!(store
        .refresh_bot_card(id, &desired, &expected)
        .unwrap()
        .is_none());
}

#[test]
fn local_card_commit_never_blesses_an_external_revision() {
    let (mut store, id, _, expected) = setup(Path::new(":memory:"), 2);
    let mut transcript = store.load(id).unwrap();
    store.write_rows(id, transcript.rows.len(), &[]).unwrap();
    let desired = title(&expected, "New");
    store
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .unwrap();
    let index_revision = store.loaded_revisions.borrow()[&id];
    assert_eq!(index_revision, store.session_history_revision(id).unwrap());
    // A provider loaded before the refresh appends only its new tail.
    let at = transcript.begin("assistant");
    transcript.append("Later provider append");
    store.write_rows(id, at, &transcript.rows[at..]).unwrap();
    store.conn.execute("UPDATE session_blocks SET block_json=json_set(block_json,'$.external',1) WHERE session_id=?1 AND block_id='later-0'",[id]).unwrap();
    let next = title(&desired, "Newest");
    store
        .refresh_bot_card(id, &desired, &next)
        .unwrap()
        .unwrap();
    assert!(store.write_rows(id, at, &transcript.rows[at..]).is_err());
    assert_eq!(store.read_blocks(id).unwrap()[1]["external"], 1);
    assert_eq!(
        store.read_blocks(id).unwrap().last().unwrap()["text"],
        "Later provider append"
    );
}

#[test]
fn card_edit_allows_provider_tail_but_rejects_stale_card_rows_and_external_edits() {
    for external in [false, true] {
        let (mut store, id, _, expected) = setup(Path::new(":memory:"), 2);
        let mut transcript = store.load(id).unwrap();
        let desired = title(&expected, "New");
        store
            .refresh_bot_card(id, &expected, &desired)
            .unwrap()
            .unwrap();
        let newest = title(&desired, "Newest");
        store
            .refresh_bot_card(id, &desired, &newest)
            .unwrap()
            .unwrap();
        assert!(store.write_rows(id, 0, &transcript.rows).is_err());
        if external {
            store.conn.execute("UPDATE session_blocks SET block_json=json_set(block_json,'$.external',1) WHERE session_id=?1 AND block_id='later-0'", [id]).unwrap();
        }
        let at = transcript.begin("user");
        transcript.append("Synthetic follow up");
        let result = store.deliver_message(id, at, &transcript.rows[at..], "follow-up");
        assert_eq!(result.is_err(), external);
        assert_eq!(
            store.read_blocks(id).unwrap()[0]["botCard"]["title"],
            "Newest"
        );
        if !external {
            let (delivery, _) = store
                .local_submission_by_message(id, "follow-up")
                .unwrap()
                .unwrap();
            assert_eq!(delivery.outcome.as_deref(), Some("completed"));
        }
    }
}

#[test]
fn local_card_guards_survive_tail_saves_and_reject_stale_full_history() {
    for warm in [true, false] {
        for append in [false, true] {
            let (mut store, id, _, expected) = setup(Path::new(":memory:"), 2);
            let mut transcript = store.load(id).unwrap();
            if warm {
                store.write_rows(id, transcript.rows.len(), &[]).unwrap();
            }
            let desired = title(&expected, "Refreshed");
            store
                .refresh_bot_card(id, &expected, &desired)
                .unwrap()
                .unwrap();
            if append {
                let at = transcript.begin("assistant");
                transcript.append("Provider tail from before the card refresh");
                store.write_rows(id, at, &transcript.rows[at..]).unwrap();
            }
            let before = store.read_blocks(id).unwrap();
            assert!(
                store.write_rows(id, 0, &transcript.rows).is_err(),
                "An older transcript must not revert the card: warm={warm}, append={append}"
            );
            assert_eq!(store.read_blocks(id).unwrap(), before);
        }
    }
}

#[test]
fn failed_card_transaction_rolls_back_and_subsequent_refresh_can_retry() {
    let (store, id, before, expected) = setup(Path::new(":memory:"), 8);
    let desired = title(&expected, "New");
    store.conn.execute_batch("CREATE TRIGGER fail_card BEFORE UPDATE ON session_blocks BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
    assert!(store.refresh_bot_card(id, &expected, &desired).is_err());
    assert_eq!(store.read_blocks(id).unwrap(), before);
    store.conn.execute_batch("DROP TRIGGER fail_card").unwrap();
    assert!(store
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .is_some());
}

#[test]
fn early_card_save_does_bounded_work_and_no_op_refresh_is_read_only() {
    for later in [16, 2048] {
        let (store, id, _, expected) = setup(Path::new(":memory:"), later);
        let desired = title(&expected, "New");
        HISTORY_READ_BYTES.with(|n| n.set(0));
        HISTORY_ENCODE_BYTES.with(|n| n.set(0));
        store
            .refresh_bot_card(id, &expected, &desired)
            .unwrap()
            .unwrap();
        assert!(HISTORY_READ_BYTES.with(|n| n.get()) < 1024);
        assert!(HISTORY_ENCODE_BYTES.with(|n| n.get()) < 1024);
        let changes = store.conn.total_changes();
        store
            .refresh_bot_card(id, &desired, &desired)
            .unwrap()
            .unwrap();
        assert_eq!(store.conn.total_changes(), changes);
    }
}

#[test]
fn card_refresh_waits_for_a_running_turn_and_applies_after_it_settles() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("turn-cards.db");
    let (turn, id, _, expected) = setup(&path, 2);
    turn.reserve_local_submission(
        id,
        crate::store::SubmissionInput {
            attempt_id: "turn".into(),
            user_turn_id: "prompt".into(),
            payload_json: "{}".into(),
            user_turn: None,
        },
    )
    .unwrap();
    assert!(turn.dispatch_local_submission("turn").unwrap().claimed);
    let mut rows = Transcript::default();
    let mut writer = turn.start_turn_history(id).unwrap();
    let at = rows.begin("assistant");
    rows.append("Working");
    turn.write_turn_rows(id, at, &rows.rows[at..], None, &mut writer)
        .unwrap();

    let view = Store::open_vorkspace(&path).unwrap();
    let desired = title(&expected, "Rewritten summary");
    assert!(view
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .is_none());

    rows.append(" and compacting");
    turn.write_turn_rows(id, at, &rows.rows, None, &mut writer)
        .unwrap();
    turn.settle_local_submission("turn", "completed", None)
        .unwrap();

    let row = view
        .refresh_bot_card(id, &expected, &desired)
        .unwrap()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&row.text).unwrap(), desired);
    let saved = Store::open_vorkspace(&path).unwrap().load(id).unwrap();
    assert!(saved
        .rows
        .iter()
        .any(|r| r.text == "Working and compacting"));
    assert!(saved
        .rows
        .iter()
        .any(|r| r.role == "bot-card" && r.text.contains("Rewritten summary")));
}
