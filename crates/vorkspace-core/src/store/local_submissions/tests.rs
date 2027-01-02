use super::*;
use serde_json::json;
use std::sync::{Arc, Barrier};
use std::thread;

fn saved_owner(conn: &Connection) {
    conn.execute("INSERT INTO sessions(id,cwd,harness,title,created_at,updated_at) VALUES(?1,'/repo','codex','Fixture',0,0)", [1]).unwrap();
}

fn db() -> Store {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    saved_owner(&store.conn);
    store
}
fn input(id: &str) -> SubmissionInput {
    SubmissionInput {
        attempt_id: id.into(),
        user_turn_id: id.into(),
        payload_json: r#"{"cwd":"/repo","text":"hello","attachments":[{"data":"exact"}]}"#.into(),
        user_turn: Some(json!({"id":id,"role":"user","text":"hello"})),
    }
}

#[test]
fn the_latest_reservation_wins_for_recovery_even_if_the_clock_moves_back() {
    let store = db();
    for (id, outcome) in [("first", "interrupted"), ("next", "failed")] {
        store.reserve_local_submission(1, input(id)).unwrap();
        store.dispatch_local_submission(id).unwrap();
        store.settle_local_submission(id, outcome, None).unwrap();
    }
    store
        .conn
        .execute(
            "UPDATE local_submissions SET created_at=0 WHERE attempt_id='next'",
            [],
        )
        .unwrap();
    assert!(!store.last_send_interrupted(1).unwrap());
}

#[test]
fn a_missing_session_owner_cannot_create_an_unreachable_receipt() {
    let conn = db();
    conn.conn.execute("DELETE FROM sessions", []).unwrap();
    assert!(reserve(&conn.conn, input("orphan"))
        .unwrap_err()
        .contains("has not been saved"));
    assert!(get(&conn.conn, "orphan").unwrap().is_none());
    assert!(dispatch(&conn.conn, "orphan").is_err());
}

#[test]
fn matching_ids_share_one_reservation_and_only_one_dispatch_claim() {
    let conn = db();
    let first = reserve(&conn.conn, input("same")).unwrap();
    assert!(first.created);
    assert!(!reserve(&conn.conn, input("same")).unwrap().created);
    assert!(dispatch(&conn.conn, "same").unwrap().claimed);
    assert!(!dispatch(&conn.conn, "same").unwrap().claimed);
    settle(&conn.conn, "same", "completed", None).unwrap();
    let duplicate = reserve(&conn.conn, input("same")).unwrap();
    assert!(!duplicate.created);
    assert_eq!(duplicate.receipt.outcome.as_deref(), Some("completed"));
}

#[test]
fn retries_follow_reservation_order_even_when_the_clock_stalls_or_reverses() {
    let store = db();
    let report = |attempt: &str| SubmissionInput {
        attempt_id: attempt.into(),
        user_turn: Some(json!({"id":"batch","role":"user","text":"Result","internal":true})),
        ..input("batch")
    };
    reserve(&store.conn, report("refused")).unwrap();
    settle(&store.conn, "refused", "failed", Some("Rejected".into())).unwrap();
    reserve(&store.conn, report("retry")).unwrap();
    dispatch(&store.conn, "retry").unwrap();
    settle(&store.conn, "retry", "interrupted", Some("Stopped".into())).unwrap();
    for clock in [1, 0] {
        store.conn.execute(
            "UPDATE local_submissions SET created_at=CASE WHEN attempt_id='retry' THEN ?1 ELSE 1 END",
            [clock],
        ).unwrap();
        let (receipt, _) = store
            .local_submission_by_message(1, "batch")
            .unwrap()
            .unwrap();
        assert_eq!(receipt.attempt_id, "retry");
        assert_eq!(receipt.outcome.as_deref(), Some("interrupted"));
    }
    assert!(reserve(&store.conn, report("stale-button")).is_err());
}

#[test]
fn changed_payload_attachments_or_scope_never_reuses_an_id() {
    let conn = db();
    reserve(&conn.conn, input("same")).unwrap();
    for field in ["payload", "attachments", "session", "turn"] {
        let mut changed = input("same");
        let mut session = 1;
        match field {
            "payload" => changed.payload_json = r#"{"text":"changed"}"#.into(),
            "attachments" => changed.payload_json = r#"{"attachments":[{"data":"other"}]}"#.into(),
            "session" => session = conn.create("codex", "/repo").unwrap().id,
            "turn" => {
                changed.user_turn_id = "different".into();
                changed.user_turn = None;
            }
            _ => unreachable!(),
        }
        assert!(
            reserve_checked(&conn.conn, None, session, changed, || Ok(()))
                .unwrap_err()
                .contains("different scope or content")
        );
    }
}

