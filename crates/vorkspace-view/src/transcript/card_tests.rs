use super::*;
use serde_json::{Value, json};
use vorkui::TestAppContext;

fn row(role: &str, text: impl ToString) -> Row {
    Row {
        role: role.into(),
        text: text.to_string(),
        first: true,
        sent_at: Some(1_000),
    }
}
fn explicit(id: Value, card: &str) -> Row {
    row(
        "bot-card",
        json!({"id":card,"type":"document","documentId":id.to_string(),
        "title":"Same title","note":"Keep the report instructions","future":{"keep":true}}),
    )
}
fn visible(view: &TranscriptView) -> Vec<((usize, usize), Value)> {
    view.rows
        .iter()
        .filter_map(|r| match &r.body {
            Body::BotCard(value) => Some((r.key, value.clone())),
            _ => None,
        })
        .collect()
}
fn fixture(cx: &mut TestAppContext, bot: bool) -> vorkui::Entity<TranscriptView> {
    vorkspace_ui::clock::use_test_clock(cx);
    cx.new_entity(|_| {
        let mut view = TranscriptView::new();
        if bot {
            view.bot_mode("squircle", 0xe86b5f, "BotCat");
        }
        view
    })
}

#[test]
fn transcript_collapses_diagnostics_but_preserves_user_provided_logs() {
    let cx = &mut TestAppContext::new();
    for bot in [true, false] {
        let view = fixture(cx, bot);
        view.update(cx, |view, cx| {
            let mut tail = row("error", "private details");
            tail.first = false;
            view.patch(
                0,
                vec![
                    row("user", "Traceback in my code"),
                    row("error", "Traceback from provider"),
                    tail,
                ],
                cx,
            );
            let plain: Vec<&str> = view
                .rows
                .iter()
                .filter_map(|r| match &r.body {
                    Body::Plain(text) => Some(text.as_ref()),
                    _ => None,
                })
                .collect();
            assert_eq!(plain, ["Traceback in my code", "Reply interrupted"]);
        });
    }
}

#[test]
fn cards_peer_prompts_and_habits_are_not_weak_identity_matches() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = fixture(cx, true);
    view.update(cx, |view, cx| {
        view.patch(0, vec![row("user", "Link"), explicit(json!(7), "first"), row("assistant", "Linked"), row("bot-system", "<bot_peer_message>\nFrom: {\"id\":\"peer\",\"name\":\"Peer\",\"hop\":1}\nContext\n</bot_peer_message>\n\nPlease link it"), explicit(json!(7), "peer")], cx);
        assert_eq!(visible(view).len(), 2, "a peer prompt opens an independent response");
        view.patch(5, vec![row("bot-card", json!({"type":"document","documentId":"d"})), row("bot-card", json!({"type":"document"})), row("bot-card", json!({"type":"document"})), row("bot-card", json!({"type":"habit","name":"Same"})), row("bot-card", json!({"type":"habit","name":"Same"}))], cx);
        assert_eq!(visible(view).len(), 7, "malformed cards and habit choices stay distinct");
    });
}

#[test]
fn cards_replaced_source_anchor_does_not_leave_an_outgoing_duplicate() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = fixture(cx, true);
    view.update(cx, |view, cx| {
        view.streaming(true, cx);
        view.patch(
            0,
            vec![
                row("user", "Link"),
                explicit(json!(7), "a"),
                explicit(json!(7), "replay"),
            ],
            cx,
        );
        assert_eq!(visible(view).len(), 1);
        let old_key = visible(view)[0].0;
        view.patch(
            1,
            vec![row("assistant", "Linked"), explicit(json!(7), "replay")],
            cx,
        );
        assert_eq!(
            visible(view).len(),
            1,
            "no duplicate even before the animation clock advances"
        );
        assert_eq!(
            visible(view)[0].0,
            old_key,
            "the resource retains its scroll anchor across source replacement"
        );
        assert!(!view.motions.contains_key(&old_key));
    });
}

