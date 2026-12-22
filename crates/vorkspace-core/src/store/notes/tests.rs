use super::*;

fn store() -> Store {
    Store::test(Path::new(":memory:")).unwrap()
}
fn input(id: &str, title: &str, body: &str) -> NoteUpsert {
    NoteUpsert {
        id: id.into(),
        title: title.into(),
        body: body.into(),
        ..Default::default()
    }
}
fn schema_version(store: &Store) -> i64 {
    store
        .conn
        .query_row("PRAGMA schema_version", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn recovered_note_copy_keeps_its_images_when_the_original_is_deleted() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::test(&root.path().join("notes.db")).unwrap();
    let image = root.path().join("diagram.svg");
    std::fs::write(&image, "<svg/>").unwrap();
    let draft = input("original", "Plan", "");
    let asset = store
        .save_note_image(&draft.id, &image, Some(&draft))
        .unwrap();
    let copy = input(
        "recovered",
        "Plan (copy)",
        &crate::notes::image_markdown(&asset),
    );
    let (saved, missing) = store.copy_note_draft(&draft.id, &copy).unwrap();
    assert_eq!(missing, 0);
    let path = asset.markdown_path.replace("/original/", "/recovered/");
    assert!(saved.body.contains(&path));
    store.delete_note(&draft.id).unwrap();
    assert!(store.note_image_path(&asset.markdown_path).is_err());
    assert_eq!(
        std::fs::read_to_string(store.note_image_path(&path).unwrap()).unwrap(),
        "<svg/>"
    );
    let mut late_copy = copy;
    late_copy.id = "late-copy".into();
    let (saved, missing) = store.copy_note_draft(&draft.id, &late_copy).unwrap();
    assert_eq!(missing, 1);
    assert_eq!(saved.body, late_copy.body);
}

#[test]
fn image_import_materializes_only_new_drafts_and_rejects_failed_or_deleted_notes() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("notes.db");
    let image = root.path().join("first.svg");
    std::fs::write(&image, "<svg/>").unwrap();
    let store = Store::test(&path).unwrap();
    let draft = input("image-first", "", "");
    assert!(store
        .save_note_image(&draft.id, &root.path().join("absent.svg"), Some(&draft))
        .is_err());
    assert!(store.get_note(&draft.id).unwrap().is_none());
    let asset = store
        .save_note_image(&draft.id, &image, Some(&draft))
        .unwrap();
    let reopened = Store::test(&path).unwrap();
    assert_eq!(
        reopened.get_note(&draft.id).unwrap().unwrap().body,
        crate::notes::image_markdown(&asset)
    );
    store.delete_note(&draft.id).unwrap();
    assert!(store.save_note_image(&draft.id, &image, None).is_err());
}

#[test]
fn note_crud_keeps_source_tags_and_project_moves() {
    let store = store();
    let session = store.create("codex", "/project").unwrap();
    let mut request = input("saved-note", "  A title  ", "# Heading\r\n\r\nBody\rtext");
    request.tags = vec![
        " #Design Notes ".into(),
        "design-notes".into(),
        "Rust".into(),
    ];
    request.source_session_id = Some(store.persisted_session_id(session.id).unwrap());
    request.source_cwd = Some("/project".into());
    let saved = store.upsert_note(&request).unwrap();
    assert_eq!(saved.title, "A title");
    assert_eq!(saved.body, "# Heading\n\nBody\ntext");
    assert_eq!(saved.tags, ["design-notes", "rust"]);
    assert_eq!(store.note_source_session(&saved), Some(session.id));
    store
        .conn
        .execute("UPDATE notes SET updated_at=42 WHERE id=?1", [&saved.id])
        .unwrap();
    let saved = store.get_note(&saved.id).unwrap().unwrap();
    let mut update = saved.upsert(false);
    update.source_cwd = Some("/different".into());
    update.source_session_id = Some("other-source".into());
    let moved = store.upsert_note(&update).unwrap();
    assert_eq!(moved.source_cwd.as_deref(), Some("/different"));
    assert_eq!(moved.updated_at, 42);
    assert_eq!(moved.source_session_id, saved.source_session_id);
    update.source_cwd = None;
    assert_eq!(
        store.upsert_note(&update).unwrap().source_cwd,
        moved.source_cwd
    );
    update.source_cwd = Some("~".into());
    assert!(store.upsert_note(&update).unwrap().project_name().is_none());
    store.delete_note(&saved.id).unwrap();
    assert!(store.list_notes().unwrap().is_empty());
}