#[test]
fn concurrent_connections_reserve_only_one_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shared.db");
    let first = Store::test(&path).unwrap();
    saved_owner(&first.conn);
    drop(first);
    let barrier = Arc::new(Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let path = path.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let conn = Store::test(&path).unwrap();
                conn.conn
                    .busy_timeout(std::time::Duration::from_secs(5))
                    .unwrap();
                barrier.wait();
                reserve(&conn.conn, input("concurrent")).unwrap().created
            })
        })
        .collect();
    let count = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .filter(|created| *created)
        .count();
    assert_eq!(count, 1);
}

#[test]
fn reopen_allows_retry_before_dispatch_and_preserves_uncertainty_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reopen.db");
    let conn = Store::test(&path).unwrap();
    saved_owner(&conn.conn);
    for id in ["before", "after", "live-owner", "this-owner"] {
        reserve(&conn.conn, input(id)).unwrap();
    }
    dispatch(&conn.conn, "after").unwrap();
    conn.conn.execute("UPDATE local_submissions SET owner_instance='dead',owner_pid=2147483647 WHERE attempt_id IN ('before','after')", []).unwrap();
    conn.conn.execute("UPDATE local_submissions SET owner_instance='another-live-instance' WHERE attempt_id='live-owner'", []).unwrap();
    drop(conn);
    let conn = Store::test(&path).unwrap();
    recover_unresolved(&conn.conn, None).unwrap();
    let before = get(&conn.conn, "before").unwrap().unwrap();
    assert_eq!(before.phase, "settled");
    assert_eq!(before.outcome.as_deref(), Some("failed"));
    assert_eq!(
        get(&conn.conn, "after").unwrap().unwrap().phase,
        "uncertain"
    );
    for id in ["before", "after"] {
        assert!(!dispatch(&conn.conn, id).unwrap().claimed);
        let retry = SubmissionInput {
            attempt_id: format!("retry-{id}"),
            ..input(id)
        };
        let result = reserve(&conn.conn, retry);
        if id == "before" {
            assert!(result.unwrap().created)
        } else {
            assert!(result.is_err())
        }
    }
    for id in ["live-owner", "this-owner"] {
        assert_eq!(get(&conn.conn, id).unwrap().unwrap().phase, "reserved");
    }
}

#[test]
fn deletion_keeps_identity_tombstones_and_defeats_delayed_new_reservations() {
    let mut conn = db();
    reserve(&conn.conn, input("old")).unwrap();
    assert!(conn.delete(1).unwrap_err().contains("active turn"));
    assert!(dispatch(&conn.conn, "old").unwrap().claimed);
    assert!(conn.delete(1).unwrap_err().contains("active turn"));
    conn.settle_local_submission("old", "completed", None)
        .unwrap();
    conn.delete(1).unwrap();
    let replacement = conn.create("codex", "/repo").unwrap().id;
    assert_ne!(replacement, 1);
    assert!(!dispatch(&conn.conn, "old").unwrap().claimed);
    assert!(reserve(&conn.conn, input("delayed")).is_err());
    assert!(reserve_checked(&conn.conn, None, replacement, input("old"), || Ok(())).is_err());
    assert!(get(&conn.conn, "old").unwrap().unwrap().user_turn.is_none());
}

#[test]
fn reservation_store_errors_leave_no_dispatchable_attempt() {
    let conn = db();
    conn.conn.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON local_submissions BEGIN SELECT RAISE(ABORT, 'disk failed'); END;").unwrap();
    assert!(reserve(&conn.conn, input("error"))
        .unwrap_err()
        .contains("disk failed"));
    assert!(get(&conn.conn, "error").unwrap().is_none());
    assert!(dispatch(&conn.conn, "error").is_err());
}

