use super::*;

fn rich_source() -> Vec<Value> {
    vec![
        json!({"id":"prompt","role":"user","text":"Saved prompt","turn":{"provider":"codex","model_id":"saved","provider_turn_id":"saved-turn"}}),
        json!({"id":"tool","role":"tool","text":serde_json::to_string(&crate::tool::ToolCall{
            input: "🙂 café 漢字\n".repeat(20_000), output:"file contents".into(),
            ..crate::tool::ToolCall::new("run", "Bash")
        }).unwrap()}),
        json!({"id":"invisible","role":"assistant","internal":true,"text":"Retained hidden payload"}),
        json!({"id":"answer","role":"assistant","text":"Saved answer"}),
    ]
}
fn fixture() -> (Store, i64, Transcript) {
    fixture_at(Path::new(":memory:"))
}
fn fixture_at(path: &Path) -> (Store, i64, Transcript) {
    let store = Store::open_vorkspace(path).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    store.replace_blocks(id, &rich_source()).unwrap();
    let transcript = store.load(id).unwrap();
    (store, id, transcript)
}

#[test]
fn first_bookkeeping_writes_preserve_other_active_histories_and_reopen() {
    for separate_writer in [false, true] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        let (mut store, id, mut history) = fixture_at(&path);
        let other = store.create("codex", "/other").unwrap().id;
        let writer = separate_writer.then(|| Store::open_vorkspace(&path).unwrap());
        let actor = writer.as_ref().unwrap_or(&store);
        let target = other;
        let before = store.read_blocks(id).unwrap();
        let schema: i64 = store
            .conn
            .query_row("PRAGMA schema_version", [], |row| row.get(0))
            .unwrap();
        let submission = || crate::store::SubmissionInput {
            attempt_id: "reserved-once".into(),
            user_turn_id: "unsent-once".into(),
            payload_json: r#"{"text":"Keep this send"}"#.into(),
            user_turn: Some(json!({"id":"unsent-once","role":"user","text":"Keep this send"})),
        };
        assert!(
            actor
                .reserve_local_submission(target, submission())
                .unwrap()
                .created
        );
        let from = history.append(" continued after bookkeeping");
        store.write_rows(id, from, &history.rows[from..]).unwrap();
        assert_eq!(
            store
                .conn
                .query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            schema
        );
        assert_eq!(store.read_blocks(id).unwrap()[..3], before[..3]);
        drop(writer);
        drop(store);
        let reopened = Store::open_vorkspace(&path).unwrap();
        assert_eq!(reopened.load(id).unwrap().rows, history.rows);
        assert_eq!(reopened.read_blocks(id).unwrap()[1], before[1]);
        let receipt = reopened
            .reserve_local_submission(other, submission())
            .unwrap();
        assert!(
            !receipt.created,
            "reopening must not reserve a duplicate send"
        );
        assert_eq!(receipt.receipt.user_turn.unwrap()["text"], "Keep this send");
    }
}

