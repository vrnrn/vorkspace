use super::*;
use crate::transcript::Row;
use std::path::Path;

#[test]
fn native_peer_pages_bound_rows_text_and_skip_private_payloads() {
    let mut store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let mut rows = Vec::new();
    for i in 0..300 {
        rows.push(Row {
            role: if i % 2 == 0 { "assistant" } else { "tool" }.into(),
            text: if i % 2 == 0 {
                format!("{i}:{}", "🦀".repeat(100))
            } else {
                serde_json::to_string(&crate::tool::ToolCall {
                    output: "Private tool payload".into(),
                    ..crate::tool::ToolCall::new(&format!("tool-{i}"), "Read")
                })
                .unwrap()
            },
            first: true,
            sent_at: None,
        });
    }
    store.write_rows(id, 0, &rows).unwrap();
    let saved = store.read_blocks(id).unwrap();
    let page = store.peer_history(id, None, 10, 100).unwrap();
    assert_eq!(page["before"], 290);
    assert_eq!(page["hasMore"], true);
    assert_eq!(page["messages"].as_array().unwrap().len(), 5);
    for message in page["messages"].as_array().unwrap() {
        assert_eq!(message["role"], "assistant");
        assert!(message["text"].as_str().unwrap().chars().count() <= 10);
        assert_eq!(message["truncated"], true);
    }
    let next = store
        .peer_history(id, page["before"].as_u64(), 10, 100)
        .unwrap();
    assert_eq!(next["before"], 280);
    assert!(!next["messages"].to_string().contains("290:"));
    assert_eq!(store.read_blocks(id).unwrap(), saved);
}

#[test]
fn peer_pages_read_only_the_selected_blocks_and_preserve_their_owner() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks = [
        json!({"id":"private","role":"assistant","internal":true,"text":"Hidden peer envelope"}),
        json!({"id":"user","role":"user","text":"Hello"}),
        json!({"id":"tool","role":"tool","text":serde_json::to_string(&crate::tool::ToolCall::new("read","Read")).unwrap()}),
        json!({"id":"answer","role":"assistant","text":"Hello 🦀"}),
    ];
    store.seed_blocks(id, &blocks).unwrap();
    let earlier = store.peer_history(id, Some(2), 2, 100).unwrap();
    assert_eq!(
        earlier["messages"],
        json!([{"role":"user","text":"Hello","truncated":false}])
    );
    assert_eq!(earlier["hasMore"], false);

    // An older block outside the page must never be parsed.
    let source = id;
    store
        .conn
        .execute(
            "UPDATE session_blocks SET block_json='broken JSON' WHERE session_id=?1 AND block_id='private'",
            [source],
        )
        .unwrap();
    let page = store.peer_history(id, None, 2, 100).unwrap();
    assert_eq!(page["before"], 2);
    assert_eq!(
        page["messages"],
        json!([{"role":"assistant","text":"Hello 🦀","truncated":false}])
    );
}

#[test]
fn peer_excerpt_preserves_prose_without_disclosing_cards_or_interjections() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks = json!([
        {"id":"prompt","role":"user","text":"A user request"},
        {"id":"answer","role":"assistant","text":"Public prose"},
        {"id":"summary","role":"assistant","text":"Public summary","botCard":{"type":"document"}},
        {"id":"card","role":"assistant","text":"","botCard":{"type":"document"}},
        {"id":"notice","role":"interjection","text":"Interjection"}
    ]);
    store.seed_blocks(id, blocks.as_array().unwrap()).unwrap();
    let page = store.peer_history(id, None, 40, 24_000).unwrap();
    let expected = store
        .load(id)
        .unwrap()
        .rows
        .into_iter()
        .filter(|r| matches!(r.role.as_str(), "user" | "assistant"))
        .map(|r| json!({"role":r.role,"text":r.text,"truncated":false}))
        .collect::<Vec<_>>();
    assert_eq!(page["messages"], json!(expected));
}

#[test]
fn oversized_source_block_fails_without_rewriting_it() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let large = json!({
        "id":"large",
        "role":"assistant",
        "text":"🦀".repeat(BLOCK_BYTES as usize / 4 + 1)
    });
    store.seed_blocks(id, std::slice::from_ref(&large)).unwrap();
    assert!(store
        .peer_history(id, None, 40, 24_000)
        .unwrap_err()
        .contains("source block"));
    assert_eq!(store.read_blocks(id).unwrap(), vec![large]);
}