#[test]
fn pending_slugs_finalize_once_and_do_not_steal_existing_references() {
    let store = store();
    let established = store
        .upsert_note(&input("established", "Real title", "Body"))
        .unwrap();
    let mut pending = store.upsert_note(&input("pending", "", "")).unwrap();
    assert!(pending.slug_pending);
    pending.title = "Real title".into();
    let typed = store.upsert_note(&pending.upsert(false)).unwrap();
    assert_eq!(typed.slug, pending.slug);
    assert!(typed.slug_pending);
    let finalized = store.upsert_note(&typed.upsert(true)).unwrap();
    assert_eq!(finalized.slug, "real-title-2");
    assert!(!finalized.slug_pending);
    assert_eq!(
        store.get_note(&established.id).unwrap().unwrap().slug,
        "real-title"
    );
    let mut rename = finalized.upsert(true);
    rename.title = "Different title".into();
    assert_eq!(store.upsert_note(&rename).unwrap().slug, finalized.slug);
    let mut placeholder = store
        .upsert_note(&input("placeholder", "", ""))
        .unwrap()
        .upsert(true);
    placeholder.title = "Untitled 2".into();
    assert!(store.upsert_note(&placeholder).unwrap().slug_pending);
}

#[test]
fn artifacts_are_excluded_and_cannot_be_overwritten_by_notes() {
    let store = store();
    ensure_notes_table(&store.conn).unwrap();
    let artifact = input("artifact", "Document", "Artifact text");
    upsert_content(&store.conn, &artifact, "artifact", Some("document")).unwrap();
    let note = store
        .upsert_note(&input("note", "Note", "Note text"))
        .unwrap();
    assert_eq!(store.list_notes().unwrap(), [note]);
    assert!(store.get_note("artifact").unwrap().is_none());
    assert!(store.upsert_note(&artifact).is_err());
    store.delete_note("artifact").unwrap();
    let count: i64 = store
        .conn
        .query_row(
            "SELECT COUNT(*) FROM notes WHERE id='artifact'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn note_mentions_expand_in_reference_order_once_and_ignore_missing_slugs() {
    let store = store();
    let a = store.upsert_note(&input("alpha", "Alpha", "A")).unwrap();
    let b = store.upsert_note(&input("beta", "Beta", "B")).unwrap();
    let prompt = "Use @note/beta and @note/alpha and @note/beta @note/missing";
    assert_eq!(
        store.apply_notes_to_turn(prompt).unwrap(),
        crate::notes::inject_prompt(prompt, &[b, a])
    );
    assert_eq!(
        store.apply_notes_to_turn("@note/missing").unwrap(),
        "@note/missing"
    );
}

#[test]
fn note_reads_skip_unrelated_bodies_and_keep_legacy_columns_read_only() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let first = store
        .upsert_note(&input("first", "First", "Kept body"))
        .unwrap();
    let second = store
        .upsert_note(&input("second", "Second", "Also kept"))
        .unwrap();
    store
        .conn
        .execute_batch(
            "INSERT INTO notes(id,slug,title,body,created_at,updated_at)
        VALUES('broken','broken','Unreadable',x'FF',1,1);
        INSERT INTO notes(id,slug,title,body,created_at,updated_at,content_kind)
        VALUES('artifact','artifact','Artifact','Private',1,1,'artifact');",
        )
        .unwrap();
    assert_eq!(store.get_note(&second.id).unwrap(), Some(second.clone()));
    assert!(store.get_note("artifact").unwrap().is_none());
    let prompt = "Use @note/second and @note/first and @note/second and @note/artifact";
    assert_eq!(
        store.apply_notes_to_turn(prompt).unwrap(),
        crate::notes::inject_prompt(prompt, &[second, first])
    );

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("legacy.db");
    let store = Store::open_vorkspace(&path).unwrap();
    store
        .conn
        .execute_batch(
            "ALTER TABLE notes DROP COLUMN content_kind;
        ALTER TABLE notes DROP COLUMN tags_json; ALTER TABLE notes DROP COLUMN slug_pending;
        INSERT INTO notes(id,slug,title,body,created_at,updated_at)
        VALUES('older','old-slug','Older','Original',1,2);",
        )
        .unwrap();
    let before = schema_version(&store);
    let reader = Store::read_vorkspace(&path).unwrap();
    let note = reader.get_note("older").unwrap().unwrap();
    assert_eq!((&*note.slug, &*note.body), ("old-slug", "Original"));
    assert!(note.tags.is_empty() && !note.slug_pending);
    assert_eq!(
        reader.apply_notes_to_turn("Read @note/old-slug").unwrap(),
        crate::notes::inject_prompt("Read @note/old-slug", &[note])
    );
    assert_eq!(schema_version(&reader), before);
}

#[test]
fn response_note_facade_keeps_one_saved_identity() {
    let store = store();
    let session = store.create("codex", "/project").unwrap();
    let mut response = crate::response::Note {
        id: 123,
        title: "Response".into(),
        body: "Saved response".into(),
        tags: vec!["tag".into()],
        source_session: session.id,
        source_cwd: "/project".into(),
    };
    store.save_note(&response).unwrap();
    assert_eq!(store.list_notes().unwrap().len(), 1);
    response.body = "Edited response".into();
    store.save_note(&response).unwrap();
    assert_eq!(store.list_notes().unwrap().len(), 1);
    let compatible = store.response_note(store.get_note("gpui-note-123").unwrap().unwrap());
    assert_eq!(compatible.id, response.id);
    assert_eq!(compatible.body, response.body);
    assert_eq!(compatible.source_session, session.id);
    store.delete_note("gpui-note-123").unwrap();
    assert!(store.get_note("gpui-note-123").unwrap().is_none());
}

