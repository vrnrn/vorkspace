use super::*;
use std::sync::Mutex;
use vorkspace_core::store::{Store, SubmissionInput};
use vorkui::TestAppContext;
fn blank(cx: &mut TestAppContext) -> (tempfile::TempDir, Database, Entity<Conversation>, i64) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_vorkspace(&directory.path().join("sessions.db")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, db.clone(), cx));
    cx.run_until_parked();
    (directory, db, chat, id)
}

fn record_uncertain(store: &Store, id: i64, message: &str) {
    store
        .reserve_local_submission(
            id,
            SubmissionInput {
                attempt_id: "unconfirmed".into(),
                user_turn_id: message.to_owned(),
                payload_json: "{}".into(),
                user_turn: Some(serde_json::json!({
                    "id": message, "role":"user", "text":"Original request",
                    "attachments":[{"id":"image","name":"private.png","kind":"image",
                        "mimeType":"image/png","size":7,"path":"/private/cached.png"}]
                })),
            },
        )
        .unwrap();
    store.dispatch_local_submission("unconfirmed").unwrap();
    store
        .settle_local_submission("unconfirmed", "uncertain", Some("Disconnected".into()))
        .unwrap();
}

fn fixture(cx: &mut TestAppContext) -> (tempfile::TempDir, Database, Entity<Conversation>, i64) {
    let (directory, db, chat, id) = blank(cx);
    record_uncertain(&locked(&db).unwrap(), id, "saved-message");
    chat.update(cx, |chat, cx| chat.refresh_submission_recovery(cx));
    cx.run_until_parked();
    (directory, db, chat, id)
}
#[test]
fn a_retained_draft_has_one_recovery_notice_and_never_overwrites_another_draft() {
    let cx = &mut TestAppContext::new();
    let (_directory, db, chat, id) = fixture(cx);
    chat.update(cx, |chat, cx| {
        chat.fail_turn_for_test();
        chat.summary.provider_id = Some("thread".into());
        assert!(chat.failure_notice(cx).is_none());
        assert!(chat.composer_vacant(cx));
        chat.input.update(cx, |input, cx| {
            input.set_text("Original request".into(), cx)
        });
        chat.attachments.push("/private/cached.png".into());
        chat.persist_composer(cx);
        assert!(
            !chat.unconfirmed_draft(cx),
            "identical text and files can belong to a new draft"
        );
        chat.attachments[0] = "/private/other.png".into();
        chat.review_local_submission(true, cx);
        assert_eq!(
            chat.attachments[0],
            std::path::Path::new("/private/other.png")
        );
        assert_eq!(chat.submission_review, Review::Ready);
        chat.attachments.clear();
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        chat.turn.state = TurnState::CheckingOutcome;
        chat.review_local_submission(true, cx);
        chat.review_local_submission(false, cx);
        assert_eq!(chat.submission_review, Review::Ready);
        assert!(chat.input.read(cx).content.is_empty());
    });
    cx.run_until_parked();
    assert!(
        locked(&db)
            .unwrap()
            .latest_unconfirmed_submission(id)
            .unwrap()
            .is_some()
    );
}

#[test]
fn reviewing_an_uncertain_send_keeps_a_sendable_copy_and_never_rewinds_a_prior_turn() {
    use vorkspace_runtime::runtime::{TurnOutcome, TurnTransition, Update};
    let cx = &mut TestAppContext::new();
    let (_directory, db, chat, id) = blank(cx);
    let previous = chat.update(cx, |chat, cx| {
        chat.loaded = true;
        chat.summary.provider_id = Some("thread".into());
        chat.transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![vorkspace_core::transcript::Row {
                    role: "user".into(),
                    first: true,
                    sent_at: None,
                    text: "Earlier successful request".into(),
                }],
                cx,
            );
        });
        chat.attachments.push("/private/cached.png".into());
        chat.input.update(cx, |field, cx| {
            field.set_text("Original request".into(), cx)
        });
        let original = chat.prepare_composer_submission(cx).unwrap();
        chat.begin_turn(cx);
        let mut projection = turn_projection::TurnProjection::new(
            chat.submission_generation,
            "codex".into(),
            Some("thread".into()),
            None,
        );
        record_uncertain(&locked(&db).unwrap(), id, &original);
        projection.message_id = Some(original.clone());
        projection.apply(
            chat,
            Update {
                transition: TurnTransition::settled(TurnOutcome::Failed),
                status: "Traceback (most recent call last)".into(),
                ..Default::default()
            },
            cx,
        );
        original
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.unconfirmed_draft(cx));
        chat.composer_draft.flush().unwrap();
        assert!(locked(&db).unwrap().composer_draft(id).unwrap().is_none());
        let before = chat.submission_generation;
        chat.send(cx);
        assert_eq!(
            chat.submission_generation, before,
            "cannot send the uncertain original"
        );
        chat.review_local_submission(false, cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.unconfirmed_submission.is_none());
        assert!(chat.composer_draft.refusal.is_none());
        assert_eq!(chat.input.read(cx).content, "Original request");
        let draft = locked(&db).unwrap().composer_draft(id).unwrap().unwrap();
        assert_ne!(draft.id, previous);
        assert_eq!(draft.payload["text"], "Original request");
        assert_eq!(
            draft.payload["attachments"][0]["path"],
            "/private/cached.png"
        );
        assert!(!chat.turn_in_flight());
        assert_eq!(chat.prepare_composer_submission(cx), Some(draft.id.clone()));
        chat.finish_composer_submission(&draft.id, cx);
        let receipts = locked(&db).unwrap().local_submissions(id).unwrap();
        assert_eq!(
            receipts.len(),
            1,
            "keeping a copy does not submit another turn"
        );
        assert_eq!(receipts[0].outcome.as_deref(), Some("reviewed"));
        assert_eq!(receipts[0].phase, "uncertain");
        chat.attachments.clear();
        chat.input
            .update(cx, |field, cx| field.set_text(String::new(), cx));
        chat.persist_composer(cx);
        assert!(
            chat.failure_notice(cx).is_none(),
            "an unaccepted attempt has no old message to edit or continue"
        );
    });
}