#[test]
fn tail_saves_skip_rich_prefix_and_match_full_merge_across_appends_and_earlier_edits() {
    let (mut store, id, mut transcript) = fixture();
    for operation in 0..8 {
        let mut reference = store.read_blocks(id).unwrap();
        let start = match operation {
            0 | 1 | 4 => transcript.append(" continued 🙂"),
            2 => {
                let at = transcript.begin("user");
                transcript.append("Next prompt");
                at
            }
            3 => {
                let at = transcript.begin("assistant");
                transcript.append("Next answer");
                at
            }
            5 => {
                transcript.rows[0].text.push_str(" revised");
                0
            }
            6 => {
                let at = transcript.begin("assistant");
                transcript.append("a".repeat(crate::transcript::ROW_BYTES + 10).as_str());
                at
            }
            _ => transcript.append(" final"),
        };
        reference = blocks::merge(&reference, start, &transcript.rows[start..]).unwrap();
        HISTORY_READ_BYTES.with(|count| count.set(0));
        HISTORY_ENCODE_BYTES.with(|count| count.set(0));
        store
            .write_rows(id, start, &transcript.rows[start..])
            .unwrap();
        let read = HISTORY_READ_BYTES.with(|count| count.get());
        let encoded = HISTORY_ENCODE_BYTES.with(|count| count.get());
        if operation != 5 {
            assert!(
                encoded < 16_000,
                "An unchanged rich prefix was serialized: {encoded} bytes"
            );
            assert!(
                read < 16_000,
                "An unchanged rich prefix was read: {read} bytes"
            );
        }
        let stored = store.read_blocks(id).unwrap();
        // Appended block IDs are generated independently by the
        // straightforward reference; compare all other source fields.
        for (actual, expected) in stored.iter().zip(&reference) {
            let mut actual = actual.clone();
            let mut expected = expected.clone();
            actual.as_object_mut().unwrap().remove("id");
            expected.as_object_mut().unwrap().remove("id");
            assert_eq!(actual, expected);
        }
        assert_eq!(stored.len(), reference.len());
        assert_eq!(blocks::project(&stored).unwrap(), transcript.rows);
        assert_eq!(
            stored[1],
            rich_source()[1],
            "An unrelated update must preserve tool inputs and output"
        );
    }
}

#[test]
fn scalar_guards_reject_external_edits_but_allow_metadata() {
    for mutation in ["edit", "delete"] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        let mut store = Store::open_vorkspace(&path).unwrap();
        let id = store.create("codex", "/project").unwrap().id;
        store.replace_blocks(id, &rich_source()).unwrap();
        let mut transcript = store.load(id).unwrap();
        store.write_rows(id, transcript.rows.len(), &[]).unwrap();
        let external = Connection::open(&path).unwrap();
        external
            .execute(
                "UPDATE sessions SET title='Renamed',context_used=12 WHERE id=?1",
                [id],
            )
            .unwrap();
        let from = transcript.append(" after rename");
        store
            .write_rows(id, from, &transcript.rows[from..])
            .unwrap();
        match mutation {
            "edit" => {
                external.execute("UPDATE session_blocks SET block_json=json_set(block_json,'$.unknown.external',true) WHERE session_id=?1 AND position=0",[id]).unwrap();
            }
            "delete" => {
                external
                    .execute(
                        "DELETE FROM session_blocks WHERE session_id=?1 AND position=1",
                        [id],
                    )
                    .unwrap();
            }
            _ => unreachable!(),
        }
        let saved: Vec<Value> = store.read_blocks(id).unwrap();
        assert!(store
            .write_rows(id, from, &transcript.rows[from..])
            .unwrap_err()
            .contains("changed elsewhere"));
        assert_eq!(store.read_blocks(id).unwrap(), saved);
        drop(store);
        drop(external);
        let reopened = Store::read_vorkspace(&path).unwrap();
        assert_eq!(reopened.read_blocks(id).unwrap(), saved);
        assert_eq!(
            reopened.load(id).unwrap().rows,
            blocks::project(&saved).unwrap()
        );
    }
}

