use super::*;
use crate::{
    store::Store,
    transcript::{Row, Transcript},
};
use std::sync::{atomic::AtomicBool, Arc};

#[test]
fn checklist_find_matches_source_and_display_without_expanding_other_literals() {
    let rows = [
        row("assistant", "Review\n- [X] Build v1.2", true),
        row("assistant", "  1. [ ] Review", true),
        row("assistant", "index[x] = [ ]", true),
        row("assistant", "☑ Build v1x2", true),
    ];
    let find = |q| matching_rows(&rows, &message_pattern(q).unwrap(), &AtomicBool::new(false));
    assert_eq!(find("☑ Build v1.2"), [0]);
    assert_eq!(find("☐"), [1]);
    assert_eq!(find("☑"), [0, 3]);
    assert_eq!(find("[x] Build"), [0, 3]);
    assert_eq!(find("index[x]"), [2]);
}

fn row(role: &str, text: &str, first: bool) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first,
        sent_at: None,
    }
}

#[test]
fn search_highlights_preserve_user_titles_and_utf8_boundaries() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut session = store.create("codex", "/project").unwrap();
    session.title = "codex · Résumé repair".into();
    let hits = titles(&[session.clone()], "résumé");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, session.title);
    assert!(hits[0]
        .highlights
        .iter()
        .all(|range| hits[0].title.get(range.clone()).is_some()));
    assert_eq!(hits[0].highlights[0].start, "codex · ".len());
    let hit = message_hit(
        &session,
        0,
        "user",
        "needle",
        &literal("needle").unwrap(),
        false,
    )
    .unwrap();
    assert_eq!(hit.meta, session.title);
}

#[test]
fn saved_search_rejoins_messages_is_literal_and_survives_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/other/project").unwrap();
    store
        .write_rows(
            session.id,
            0,
            &[
                row("user", "find the café and ", true),
                row("user", "100%_literal", false),
                row("reasoning", "private reasoning 100%_literal", true),
                row("assistant", "nothing matching", true),
            ],
        )
        .unwrap();
    drop(store);
    let store = Store::test(&path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let (hits, truncated) = store
        .search_sessions("CAFÉ and 100%_literal", cancel.clone())
        .unwrap();
    assert!(!truncated);
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].target,
        Target::Message {
            session: session.id,
            row: 0
        }
    );
    assert!(hits[0].title.contains("café and 100%_literal"));
    assert!(store
        .search_sessions("100Xliteral", cancel)
        .unwrap()
        .0
        .is_empty());
}

#[test]
fn cancelled_session_search_does_not_interrupt_later_store_operations() {
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let s = store.create("claude", "/a").unwrap();
    store
        .write_rows(s.id, 0, &[row("user", "needle", true)])
        .unwrap();
    assert!(store
        .search_sessions("needle", Arc::new(AtomicBool::new(true)))
        .unwrap()
        .0
        .is_empty());
    store.title(s.id, "renamed").unwrap();
    assert_eq!(
        store
            .search_sessions("needle", Arc::new(AtomicBool::new(false)))
            .unwrap()
            .0
            .len(),
        1
    );
}

#[test]
fn live_search_finds_split_phrases_tools_and_skips_reasoning() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let s = store.create("codex", "/a").unwrap();
    let mut transcript = Transcript::default();
    transcript.begin("assistant");
    transcript.append(&format!(
        "{}café needle",
        "a".repeat(crate::transcript::ROW_BYTES - 3)
    ));
    transcript.begin("reasoning");
    transcript.append("café needle hidden");
    transcript.begin("tool");
    transcript.append(
        &serde_json::to_string(&crate::tool::ToolCall {
            id: "x".into(),
            name: "Read".into(),
            input: "{\"path\":\"café needle.rs\"}".into(),
            output: "tool output".into(),
            state: crate::tool::ToolState::Completed,
            display: None,
        })
        .unwrap(),
    );
    let hits = messages(
        &s,
        &transcript.rows,
        &literal("café needle").unwrap(),
        &AtomicBool::new(false),
    );
    assert_eq!(hits.len(), 2);
    assert!(hits[0].title.contains("café needle"));
    assert!(hits[1].title.contains("café needle.rs"));
}

#[test]
fn tool_matches_show_the_matching_value_and_prioritize_the_conversation() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let s = store.create("codex", "/a").unwrap();
    let mut tool = crate::tool::ToolCall::new("1", "vorkspace_visual:tasks_list");
    let reply = serde_json::json!({"ok":true,"result":{"tasks":[{"opaqueField":"T-1","title":"Verify café recovery"}]}});
    tool.output =
        serde_json::json!({"content":[{"type":"text","text":reply.to_string()}]}).to_string();
    let text = serde_json::to_string(&tool).unwrap();
    let pattern = literal("CAFÉ").unwrap();
    let hit = message_hit(&s, 7, "tool", &text, &pattern, true).unwrap();
    assert!(hit.title.contains("Verify café recovery"));
    assert!(!hit.title.contains('"'), "{}", hit.title);
    assert_eq!(&hit.title[hit.highlights[0].clone()], "café");
    assert_eq!(
        hit.target,
        Target::Message {
            session: s.id,
            row: 7
        }
    );
    let answer = message_hit(&s, 8, "assistant", "café is ready", &pattern, false).unwrap();
    assert!(answer.score > hit.score);
    // Looking for a literal field name can still find the raw tool output.
    assert!(message_hit(
        &s,
        7,
        "tool",
        &text,
        &literal("opaqueField").unwrap(),
        false
    )
    .is_some());
}

