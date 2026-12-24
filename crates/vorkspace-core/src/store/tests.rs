use super::*;

#[test]
fn failure_on_the_second_delete_preserves_the_entire_confirmed_set() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let first = store.create("codex", "/project").unwrap().id;
    let second = store.create("codex", "/project").unwrap().id;
    store
        .save_setting(&format!("bot-context:{first}"), "kept")
        .unwrap();
    store.conn.execute_batch(&format!("CREATE TRIGGER fail_delete BEFORE DELETE ON sessions WHEN OLD.id={second} BEGIN SELECT RAISE(ABORT,'second refused'); END;")).unwrap();
    store.save_ui_state("before").unwrap();
    let error = store
        .delete_project("/project", &[first, second], "after")
        .unwrap_err();
    assert_eq!(store.ui_state().unwrap().as_deref(), Some("before"));
    assert!(error.contains("second refused"), "{error}");
    assert_eq!(store.sessions().unwrap().len(), 2);
    assert_eq!(
        store
            .setting(&format!("bot-context:{first}"))
            .unwrap()
            .as_deref(),
        Some("kept")
    );
}
#[test]
fn project_deletion_admission_releases_after_completion() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    store.begin_project_deletion("/project/").unwrap();
    assert!(store.create("codex", "/project").is_err());
    assert!(store.create("codex", "/project/sub").is_err());
    assert!(store.create("codex", "/project-other").is_ok());
    store.end_project_deletion("/project");
    assert!(store.create("codex", "/project").is_ok());
}

#[test]
fn related_settings_roll_back_together_if_one_write_fails() {
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    db.save_settings(&[("history", "old"), ("draft", "keep")])
        .unwrap();
    db.fail_setting_for_test(Some(("draft", "injected")));
    assert!(db
        .save_settings(&[("history", "new"), ("draft", "lost")])
        .is_err());
    assert_eq!(db.setting("history").unwrap().as_deref(), Some("old"));
    assert_eq!(db.setting("draft").unwrap().as_deref(), Some("keep"));
}