#[test]
fn failed_tail_transaction_keeps_the_prior_guard_and_all_durable_rows_for_retry() {
    let (mut store, id, mut transcript) = fixture();
    let before = store.read_blocks(id).unwrap();
    let revision = store.session_history_revision(id).unwrap();
    store.conn.execute_batch("CREATE TEMP TRIGGER reject_tail BEFORE UPDATE ON session_blocks WHEN NEW.block_id='answer' BEGIN SELECT RAISE(ABORT,'injected failure'); END").unwrap();
    transcript.rows[0].text.push_str(" changed");
    transcript
        .rows
        .last_mut()
        .unwrap()
        .text
        .push_str(" changed");
    assert!(store
        .write_rows(id, 0, &transcript.rows)
        .unwrap_err()
        .contains("injected failure"));
    assert_eq!(store.session_history_revision(id).unwrap(), revision);
    assert_eq!(store.read_blocks(id).unwrap(), before);
    store
        .conn
        .execute_batch("DROP TRIGGER reject_tail")
        .unwrap();
    store.write_rows(id, 0, &transcript.rows).unwrap();
    assert_eq!(store.load(id).unwrap().rows, transcript.rows);
    store.delete(id).unwrap();
    assert_eq!(
        store
            .conn
            .query_row("SELECT count(*) FROM session_history_revisions", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
        0
    );
}

#[test]
fn reopen_and_accepted_input_keep_unloaded_tool_payload_and_message_identity() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    store.replace_blocks(id, &rich_source()).unwrap();
    let mut transcript = store.load(id).unwrap();
    let at = transcript.append(" first save");
    store.write_rows(id, at, &transcript.rows[at..]).unwrap();
    let at = transcript.begin("user");
    transcript.append(&"Continue ".repeat(crate::transcript::ROW_BYTES));
    let receipt = transcript.rows.len();
    assert!(receipt > at + 1);
    transcript.attach_files(std::slice::from_ref(&path));
    HISTORY_READ_BYTES.with(|count| count.set(0));
    let mut writer = store.start_turn_history(id).unwrap();
    assert_eq!(writer.offset, at);
    assert_eq!(HISTORY_READ_BYTES.with(|count| count.get()), 0);
    store
        .write_turn_rows(
            id,
            0,
            &transcript.rows[at..],
            Some(crate::store::Prompt::LiveInput {
                input: &store.test_live_input(id, "live-input"),
                receipt: None,
            }),
            &mut writer,
        )
        .unwrap();
    assert!(HISTORY_READ_BYTES.with(|count| count.get()) < 16_000);
    HISTORY_ENCODE_BYTES.with(|count| count.set(0));
    let info = crate::agent::TurnInfo {
        model_id: Some("provider-model".into()),
        duration_ms: Some(0),
        ..Default::default()
    };
    store
        .save_turn_info(id, receipt, &info, &mut writer)
        .unwrap();
    assert!(HISTORY_READ_BYTES.with(|count| count.get()) < 16_000);
    assert!(HISTORY_ENCODE_BYTES.with(|count| count.get()) < 1024);
    let at = transcript.begin("assistant");
    transcript.append("Reply");
    store.write_rows(id, at, &transcript.rows[at..]).unwrap();
    drop(store);
    let mut reopened = Store::open_vorkspace(&path).unwrap();
    assert_eq!(reopened.load(id).unwrap().rows, transcript.rows);
    let (delivery, _) = reopened
        .local_submission_by_message(id, "live-input")
        .unwrap()
        .unwrap();
    assert_eq!(delivery.outcome.as_deref(), Some("completed"));
    assert_eq!(reopened.turn_receipts(id).unwrap()[&receipt], info);
    assert_eq!(reopened.read_blocks(id).unwrap()[1], rich_source()[1]);
    let at = transcript.append(" after reopen");
    reopened.write_rows(id, at, &transcript.rows[at..]).unwrap();
    let at = transcript.append(" incremental again");
    HISTORY_READ_BYTES.with(|count| count.set(0));
    reopened.write_rows(id, at, &transcript.rows[at..]).unwrap();
    assert!(HISTORY_READ_BYTES.with(|count| count.get()) < 16_000);
}
#[test]
fn block_ownership_cannot_move_between_sessions() {
    let (store, id, _) = fixture();
    let other = store.create("codex", "/project").unwrap();
    let other = other.id;
    let error = store
        .conn
        .execute(
            "UPDATE session_blocks SET session_id=?2 WHERE session_id=?1",
            params![id, other],
        )
        .unwrap_err();
    assert!(error.to_string().contains("ownership cannot be changed"));
}

