use super::*;
use serde_json::{Value, json};
use std::sync::Mutex;
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext};

fn blocks(rows: usize) -> Vec<Value> {
    (0..rows)
        .map(|at| {
            let role = ["user", "assistant"][at % 2];
            json!({"id": format!("b{at}"), "role": role, "text": format!("row {at}")})
        })
        .collect()
}

fn saved(store: &Mutex<Store>) -> Vec<SavedSession> {
    let store = store.lock().unwrap();
    let all = store.session_revisions().unwrap();
    all.into_iter()
        .map(|(session, revision)| SavedSession { session, revision })
        .collect()
}

#[test]
fn a_chosen_chat_opens_follows_new_turns_and_closes_when_deleted() {
    let cx = &mut TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/work/site").unwrap().id;
    let unused = store.create("codex", "/work/site").unwrap().id;
    store.seed_blocks(id, &blocks(30)).unwrap();
    let store = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        vorkspace_ui::fluid::init(cx);
        let source = store.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                Default::default(),
                size(px(1000.), px(700.)),
            ))),
            ..Default::default()
        };
        cx.open_window(options, |_, cx| {
            cx.new_entity(|_| RemoteWindow::new("mini".into(), source))
        })
        .unwrap()
    });
    let mut all = saved(&store);
    for saved in &mut all {
        saved.session.has_messages = saved.session.id != unused;
    }
    window
        .update(cx, |this, _, cx| this.receive(Feed::All(all), cx))
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("remote-chat-2").is_none());
    let row = visual
        .debug_bounds("remote-chat-1")
        .expect("the chat is listed");
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    let texts = |this: &RemoteWindow, cx: &App| {
        let chat = this.chat.as_ref().unwrap();
        assert!(chat.read.is_none() && chat.error.is_none());
        let rows = chat.view.read(cx).source_rows().to_vec();
        (rows.len(), rows.last().unwrap().text.clone())
    };
    window
        .update(visual, |this, _, cx| {
            assert_eq!(texts(this, cx), (20, "row 29".into()));
        })
        .unwrap();

    store.lock().unwrap().seed_blocks(id, &blocks(32)).unwrap();
    let mut changed = saved(&store);
    changed.retain(|saved| saved.session.id == id);
    changed[0].session.has_messages = true;
    window
        .update(visual, |this, _, cx| {
            let feed = Feed::Changed {
                saved: changed,
                removed: vec![],
            };
            this.receive(feed, cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |this, _, cx| {
            assert_eq!(texts(this, cx), (22, "row 31".into()));
            let removed = Feed::Changed {
                saved: vec![],
                removed: vec![id],
            };
            this.receive(removed, cx);
            assert!(this.chat.is_none() && this.order.is_empty());
        })
        .unwrap();
}

#[test]
fn a_chat_that_cannot_be_read_says_why_and_reads_again_after_reconnecting() {
    let cx = &mut TestAppContext::new();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/work").unwrap().id;
    store.seed_blocks(id, &blocks(2)).unwrap();
    let store = Arc::new(Mutex::new(store));
    let all = saved(&store);
    let this = cx.new_entity(|_| RemoteWindow::new("mini".into(), Arc::new(Link::default())));
    this.update(cx, |this, cx| {
        this.receive(Feed::All(all.clone()), cx);
        this.open(id, cx);
    });
    cx.run_until_parked();
    this.update(cx, |this, cx| {
        let chat = this.chat.as_ref().unwrap();
        assert!(chat.error.as_ref().unwrap().contains("Not connected"));
        this.source = store.clone();
        this.receive(Feed::All(all), cx);
    });
    cx.run_until_parked();
    this.read_with(cx, |this, _| {
        let chat = this.chat.as_ref().unwrap();
        assert!(chat.error.is_none() && chat.revision.is_some());
    });
}