#[test]
fn recovery_copy_is_explicit_durable_and_preserves_typing_after_the_click() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_directory, db, chat, id) = fixture(cx);
    chat.update(cx, |chat, cx| {
        assert!(chat.local_submission_banner(cx).is_some());
        chat.input
            .update(cx, |input, cx| input.set_text("New user input".into(), cx));
        chat.review_local_submission(true, cx);
        assert_eq!(chat.input.read(cx).content, "New user input");
        assert_eq!(chat.submission_review, Review::Ready);
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        chat.review_local_submission(true, cx);
        assert_eq!(chat.input.read(cx).content, "Original request");
        assert_eq!(
            chat.attachments,
            [std::path::PathBuf::from("/private/cached.png")]
        );
        chat.input.update(cx, |input, cx| {
            input.set_text("Original request with more detail".into(), cx);
            input.select_utf16(0..8, cx);
        });
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert_eq!(
            chat.input.read(cx).content,
            "Original request with more detail"
        );
        assert_eq!(chat.input.read(cx).selection_utf16(), 0..8);
        chat.capture_composer(cx);
        chat.composer_draft.flush().unwrap();
        assert!(chat.local_submission_banner(cx).is_none());
    });
    let store = locked(&db).unwrap();
    assert_eq!(
        store.composer_draft(id).unwrap().unwrap().payload["text"],
        "Original request with more detail"
    );
    let receipt = &store.local_submissions(id).unwrap()[0];
    assert_eq!(receipt.phase, "uncertain");
    assert_eq!(receipt.outcome.as_deref(), Some("reviewed"));
    assert_eq!(
        receipt.user_turn.as_ref().unwrap()["text"],
        "Original request"
    );
}
#[test]
fn a_blocked_recovery_save_retries_only_the_local_write_and_preserves_edits() {
    for (restore, prolonged) in [(true, false), (true, true), (false, true)] {
        let cx = &mut TestAppContext::new();
        let (dir, db, chat, id) = fixture(cx);
        let path = dir.path().join("sessions.db");
        *locked(&db).unwrap() = Store::read_vorkspace(&path).unwrap();
        let before = chat.update(cx, |chat, cx| {
            chat.review_local_submission(restore, cx);
            chat.submission_generation
        });
        cx.run_until_parked();
        chat.update(cx, |chat, cx| {
            assert_eq!(chat.submission_review, Review::Saving);
            assert_eq!(
                chat.input.read(cx).content,
                if restore { "Original request" } else { "" }
            );
            chat.input.update(cx, |input, cx| {
                input.set_text("My edited request".into(), cx)
            });
            chat.persist_composer(cx);
        });
        if !prolonged {
            *locked(&db).unwrap() = Store::open_existing(&path).unwrap();
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        if prolonged {
            chat.update(cx, |chat, cx| {
                assert_eq!(chat.submission_review, Review::Retry);
                assert!(chat.local_submission_banner(cx).is_some());
                assert!(!chat.status.contains("read-only"));
                chat.send(cx);
                assert_eq!(chat.submission_generation, before);
            });
            assert!(
                locked(&db)
                    .unwrap()
                    .latest_unconfirmed_submission(id)
                    .unwrap()
                    .is_some()
            );
            *locked(&db).unwrap() = Store::open_existing(&path).unwrap();
            chat.update(cx, |chat, cx| chat.review_local_submission(false, cx));
            cx.run_until_parked();
        }
        chat.update(cx, |chat, cx| {
            assert_eq!(chat.submission_review, Review::Ready);
            assert!(chat.local_submission_banner(cx).is_none());
            assert_eq!(chat.submission_generation, before);
            assert_eq!(chat.input.read(cx).content, "My edited request");
        });
        let store = locked(&db).unwrap();
        assert_eq!(
            store.composer_draft(id).unwrap().unwrap().payload["text"],
            "My edited request"
        );
        let receipts = store.local_submissions(id).unwrap();
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].outcome.as_deref(), Some("reviewed"));
    }
}