#[test]
fn block_positions_are_unique() {
    let (store, id, _) = fixture();
    let before = store.read_blocks(id).unwrap();
    assert!(store
        .conn
        .execute(
            "UPDATE session_blocks SET position=0 WHERE session_id=?1",
            [id]
        )
        .is_err());
    assert_eq!(store.read_blocks(id).unwrap(), before);
}
#[test]
fn unrelated_schema_change_revalidates_each_transcript_without_reload() {
    let (mut store, first, mut first_history) = fixture();
    let second = store.create("codex", "/project").unwrap().id;
    store.replace_blocks(second, &rich_source()).unwrap();
    let mut second_history = store.load(second).unwrap();
    store
        .write_rows(second, second_history.rows.len(), &[])
        .unwrap();
    store
        .conn
        .execute_batch("CREATE TABLE unrelated_external_schema_change(value TEXT)")
        .unwrap();

    let from = first_history.begin("assistant");
    first_history.append("First writer continued");
    store
        .write_rows(first, from, &first_history.rows[from..])
        .unwrap();
    let from = second_history.begin("assistant");
    second_history.append("Second writer continued");
    store
        .write_rows(second, from, &second_history.rows[from..])
        .unwrap();

    assert_eq!(store.load(first).unwrap().rows, first_history.rows);
    assert_eq!(store.load(second).unwrap().rows, second_history.rows);
    assert_eq!(store.read_blocks(first).unwrap()[1], rich_source()[1]);
    assert_eq!(store.read_blocks(second).unwrap()[1], rich_source()[1]);
}

#[test]
fn altered_trigger_cannot_make_opaque_edits_look_like_unchanged_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let (mut store, id, mut transcript) = fixture_at(&path);
    let revision = store.session_history_revision(id).unwrap();
    let external = Connection::open(&path).unwrap();
    external
        .execute_batch("DROP TRIGGER block_updated")
        .unwrap();
    external.execute(
        "UPDATE session_blocks SET block_json=json_set(block_json,'$.future.external',true) WHERE session_id=?1 AND position=0",
        [id],
    ).unwrap();
    let unchanged: i64 = external
        .query_row(
            "SELECT revision FROM session_history_revisions WHERE session_id=?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(unchanged, revision);
    assert!(Store::open_vorkspace(&path).is_err());
    let from = transcript.begin("assistant");
    transcript.append("Do not overwrite a change hidden from the projection.");
    assert!(store
        .write_rows(id, from, &transcript.rows[from..])
        .is_err());
    let durable = store.read_blocks(id).unwrap();
    assert_eq!(durable[0]["future"]["external"], 1);
    assert_eq!(durable.len(), rich_source().len());
    assert_eq!(durable[1], rich_source()[1]);
}

#[test]
fn context_owner_predicate_skips_history_and_rechecks_the_binding_at_storage() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    store
        .seed_blocks(
            id,
            &[json!({"id":"reply","role":"assistant","text":"Stored"})],
        )
        .unwrap();
    store
        .conn
        .execute(
            "UPDATE session_blocks SET block_json='unavailable history'",
            [],
        )
        .unwrap();
    let current = crate::context::Usage {
        used: 12,
        window: Some(100),
    };
    let source = store.test_source(id).unwrap();
    assert!(store
        .save_context_usage_if_owner(&source, &current)
        .unwrap());
    let superseded = crate::context::Usage {
        used: 99,
        window: Some(100),
    };
    for stale in [
        crate::store::ProviderSource {
            provider: "claude".into(),
            ..source.clone()
        },
        crate::store::ProviderSource {
            provider_id: Some("other-thread".into()),
            ..source.clone()
        },
        crate::store::ProviderSource {
            project: "/other".into(),
            ..source
        },
    ] {
        assert!(!store
            .save_context_usage_if_owner(&stale, &superseded)
            .unwrap());
    }
    assert_eq!(store.context_usage(id).unwrap().unwrap().used, 12);
}