#[test]
fn shared_response_bridge_preserves_original_identity_slug_and_subtype() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open_vorkspace(&directory.path().join("vorkspace.db")).unwrap();
    store.conn.execute("INSERT INTO notes(id,slug,title,body,created_at,updated_at,artifact_kind) VALUES('source-id','stable','Saved','Body',1,2,'document')", []).unwrap();
    let mut compatible = store.response_note(store.get_note("source-id").unwrap().unwrap());
    compatible.body = "Changed".into();
    store.save_note(&compatible).unwrap();
    let saved = store.get_note("source-id").unwrap().unwrap();
    assert_eq!(saved.slug, "stable");
    assert_eq!(saved.body, "Changed");
    assert_eq!(store.list_notes().unwrap().len(), 1);
    let subtype: String = store
        .conn
        .query_row(
            "SELECT artifact_kind FROM notes WHERE id='source-id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(subtype, "document");
}

#[test]
fn external_note_update_keeps_pending_slug_and_subtype() {
    let store = store();
    ensure_notes_table(&store.conn).unwrap();
    let mut original = input("native-recorded-note", "", "Draft");
    original.source_cwd = Some("/project".into());
    original.tags = vec!["existing".into()];
    let saved = upsert_content(&store.conn, &original, "note", Some("document")).unwrap();
    assert!(saved.slug_pending);

    let mut update = saved.upsert(true);
    update.title = "New title".into();
    update.body = "Revised".into();
    let revised = store
        .update_note_preserving_artifact(update, &saved)
        .unwrap();
    assert_eq!(revised.id, saved.id);
    assert_eq!(revised.slug, saved.slug);
    assert!(revised.slug_pending);
    assert_eq!(revised.source_cwd, saved.source_cwd);
    assert_eq!(revised.tags, ["existing"]);
    let subtype: String = store
        .conn
        .query_row(
            "SELECT artifact_kind FROM notes WHERE id = ?1",
            [&saved.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(subtype, "document");
    let mut moved = revised.upsert(false);
    moved.source_cwd = Some("/other-project".into());
    let moved = upsert_content(&store.conn, &moved, "note", Some("document")).unwrap();
    let mut stale = revised.upsert(false);
    stale.body = "Stale write".into();
    assert!(store
        .update_note_preserving_artifact(stale, &revised)
        .is_err());
    assert_eq!(store.get_note(&moved.id).unwrap(), Some(moved));
}

#[test]
fn note_summary_projection_keeps_order_and_excludes_artifacts() {
    let store = store();
    let mut original = input("native", "Notes are indexed", "A saved body");
    original.tags = vec!["rust".into()];
    original.source_cwd = Some("/project".into());
    store.upsert_note(&original).unwrap();
    let mut earlier = input("gpui-note-42", "Earlier note", "An earlier body");
    earlier.tags = vec!["old".into()];
    earlier.source_cwd = Some("/archive".into());
    store.upsert_note(&earlier).unwrap();
    upsert_content(
        &store.conn,
        &input("artifact", "Artifact", "Separate"),
        "artifact",
        None,
    )
    .unwrap();
    store
        .conn
        .execute_batch("UPDATE notes SET updated_at=CASE id WHEN 'native' THEN 20 ELSE 10 END")
        .unwrap();
    assert_eq!(
        store
            .list_note_summaries()
            .unwrap()
            .into_iter()
            .map(|note| note.id)
            .collect::<Vec<_>>(),
        ["native", "gpui-note-42"]
    );
    assert_eq!(
        store.list_note_summaries().unwrap(),
        store
            .list_notes()
            .unwrap()
            .into_iter()
            .map(crate::notes::NoteSummary::from)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        store.get_note("gpui-note-42").unwrap().unwrap().body,
        earlier.body
    );
}

#[test]
fn legacy_note_references_are_selected_from_the_users_message() {
    let store = store();
    for (id, title, body) in [
        ("gpui-note-3", "Older note", "Third body"),
        ("gpui-note-5", "Second note", "Second body"),
        (
            "gpui-note-7",
            "Selected note",
            "First body references @note:3",
        ),
    ] {
        store.upsert_note(&input(id, title, body)).unwrap();
    }
    let request = "Use @note:7, then @note:5. @note:7\n> @note:3";
    let expanded = store
        .apply_legacy_notes_to_turn(request, format!("Prepared context @note:3\n{request}"))
        .unwrap();
    assert_eq!(
        expanded.matches("Referenced note: Selected note").count(),
        1
    );
    assert_eq!(expanded.matches("Referenced note: Second note").count(), 1);
    assert!(!expanded.contains("Third body"));
    assert!(expanded.ends_with(request));
}
