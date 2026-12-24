use super::*;
use vorkspace_core::store::Store;
fn saved() -> Value {
    json!({"cwd":"/project","text":"Keep 🙂 docs","selectionStart":5,"selectionEnd":7,
            "attachments":[{"path":"/private/photo.png"}]})
}

#[test]
fn composer_restores_text_selection_and_files_and_updates_the_same_row() {
    let cx = &mut vorkui::TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("vorkspace.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    store.save_composer_draft(id, "original", &saved()).unwrap();
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session.clone(), db.clone(), cx));
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert_eq!(chat.input.read(cx).content, "Keep 🙂 docs");
        assert_eq!(chat.input.read(cx).selection_utf16(), 5..7);
        assert_eq!(
            chat.attachments,
            vec![std::path::PathBuf::from("/private/photo.png")]
        );
        chat.input
            .update(cx, |input, cx| input.set_text("Edited 🙂 docs".into(), cx));
        chat.capture_composer(cx);
        chat.composer_draft.flush().unwrap();
    });
    drop(chat);
    drop(db);
    let store = Store::open_vorkspace(&path).unwrap();
    let record = store.composer_draft(id).unwrap().unwrap();
    assert_ne!(record.id, "original");
    assert_eq!(record.payload["text"], "Edited 🙂 docs");
    assert_eq!(record.payload["attachments"], saved()["attachments"]);
    let chat = cx.new_entity(|cx| Conversation::new(session, Arc::new(Mutex::new(store)), cx));
    cx.run_until_parked();
    chat.read_with(cx, |chat, cx| {
        assert_eq!(chat.input.read(cx).content, "Edited 🙂 docs")
    });
}
#[test]
fn typing_during_restore_wins_and_clear_removes_the_draft() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    store.save_composer_draft(id, "original", &saved()).unwrap();
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session.clone(), db.clone(), cx));
    chat.update(cx, |chat, cx| {
        chat.input
            .update(cx, |input, cx| input.set_text("New intent".into(), cx));
        chat.persist_composer(cx);
    });
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        assert_eq!(chat.input.read(cx).content, "New intent");
        assert!(chat.attachments.is_empty());
        chat.capture_composer(cx);
        chat.composer_draft.flush().unwrap();
        chat.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        chat.capture_composer(cx);
        chat.composer_draft.flush().unwrap();
    });
    assert!(locked(&db).unwrap().composer_draft(id).unwrap().is_none());
    let reopened = cx.new_entity(|cx| Conversation::new(session, db, cx));
    cx.run_until_parked();
    reopened.read_with(cx, |chat, cx| {
        assert!(chat.input.read(cx).content.is_empty())
    });
}
#[test]
fn quit_flush_before_load_completion_retains_the_latest_input() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    store.save_composer_draft(id, "original", &saved()).unwrap();
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, db.clone(), cx));
    chat.update(cx, |chat, cx| {
        chat.input.update(cx, |input, cx| {
            input.set_text("New text before restore completes".into(), cx)
        });
        chat.capture_composer(cx);
        chat.composer_draft.flush().unwrap();
    });
    cx.run_until_parked();
    let record = locked(&db).unwrap().composer_draft(id).unwrap().unwrap();
    assert_eq!(record.payload["text"], "New text before restore completes");
    chat.read_with(cx, |chat, cx| {
        assert_eq!(
            chat.input.read(cx).content,
            "New text before restore completes"
        )
    });
}

#[test]
fn a_failed_autosave_leaves_the_draft_for_the_next_flush() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("vorkspace.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let db = Arc::new(Mutex::new(store));
    let state = State::new(db.clone(), session.id);
    *state.writer.pending.lock().unwrap() = Some(Arc::new(Snapshot {
        id: "unsent".into(),
        text: "Keep this draft".into(),
        selection: 0..0,
        files: vec![],
        cwd: session.cwd,
    }));

    let injector = rusqlite::Connection::open(&path).unwrap();
    injector
        .execute_batch(
            "CREATE TRIGGER reject_draft BEFORE INSERT ON composer_drafts
             BEGIN SELECT RAISE(ABORT, 'draft write refused'); END;",
        )
        .unwrap();
    assert!(state.flush().unwrap_err().contains("draft write refused"));
    injector.execute_batch("DROP TRIGGER reject_draft").unwrap();

    state.flush().unwrap();
    assert!(!state.writer.pending());
    let draft = locked(&db)
        .unwrap()
        .composer_draft(session.id)
        .unwrap()
        .unwrap();
    assert_eq!(draft.id, "unsent");
    assert_eq!(draft.payload["text"], "Keep this draft");
}

#[test]
fn sending_does_not_wait_on_storage_and_a_late_acceptance_cannot_clear_retyped_text() {
    let cx = &mut vorkui::TestAppContext::new();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let db = Arc::new(Mutex::new(store));
    let chat = cx.new_entity(|cx| Conversation::new(session, db.clone(), cx));
    cx.run_until_parked();
    chat.update(cx, |chat, cx| {
        let _busy = locked(&db).unwrap();
        chat.input
            .update(cx, |input, cx| input.set_text("same".into(), cx));
        let sent = chat.prepare_composer_submission(cx).unwrap();
        assert!(chat.prepare_composer_submission(cx).is_none());
        for next in ["new", "same"] {
            chat.input
                .update(cx, |input, cx| input.set_text(next.into(), cx));
            chat.persist_composer(cx);
        }
        chat.accept_composer_submission(&sent, cx);
        assert_eq!(chat.input.read(cx).content, "same");
        assert_ne!(sent, chat.prepare_composer_submission(cx).unwrap());
    });
}