#[test]
fn recovery_snapshot_strips_live_bytes_and_rejects_mismatched_identity() {
    let conn = db();
    let mut value = input("safe");
    value.user_turn = Some(
        json!({"id":"safe","role":"user","text":"hello","internal":true,"credential":"private","attachments":[{"id":"image","kind":"image","name":"a.png","mimeType":"image/png","size":4,"data":"base64","previewUrl":"blob:private","path":"data:private"}]}),
    );
    let safe = reserve(&conn.conn, value)
        .unwrap()
        .receipt
        .user_turn
        .unwrap();
    assert!(safe.get("credential").is_none());
    assert!(safe["attachments"][0].get("data").is_none());
    assert!(safe["attachments"][0].get("previewUrl").is_none());
    assert!(safe["attachments"][0].get("path").is_none());
    let mut bad = input("bad");
    bad.user_turn = Some(json!({"id":"different","role":"user","text":"hello"}));
    assert!(reserve(&conn.conn, bad).is_err());
}
#[test]
fn recovery_keeps_the_submission_in_its_own_session() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let mut store = { Store::test(&path) }.unwrap();
    let session = store.create("codex", "/project").unwrap();
    assert!(store.local_submissions(session.id).unwrap().is_empty());
    store.recover_local_submissions().unwrap();
    assert!(store.local_submissions(session.id).unwrap().is_empty());
    let reserved = store
        .reserve_local_submission(session.id, input("durable"))
        .unwrap();
    let source = session.id;
    assert_eq!(reserved.receipt.session_id, source);
    assert!(store.dispatch_local_submission("durable").unwrap().claimed);
    store
        .conn
        .execute(
            "UPDATE local_submissions SET owner_instance='dead',owner_pid=2147483647",
            [],
        )
        .unwrap();
    drop(store);
    store = { Store::test(&path) }.unwrap();
    store.recover_local_submissions().unwrap();
    let receipts = store.local_submissions(session.id).unwrap();
    assert_eq!(receipts[0].phase, "uncertain");
    assert!(!store.dispatch_local_submission("durable").unwrap().claimed);
    assert_eq!(receipts[0].user_turn.as_ref().unwrap()["text"], "hello");
    store.delete(session.id).unwrap();
    assert!(store
        .reserve_local_submission(session.id, input("late"))
        .is_err());
    assert!(get(&store.conn, "durable")
        .unwrap()
        .unwrap()
        .user_turn
        .is_none());
}
#[test]
fn failed_delete_rolls_back_receipts_and_session_together() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("native.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store
        .reserve_local_submission(session, input("kept"))
        .unwrap();
    let mut second = Store::open_vorkspace(&path).unwrap();
    assert!(second.delete(session).unwrap_err().contains("active turn"));
    assert!(store.dispatch_local_submission("kept").unwrap().claimed);
    assert!(second.delete(session).unwrap_err().contains("active turn"));
    store
        .settle_local_submission("kept", "failed", None)
        .unwrap();
    store.conn.execute_batch("CREATE TRIGGER refuse_delete BEFORE DELETE ON sessions BEGIN SELECT RAISE(ABORT,'delete denied'); END").unwrap();
    assert!(store.delete(session).unwrap_err().contains("delete denied"));
    drop(store);
    let store = Store::test(&path).unwrap();
    let receipt = &store.local_submissions(session).unwrap()[0];
    assert_eq!(receipt.phase, "settled");
    assert_eq!(receipt.outcome.as_deref(), Some("failed"));
    assert!(receipt.user_turn.is_some());
    assert!(store
        .reserve_local_submission(session, input("next"))
        .is_ok());
}
#[test]
fn a_post_insert_read_error_rolls_back_the_entire_reservation() {
    use rusqlite::hooks::{Action, AuthAction, AuthContext, Authorization};
    use std::sync::atomic::{AtomicBool, Ordering};
    let conn = db();
    let inserted = Arc::new(AtomicBool::new(false));
    let flag = inserted.clone();
    conn.conn
        .update_hook(Some(move |action: Action, _: &str, table: &str, _: i64| {
            if action == Action::SQLITE_INSERT && table == "local_submissions" {
                flag.store(true, Ordering::SeqCst);
            }
        }))
        .unwrap();
    let flag = inserted.clone();
    conn.conn
        .authorizer(Some(move |context: AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Read {
                    table_name: "local_submissions",
                    ..
                }
            ) && flag.load(Ordering::SeqCst)
            {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .unwrap();
    assert!(reserve(&conn.conn, input("post-insert")).is_err());
    assert!(inserted.load(Ordering::SeqCst));
    conn.conn
        .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert!(get(&conn.conn, "post-insert").unwrap().is_none());
}
#[test]
fn a_finished_worker_recovers_in_the_same_process_after_transient_settlement_failure() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store
        .reserve_local_submission(session, input("transient"))
        .unwrap();
    store.dispatch_local_submission("transient").unwrap();
    let owner = store.local_submission_owner();
    store.conn.execute_batch("CREATE TRIGGER refuse_settle BEFORE UPDATE ON local_submissions BEGIN SELECT RAISE(ABORT,'busy storage'); END").unwrap();
    assert!(store
        .settle_local_submission("transient", "completed", None)
        .is_err());
    owner.release("transient");
    store
        .conn
        .execute_batch("DROP TRIGGER refuse_settle")
        .unwrap();
    store.recover_local_submissions().unwrap();
    assert_eq!(
        store
            .latest_unconfirmed_submission(session)
            .unwrap()
            .unwrap()
            .attempt_id,
        "transient"
    );
    assert!(
        !store
            .dispatch_local_submission("transient")
            .unwrap()
            .claimed
    );
}

#[test]
fn conversation_recovery_only_settles_its_own_released_attempt() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let first = store.create("codex", "/project").unwrap().id;
    let other = store.create("codex", "/project").unwrap().id;
    let owner = store.local_submission_owner();

    for (session, attempt) in [(first, "first-send"), (other, "other-send")] {
        store
            .reserve_local_submission(session, input(attempt))
            .unwrap();
        assert!(store.dispatch_local_submission(attempt).unwrap().claimed);
        owner.release(attempt);
    }

    let receipt = store.session_submission_recovery(first).unwrap().unwrap();
    assert_eq!(receipt.attempt_id, "first-send");
    assert_eq!(receipt.user_turn.unwrap()["text"], "hello");
    assert_eq!(
        store.local_submissions(other).unwrap()[0].phase,
        "dispatching"
    );

    store.recover_local_submissions().unwrap();
    let receipt = store.session_submission_recovery(other).unwrap().unwrap();
    assert_eq!(receipt.attempt_id, "other-send");
    assert!(
        !store
            .dispatch_local_submission("first-send")
            .unwrap()
            .claimed
    );
    assert!(
        !store
            .dispatch_local_submission("other-send")
            .unwrap()
            .claimed
    );
}