#[test]
fn cards_documents_merge_latest_fields_in_both_orders_without_title_dedup() {
    let cx = &mut vorkui::TestAppContext::new();
    for reverse in [false, true] {
        let view = fixture(cx, true);
        let first = row(
            "bot-card",
            json!({"id":"artifact:d","type":"document","documentId":"d","title":"Same title","kind":"html","summary":"initial"}),
        );
        let explicit = row(
            "bot-card",
            json!({"id":"explicit","type":"document","documentId":"d","title":"Same title","note":"Keep this","action":{"keep":true}}),
        );
        let mut rows = vec![row("user", "Write"), row("assistant", "Written")];
        rows.extend(if reverse {
            vec![explicit, first]
        } else {
            vec![first, explicit]
        });
        view.update(cx, |view, cx| {
            view.patch(0, rows, cx);
            let key = visible(view)[0].0;
            assert_eq!(visible(view).len(), 1);
            view.patch(4, vec![row("bot-card", json!({"type":"document","documentId":"d","title":"Latest title","summary":"latest"})), row("bot-card", json!({"type":"document","documentId":"other","title":"Latest title"}))], cx);
            let cards = visible(view);
            assert_eq!(cards.len(), 2);
            assert_eq!(cards[0].0, key);
            assert_eq!(cards[0].1["id"], if reverse {"explicit"} else {"artifact:d"});
            assert_eq!(cards[0].1["title"], "Latest title");
            assert_eq!(cards[0].1["summary"], "latest");
            assert_eq!(cards[0].1["kind"], "html");
            assert_eq!(cards[0].1["note"], "Keep this");
            assert_eq!(cards[0].1["action"]["keep"], true);
            let cards = visible(view);
            view.rebuild(5, cx);
            assert_eq!(visible(view), cards);
        });
    }
}

#[test]
fn cards_many_resources_have_distinct_stable_keys() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = fixture(cx, true);
    view.update(cx, |view, cx| {
        let mut rows = vec![row("user", "Write reports"), row("assistant", "Done")];
        for id in 1..=150 {
            rows.push(row(
                "bot-card",
                json!({"type":"document","documentId":format!("d-{id}"),"title":"Same title"}),
            ));
        }
        view.patch(0, rows, cx);
        assert_eq!(visible(view).len(), 150);
        let keys: HashSet<_> = visible(view).iter().map(|r| r.0).collect();
        assert_eq!(keys.len(), 150);
        let before = visible(view);
        view.rebuild(149, cx);
        assert_eq!(visible(view), before);
    });
}

#[test]
fn cards_shared_history_projection_and_save_preserve_duplicate_source_blocks() {
    let cx = &mut vorkui::TestAppContext::new();
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("desktop.db");
    let mut store = vorkspace_core::store::Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/repo").unwrap();
    let blocks = json!([
        {"id":"prompt","role":"user","text":"Write reports","future":{"keep":1}},
        {"id":"document-initial","role":"assistant","text":"","botCard":{"type":"document","documentId":"report","kind":"html","title":"Report","summary":"initial","future":3}},
        {"id":"habit-card","role":"assistant","text":"","botCard":{"type":"habit","name":"Weekly digest","future":4},"future":5},
        {"id":"document-card","role":"assistant","text":"","botCard":{"type":"document","documentId":"report","title":"Report","summary":"latest","future":6}},
        {"id":"reply","role":"assistant","text":"Done","future":7}
    ]);
    let conn = rusqlite::Connection::open(&path).unwrap();
    store
        .seed_blocks(session.id, blocks.as_array().unwrap())
        .unwrap();
    let source = store.load(session.id).unwrap().rows;
    let view = fixture(cx, true);
    view.update(cx, |view, cx| {
        view.install_prepared_history(PreparedHistory::new(source.clone()), cx);
        assert_eq!(visible(view).len(), 2);
        assert_eq!(view.source_rows(), source);
        let document = visible(view)
            .into_iter()
            .find(|(_, v)| v["type"] == "document")
            .unwrap()
            .1;
        assert_eq!(document["summary"], "latest");
        assert_eq!(document["kind"], "html");
        assert_eq!(document["future"], 6);
    });
    let mut updated = source.clone();
    updated.last_mut().unwrap().text = "Done and reviewed".into();
    store.write_rows(session.id, 0, &updated).unwrap();
    drop(store);
    let store = vorkspace_core::store::Store::open_vorkspace(&path).unwrap();
    let reopened = store.load(session.id).unwrap().rows;
    assert_eq!(reopened, updated);
    let mut query = conn
        .prepare("SELECT block_json FROM session_blocks ORDER BY position")
        .unwrap();
    let saved = query
        .query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|r| serde_json::from_str::<Value>(&r.unwrap()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(saved.len(), 5);
    let mut expected = blocks;
    expected[4]["text"] = json!("Done and reviewed");
    // The adapter may update native envelope fields on edited prose, while
    // every original card-bearing block must remain byte-for-value identical.
    for index in 0..4 {
        assert_eq!(saved[index], expected[index]);
    }
    assert_eq!(saved[4]["future"], 7);
    assert_eq!(saved[4]["text"], "Done and reviewed");
    view.update(cx, |view, cx| {
        view.install_prepared_history(PreparedHistory::new(reopened), cx);
        assert_eq!(visible(view).len(), 2);
    });
}