#[test]
fn grouping_applies_scope_limits_and_prefers_live_matches() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut s = store.create("codex", "/a").unwrap();
    s.title = "Search results".into();
    let mut hits = titles(&[s.clone()], "search");
    let query = literal("search").unwrap();
    for i in 0..30 {
        hits.push(message_hit(&s, i, "assistant", "search here", &query, false).unwrap());
        hits.push(message_hit(&s, i, "assistant", "search live", &query, true).unwrap());
    }
    let all = grouped(&hits, Scope::All);
    assert_eq!(all.len(), 9);
    assert!(matches!(all[0].target, Target::Conversation(_)));
    assert!(all[1..].iter().all(|h| h.title == "search live"));
    assert_eq!(grouped(&hits, Scope::Conversations).len(), 25);
    assert!(grouped(&hits, Scope::Files).is_empty());
}

#[test]
fn fuzzy_paths_prefer_filenames_and_keep_utf8_highlight_ranges() {
    assert!(fuzzy("İ", "İstanbul").is_some());
    assert!(fuzzy("side srch", "Fix sidebar search").is_some());
    let (_, ranges) = fuzzy("café", "Café search").unwrap();
    assert_eq!(&"Café search"[ranges[3].clone()], "é");
    let files = vec![
        ProjectFile {
            name: "app.rs".into(),
            path: "/a/search/app.rs".into(),
            relative: "search/app.rs".into(),
        },
        ProjectFile {
            name: "search.rs".into(),
            path: "/a/search.rs".into(),
            relative: "search.rs".into(),
        },
    ];
    assert_eq!(filenames(&files, "search", &[])[0].title, "search.rs");
    let text = format!("{}café needle{}", "🙂 ".repeat(90), " end".repeat(90));
    let preview = conversation::snippet(
        &text,
        literal("CAFÉ needle").unwrap().find(&text).unwrap().range(),
    );
    assert!(preview.starts_with('…') && preview.ends_with('…'));
    assert!(preview.contains("café needle"));
}

#[test]
fn unopened_titles_are_searchable_and_the_reader_sees_new_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::test(&dir.path().join("search.db")).unwrap();
    let session = store.create("codex", "/another-project").unwrap();
    store
        .title(session.id, "Unopened needle conversation")
        .unwrap();
    store
        .write_rows(session.id, 0, &[row("user", "unrelated body", true)])
        .unwrap();
    let reader = Store::read_vorkspace(store.database_path()).unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let hits = reader.search_sessions("needle", flag.clone()).unwrap().0;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target, Target::Conversation(session.id));
    store
        .write_rows(
            session.id,
            1,
            &[row("assistant", "new needle message", true)],
        )
        .unwrap();
    let hits = reader.search_sessions("needle", flag).unwrap().0;
    assert!(hits.iter().any(|h| h.target
        == Target::Message {
            session: session.id,
            row: 1
        }));
}

#[test]
fn an_empty_query_offers_recent_conversations_files_and_projects() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut older = store.create("codex", "/project").unwrap();
    older.title = "Older".into();
    older.has_messages = true;
    older.updated_at = 10;
    let mut newer = older.clone();
    newer.id += 1;
    newer.title = "Newer".into();
    newer.updated_at = 20;
    let mut blank = older.clone();
    blank.id += 2;
    blank.has_messages = false;
    let file = |name: &str| ProjectFile {
        name: name.into(),
        path: format!("/project/{name}"),
        relative: name.into(),
    };
    let files = [file("a.rs"), file("b.rs"), file("c.rs")];
    // Most recently opened first; a path no longer listed is skipped.
    let recent = [
        "/project/c.rs".into(),
        "/gone.rs".into(),
        "/project/a.rs".into(),
        "/project/c.rs".into(),
    ];
    let hits = recents(
        &[older, newer, blank],
        &files,
        &recent,
        &["/project".into()],
        Scope::All,
    );
    let titles: Vec<_> = hits.iter().map(|h| h.title.as_str()).collect();
    assert_eq!(titles, ["Newer", "Older", "c.rs", "a.rs", "project"]);
    let only_files = recents(&[], &files, &recent, &[], Scope::Files);
    assert_eq!(only_files.len(), 2);
}

#[test]
fn recents_break_timestamp_ties_the_same_way_in_each_scope() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let mut session = store.create("codex", "/folder").unwrap();
    session.has_messages = true;
    session.updated_at = 10;
    let mut rows: Vec<_> = (1..=40)
        .map(|id| Session {
            id,
            ..session.clone()
        })
        .collect();
    rows[30].updated_at += 1;
    let all = recents(&rows, &[], &[], &[], Scope::All);
    rows.reverse();
    let chats = recents(&rows, &[], &[], &[], Scope::Conversations);
    assert_eq!(all[0].target, Target::Conversation(31));
    assert_eq!(all.len(), 8);
    assert_eq!(chats.len(), 24);
    assert!(all.iter().zip(chats).all(|(a, b)| a.id == b.id));
}