#[test]
fn only_this_sessions_opening_can_own_a_follow_up() {
    let store = db();
    store.accept_test_request(1, "opening").unwrap();
    let other = store.create("codex", "/other").unwrap().id;
    let source = store.test_source(other).unwrap();
    assert!(store
        .begin_live_input(&source, "opening", input("wrong"))
        .is_err());
    assert!(get(&store.conn, "wrong").unwrap().is_none());
    let source = store.test_source(1).unwrap();
    let mut message = input("reply");
    message.user_turn.as_mut().unwrap()["openingAttempt"] = "unrelated".into();
    store.begin_live_input(&source, "opening", message).unwrap();
    assert_eq!(
        store.run_receipt(1, "reply").unwrap().unwrap().attempt_id,
        "opening"
    );
    assert!(store
        .begin_live_input(&source, "reply", input("nested"))
        .is_err());
}

#[test]
fn an_accepted_follow_up_never_stands_in_for_the_turn_it_joined() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    let source = store.test_source(session).unwrap();
    store.accept_test_request(session, "opening").unwrap();
    let steer = store
        .begin_live_input(&source, "opening", input("follow-up"))
        .unwrap();
    let tx = store.write_transaction().unwrap();
    store
        .settle_live_input(&tx, &steer, "completed", None)
        .unwrap();
    tx.commit().unwrap();
    let run = |message| store.run_receipt(session, message).unwrap().unwrap();
    assert_eq!(run("follow-up").phase, "accepted", "still running");
    store
        .settle_local_submission("opening", "interrupted", Some("Crashed".into()))
        .unwrap();
    // A fast reply and an interruption can land in the same clock tick.
    store
        .conn
        .execute(
            "UPDATE local_submissions SET created_at=42,updated_at=42 WHERE session_id=?1",
            [session],
        )
        .unwrap();
    for message in ["opening", "follow-up"] {
        assert_eq!(run(message).user_turn_id, "opening");
        assert_eq!(run(message).outcome.as_deref(), Some("interrupted"));
    }
    // The next turn answers for itself.
    store.accept_test_request(session, "next").unwrap();
    // Moving the clock backwards must not make a new turn join an earlier one.
    store
        .conn
        .execute(
            "UPDATE local_submissions SET created_at=1 WHERE attempt_id='next'",
            [],
        )
        .unwrap();
    assert_eq!(run("next").user_turn_id, "next");
    assert!(store
        .begin_live_input(&source, "opening", input("late"))
        .is_err());
    assert!(get(&store.conn, "late").unwrap().is_none());
    assert_eq!(source.session, session);
    assert!(store.run_receipt(session, "unknown").unwrap().is_none());
}