#[test]
fn delayed_refresh_cannot_republish_a_dismissed_notice() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_directory, _db, chat, _id) = fixture(cx);
    let (epoch, receipt) = chat.update(cx, |chat, cx| {
        let epoch = chat.submission_recovery_epoch;
        let receipt = chat.unconfirmed_submission.clone();
        chat.review_local_submission(false, cx);
        (epoch, receipt)
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.unconfirmed_submission.is_none());
        chat.install_submission_recovery(epoch, Ok(receipt), cx);
        assert!(chat.unconfirmed_submission.is_none());
    });
}

#[test]
fn recovery_cannot_replace_a_saved_draft_before_its_initial_restoration() {
    let cx = &mut vorkui::TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_vorkspace(&directory.path().join("sessions.db")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    let saved = serde_json::json!({
        "cwd":"/project", "text":"Unseen saved draft", "selectionStart":3,
        "selectionEnd":9, "attachments":[{"path":"/private/saved.png"}]
    });
    store.save_composer_draft(id, "draft", &saved).unwrap();
    store.reserve_local_submission(id,SubmissionInput{attempt_id:"pending-read".into(),user_turn_id:"receipt-copy".into(),payload_json:"{}".into(),user_turn:Some(serde_json::json!({"id":"receipt-copy","role":"user","text":"Unconfirmed request"}))}).unwrap();
    store.dispatch_local_submission("pending-read").unwrap();
    store
        .settle_local_submission("pending-read", "uncertain", None)
        .unwrap();
    let recovery = store.latest_unconfirmed_submission(id).unwrap();
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, db.clone(), cx));
    // Hold the scheduled initial draft read/publication. The independent
    // receipt read is allowed to finish first, while visible input is empty.
    chat.update(cx, |chat, cx| {
        chat.unconfirmed_submission = recovery;
        assert!(chat.input.read(cx).content.is_empty());
        assert!(!chat.composer_draft.ready_for_replacement());
        assert!(chat.local_submission_banner(cx).is_some());
        chat.review_local_submission(true, cx);
        assert_eq!(chat.submission_review, Review::Ready);
        assert!(chat.input.read(cx).content.is_empty());
    });
    assert_eq!(
        locked(&db)
            .unwrap()
            .composer_draft(id)
            .unwrap()
            .unwrap()
            .payload,
        saved
    );
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert!(chat.composer_draft.ready_for_replacement());
        assert_eq!(chat.input.read(cx).content, "Unseen saved draft");
        assert_eq!(chat.input.read(cx).selection_utf16(), 3..9);
        assert_eq!(
            chat.attachments,
            [std::path::PathBuf::from("/private/saved.png")]
        );
        chat.review_local_submission(true, cx);
        assert_eq!(chat.submission_review, Review::Ready);
        assert_eq!(chat.input.read(cx).content, "Unseen saved draft");
    });
    let store = locked(&db).unwrap();
    assert_eq!(store.composer_draft(id).unwrap().unwrap().payload, saved);
    assert!(store.latest_unconfirmed_submission(id).unwrap().is_some());
}

#[test]
fn recovery_cannot_replace_an_in_flight_attachment_selection() {
    let cx = &mut vorkui::TestAppContext::new();
    let (_directory, db, chat, id) = fixture(cx);
    chat.update(cx, |chat, cx| {
        assert!(chat.composer_draft.ready_for_replacement());
        chat.attaching = true;
        chat.review_local_submission(true, cx);
        assert_eq!(chat.submission_review, Review::Ready);
        assert!(chat.input.read(cx).content.is_empty());
        assert!(chat.attachments.is_empty());
        chat.attaching = false;
        chat.pending_attachments
            .push("/private/selected.png".into());
        chat.review_local_submission(true, cx);
        assert_eq!(chat.submission_review, Review::Ready);
        assert!(chat.input.read(cx).content.is_empty());
        assert_eq!(
            chat.pending_attachments,
            [std::path::PathBuf::from("/private/selected.png")]
        );
        assert!(chat.attachments.is_empty());
    });
    cx.run_until_parked();
    assert!(
        locked(&db)
            .unwrap()
            .latest_unconfirmed_submission(id)
            .unwrap()
            .is_some()
    );
}