#[test]
fn archive_and_activity_time_survive_restart_without_changing_history() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("native.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    assert!(session.updated_at > 0);
    store
        .conn
        .execute("UPDATE sessions SET updated_at=1 WHERE id=?1", [session.id])
        .unwrap();
    let rows = vec![Row {
        role: "user".into(),
        text: "Keep this conversation".into(),
        first: true,
        sent_at: None,
    }];
    store.write_rows(session.id, 0, &rows).unwrap();
    store.provider_id(session.id, "resume-this-thread").unwrap();
    let updated_at = store.sessions().unwrap()[0].updated_at;
    assert!(updated_at > 1);
    store.set_archived(session.id, true).unwrap();
    drop(store);
    let store = Store::test(&path).unwrap();
    let saved = &store.sessions().unwrap()[0];
    assert!(saved.archived);
    assert_eq!(
        saved.updated_at, updated_at,
        "archiving does not make an old session look new"
    );
    assert_eq!(saved.provider_id.as_deref(), Some("resume-this-thread"));
    assert_eq!(store.load(session.id).unwrap().rows, rows);
    store.set_archived(session.id, false).unwrap();
    assert!(!store.sessions().unwrap()[0].archived);
}
#[test]
fn pins_and_groups_survive_restart_and_delete_clears_membership() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("native.db");
    let store = Store::test(&path).unwrap();
    let keep = store.create("codex", "/project").unwrap();
    let gone = store.create("claude", "/project").unwrap();
    store.set_pinned(&[keep.id], true).unwrap();
    store
        .edit_groups("/project", |groups| {
            groups.create_folder(&[keep.id, gone.id], "f".into());
            Ok(())
        })
        .unwrap();
    drop(store);
    let mut store = Store::test(&path).unwrap();
    let saved = store
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == keep.id)
        .unwrap();
    assert!(saved.pinned);
    let groups = store.groups("/project").unwrap();
    assert_eq!(groups.folders.len(), 1);
    assert_eq!(groups.folders[0].id, "f");
    assert_eq!(groups.folders[0].session_ids, [keep.id, gone.id]);
    assert_eq!(store.groups("/other").unwrap(), Default::default());
    store.delete(gone.id).unwrap();
    assert_eq!(
        store.groups("/project").unwrap().folders[0].session_ids,
        [keep.id]
    );
    assert!(store.sessions().unwrap().iter().all(|s| s.id != gone.id));
    assert!(store.load(gone.id).is_err());
    store.set_pinned(&[keep.id], false).unwrap();
    let saved = &store.sessions().unwrap()[0];
    assert!(!saved.pinned);
}
#[test]
fn send_times_survive_streaming_restart_and_live_input() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("native.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let sent_at = Some(1_700_000_000_000);
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript.rows[0].sent_at = sent_at;
    transcript.append(&"A long queued prompt. ".repeat(300));
    assert!(transcript.rows.len() > 1);
    assert!(transcript.rows[1..].iter().all(|r| r.sent_at.is_none()));
    let answer = transcript.begin("assistant");
    transcript.append("Starting");
    store.write_rows(session.id, 0, &transcript.rows).unwrap();
    let answer_time = transcript.rows[answer].sent_at;
    transcript.append(" and finished");
    store
        .write_rows(session.id, answer, &transcript.rows[answer..])
        .unwrap();
    drop(store);
    let store = Store::test(&path).unwrap();
    let saved = store.load(session.id).unwrap();
    assert_eq!(saved.rows, transcript.rows);
    assert_eq!(saved.rows[answer].sent_at, answer_time);
}
#[test]
fn delayed_configuration_cannot_restore_an_old_model_or_provider() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/tmp").unwrap();
    let old = crate::agent::Settings {
        revision: 1,
        model: Some("first-model".into()),
        ..Default::default()
    };
    let current = crate::agent::Settings {
        revision: 2,
        model: Some("selected-model".into()),
        effort: Some("high".into()),
        ..Default::default()
    };
    store
        .select_local_provider(
            session.id,
            "codex",
            crate::kind::Kind::Claude,
            current.clone(),
        )
        .unwrap();
    store.provider_id(session.id, "new-thread").unwrap();
    store.configure_agent(session.id, "codex", &old).unwrap();
    let saved = store.agent_preferences(session.id).unwrap().unwrap();
    assert_eq!(saved.model, current.model);
    assert_eq!(saved.effort, current.effort);
    let session = store.sessions().unwrap().remove(0);
    assert_eq!(session.provider, "claude");
    assert_eq!(session.provider_id.as_deref(), Some("new-thread"));
}
#[test]
fn wal_restart_preserves_partial_output_and_provider_context() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("native.db");
    let mut store = Store::test(&path).unwrap();
    let s = store.create("codex", "/tmp").unwrap();
    assert!(!s.has_messages);
    assert!(!store.sessions().unwrap()[0].has_messages);
    let mut t = Transcript::default();
    t.begin("user");
    t.append("hello");
    t.begin("assistant");
    t.append("partial 🙂");
    store.write_rows(s.id, 0, &t.rows).unwrap();
    store.provider_id(s.id, "thread-1").unwrap();
    drop(store);
    let store = Store::test(&path).unwrap();
    assert!(store.sessions().unwrap()[0].has_messages);
    assert_eq!(store.load(s.id).unwrap().rows, t.rows);
    assert_eq!(
        store.sessions().unwrap()[0].provider_id.as_deref(),
        Some("thread-1")
    );
}

#[test]
fn history_recovery_reads_only_the_exact_local_agent_and_keeps_its_binding_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let open = { Store::test };
    let mut store = open(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let settings = crate::agent::Settings {
        model: Some("fixture-model".into()),
        ..Default::default()
    };
    store.save_agent_preferences(session.id, &settings).unwrap();
    store.provider_id(session.id, "original-thread").unwrap();
    let mut history = crate::transcript::Transcript::default();
    history.begin("assistant");
    history.append("Keep the recovered answer");
    store.write_rows(session.id, 0, &history.rows).unwrap();
    let unrelated = store.create("claude", "/other-project").unwrap();
    let table = "sessions";
    store
        .conn
        .execute(
            &format!("UPDATE {table} SET title=x'FF' WHERE id=?1"),
            [unrelated.id],
        )
        .unwrap();
    assert!(
        store.sessions().is_err(),
        "the unrelated row cannot be decoded as a sidebar card"
    );

    let loaded = store.load_local_history(session.id).unwrap();
    assert_eq!(loaded.transcript.rows, history.rows);
    assert_eq!(
        loaded.settings.unwrap().unwrap().model.as_deref(),
        Some("fixture-model")
    );
    assert_eq!(
        loaded.binding,
        Some(LocalAgentBinding {
            project: "/project".into(),
            provider: "codex".into(),
            provider_id: Some("original-thread".into()),
        })
    );
    let peer = open(&path).unwrap();
    peer.provider_id(session.id, "successor-thread").unwrap();
    assert_eq!(
        loaded.binding.as_ref().unwrap().provider_id.as_deref(),
        Some("original-thread")
    );
    assert_eq!(
        store
            .load_local_history(session.id)
            .unwrap()
            .binding
            .unwrap()
            .provider_id
            .as_deref(),
        Some("successor-thread")
    );
}
