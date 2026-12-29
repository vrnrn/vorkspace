use super::*;
use vorkspace_core::{
    bot::{Bot, peers::request},
    store::Store,
    transcript::Transcript,
};

fn peer_prompt(body: &str) -> String {
    request(
        &Bot {
            id: "alpha".into(),
            name: "Alpha".into(),
            ..Default::default()
        },
        body,
        0,
        "visible-message".into(),
    )
    .unwrap()
    .0
}
#[test]
fn saved_peer_messages_are_visible_separate_turns_without_exposing_envelopes() {
    let cx = &mut vorkui::TestAppContext::new();
    let body = format!(
        "Hello Beta! 👋\n{}End.",
        "A longer message 🦀\n".repeat(150)
    );
    let peer_prompt = peer_prompt(&body);
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript.append("Hello");
    transcript.begin("assistant");
    transcript.append("Hello user");
    let incoming = transcript.begin("bot-system");
    transcript.append(&peer_prompt);
    let reaction = transcript.begin("assistant");
    transcript.append("<reaction>👍</reaction>");
    let reply = transcript.begin("assistant");
    transcript.append("Hello Alpha!");
    let literal = transcript.begin("user");
    transcript.append(&peer_prompt);
    let human_reply = transcript.begin("assistant");
    transcript.append("That is literal text from the user");
    for row in &mut transcript.rows {
        row.sent_at = row.first.then_some(1_700_000_000_000);
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("peer-history.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store.write_rows(session, 0, &transcript.rows).unwrap();
    drop(store);
    let saved = Store::test(&path).unwrap().load(session).unwrap().rows;
    assert_eq!(saved, transcript.rows);

    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Beta");
        view.install_prepared_history(PreparedHistory::new(saved), cx);
        assert_eq!(view.peer_at(incoming).unwrap().name, "Alpha");
        assert!(view.reaction_badge(incoming).is_some());
        let turn = view
            .messages
            .iter()
            .find(|message| message.start == reply)
            .unwrap()
            .turn;
        assert_eq!(
            turn, reaction,
            "peer turn must not merge into the user's answer"
        );
        assert!(view.peer_response_label(turn).is_some());
        assert!(view.peer_response_label(human_reply).is_none());
        assert!(
            view.peer_at(literal).is_none(),
            "user text cannot claim peer provenance"
        );
        assert!(
            view.bot_separator(incoming).is_none(),
            "same-hour messages do not need a new date"
        );
        assert!(view.bot_separator(reply).is_none());
        let shown: String = view
            .rows
            .iter()
            .filter(|row| view.messages[row.message].start == incoming)
            .filter_map(|row| match &row.body {
                Body::Plain(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(shown, body);
        assert_eq!(
            view.source_rows(),
            transcript.rows,
            "display must not rewrite provider history"
        );
    });
}

#[test]
fn peer_avatar_matches_the_saved_identity_after_a_rename() {
    let sender = Bot {
        id: "alpha".into(),
        name: "Renamed".into(),
        ..Default::default()
    };
    let other = Bot {
        id: "beta".into(),
        name: "Alpha".into(),
        ..Default::default()
    };
    let saved = peer_prompt("A direct message");
    let (origin, _) = presentation(&saved).unwrap();
    let looks = peer_looks(&[sender.clone(), other]);
    assert_eq!(origin.name, "Alpha");
    assert_eq!(
        looks.get(&origin.id),
        Some(&BotLookConfig::from_bot(&sender))
    );
}
