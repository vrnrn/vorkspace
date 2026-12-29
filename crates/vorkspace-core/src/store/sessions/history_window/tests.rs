use super::*;
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn pages_stay_valid_while_history_grows_and_refuse_a_moved_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks: Vec<_> = (0..50)
            .map(|i| {
                json!({
                    "id": format!("{i}"), "role": if i % 2 == 0 { "user" } else { "assistant" },
                    "text": format!("needle {i}"), "future": {"keep": i},
                    "turn": if i % 2 == 0 { json!({"provider":"codex", "model":format!("model-{i}")}) } else { Value::Null }
                })
            })
            .collect();
    store.replace_blocks(id, &blocks).unwrap();
    let full = blocks::project(&blocks);
    let newest = store.indexed_history_page(id, None, 10).unwrap();
    assert_eq!(newest.global_start, 30);
    assert_eq!(newest.rows, full[30..]);
    let full_turns = project_turns(&blocks).unwrap();
    assert_eq!(newest.turns.len(), 10);
    for (row, info) in &newest.turns {
        assert_eq!(info.model, full_turns[row].model);
    }
    let cursor = newest.before.unwrap();
    let pattern = crate::search::literal("needle").unwrap();
    let cancel = AtomicBool::new(false);
    let prefix = store.find_before(id, &cursor, &pattern, &cancel).unwrap();
    assert_eq!(prefix, (0..30).rev().collect::<Vec<_>>());
    assert!(store
        .find_before(id, &cursor, &pattern, &AtomicBool::new(true))
        .unwrap()
        .is_empty());

    let middle = store.indexed_history_page(id, Some(&cursor), 10).unwrap();
    assert_eq!(middle.global_start, 10);
    assert_eq!(middle.rows, full[10..30]);
    for (row, info) in &middle.turns {
        assert_eq!(info.model, full_turns[row].model);
    }
    let first = store
        .indexed_history_page(id, middle.before.as_ref(), 10)
        .unwrap();
    assert_eq!(first.global_start, 0);
    assert_eq!(first.rows, full[..10]);
    assert!(first.before.is_none());
    let (hits, _) = store
        .search_sessions("needle 0", Arc::new(AtomicBool::new(false)))
        .unwrap();
    assert!(hits.iter().any(|hit| hit.target
        == crate::search::Target::Message {
            session: id,
            row: 0
        }));

    let other = Connection::open(&path).unwrap();
    // A live turn appends after the window. Earlier text is read as it is now.
    other.execute("UPDATE session_blocks SET block_json=json_set(block_json,'$.text','external') WHERE session_id=?1 AND position IN (12,49)", [id]).unwrap();
    let edited = store.indexed_history_page(id, Some(&cursor), 10).unwrap();
    assert_eq!(edited.global_start, 10);
    assert_eq!(edited.rows[2].text, "external");
    assert_eq!(edited.rows[3..], full[13..30]);
    other
        .execute(
            "UPDATE session_blocks SET row_start=row_start+1 WHERE session_id=?1 AND position>=30",
            [id],
        )
        .unwrap();
    assert!(store
        .indexed_history_page(id, Some(&cursor), 10)
        .unwrap_err()
        .contains("changed"));
    assert!(store
        .find_before(id, &cursor, &pattern, &cancel)
        .unwrap_err()
        .contains("changed"));
    let retry = store.indexed_history_page(id, None, 10).unwrap();
    assert!(store
        .indexed_history_page(id, retry.before.as_ref(), 10)
        .is_ok());
    assert!(store.indexed_history_page(id, None, 0).is_err());
    let other = store.create("codex", "/other").unwrap();
    assert!(store
        .indexed_history_page(other.id, retry.before.as_ref(), 10)
        .is_err());
}

#[test]
fn find_in_saved_pages_matches_global_rows_and_skips_internal_text() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks = [
        json!({"id":"a", "role":"user", "text":format!("{}needle", "a".repeat(crate::transcript::ROW_BYTES - 2))}),
        json!({"id":"b", "role":"assistant", "text":"needle"}),
        json!({"id":"c", "role":"user", "internal":true, "text":"needle"}),
        json!({"id":"d", "role":"reasoning", "text":"needle"}),
        json!({"id":"e", "role":"user", "text":"needle"}),
    ];
    store.replace_blocks(id, &blocks).unwrap();
    let recent = store.indexed_history_page(id, None, 1).unwrap();
    let pattern = crate::search::literal("needle").unwrap();
    let cancel = AtomicBool::new(false);
    let older = store
        .find_before(id, recent.before.as_ref().unwrap(), &pattern, &cancel)
        .unwrap();
    assert_eq!(older, [2, 0]);
    let full = store.load(id).unwrap();
    assert_eq!(
        crate::search::matching_rows(&full.rows, &pattern, &cancel),
        [0, 2, recent.global_start]
    );
}

#[test]
fn last_page_does_not_decode_earlier_payloads() {
    let store = Store::open_vorkspace(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let blocks = [
        json!({"id":"old","role":"user","text":"Initial question"}),
        json!({"id":"large","role":"assistant","text":"a".repeat(1<<20)}),
        json!({"id":"recent","role":"user","text":"Latest question"}),
        json!({"id":"answer","role":"assistant","text":"Short answer"}),
    ];
    store.seed_blocks(session.id, &blocks).unwrap();
    HISTORY_READ_BYTES.with(|count| count.set(0));
    let page = store.indexed_history_page(session.id, None, 1).unwrap();
    let bytes = HISTORY_READ_BYTES.with(|count| count.get());
    assert!(bytes < 256, "Read {bytes} bytes for the last two messages");
    assert_eq!(page.rows[0].text, "Latest question");
    assert_eq!(page.global_start, blocks::project(&blocks[..2]).len());
    let older = store
        .indexed_history_page(session.id, page.before.as_ref(), 1)
        .unwrap();
    assert_eq!(older.rows.len(), page.global_start);
    assert!(older.before.is_none());
}
