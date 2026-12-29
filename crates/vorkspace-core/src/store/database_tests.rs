use super::*;

#[test]
fn background_queries_leave_the_writer_available_and_see_in_memory_data() {
    let db = Database::new(std::sync::Mutex::new(
        Store::test(Path::new(":memory:")).unwrap(),
    ));
    locked(&db)
        .unwrap()
        .save_setting("key", "original")
        .unwrap();
    with_reader(&db, |reader| {
        assert_eq!(reader.setting("key")?.as_deref(), Some("original"));
        assert!(reader.save_setting("key", "wrong connection").is_err());
        db.try_lock().unwrap().save_setting("key", "updated")?;
        assert_eq!(reader.setting("key")?.as_deref(), Some("updated"));
        Ok(())
    })
    .unwrap();

    let memory = Store::open_vorkspace(Path::new(":memory:")).unwrap();
    memory.save_setting("key", "memory").unwrap();
    let db = Database::new(std::sync::Mutex::new(memory));
    assert_eq!(
        with_reader(&db, |reader| reader.setting("key"))
            .unwrap()
            .as_deref(),
        Some("memory")
    );
}

#[test]
fn the_application_marker_alone_does_not_admit_an_incomplete_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    let store = Store::open_vorkspace(&path).unwrap();
    store
        .conn
        .execute_batch("DROP TABLE session_history_revisions")
        .unwrap();
    drop(store);
    assert!(Store::read_vorkspace(&path).is_err());
}

#[test]
fn fresh_schema_is_complete_and_reopening_keeps_it_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let schema = |db: &Store| {
        db.conn
            .query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    let initial = schema(&store);
    store.save_setting("key", "value").unwrap();
    store
        .seed_blocks(
            session.id,
            &[serde_json::json!({"id":"msg","role":"user","text":"Test"})],
        )
        .unwrap();
    let reader = Store::read_vorkspace(&path).unwrap();
    assert_eq!(reader.load(session.id).unwrap().rows[0].text, "Test");
    assert_eq!(reader.setting("key").unwrap().as_deref(), Some("value"));
    assert!(reader.save_setting("key", "bad").is_err());
    assert_eq!(initial, schema(&reader));
    drop(reader);
    drop(store);
    let db = Store::open_vorkspace(&path).unwrap();
    assert_eq!(initial, schema(&db));
}
