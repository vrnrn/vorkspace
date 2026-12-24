use super::*;
use std::{rc::Rc, sync::Mutex};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle, size};

fn chat(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        input::bind(cx);
        let store = Store::test(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/private/tmp/bot-chat-ui").unwrap();
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                view.loaded = true;
                view.configure_bot(
                    &Bot {
                        name: "Sam".into(),
                        ..Default::default()
                    },
                    "/private/tmp".into(),
                    cx,
                );
                view.bot_post_reports(&[("assistant", "Checking the change.")], cx)
                    .unwrap();
                view.input
                    .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
                view
            })
        })
        .unwrap()
    })
}

#[test]
fn island_status_distinguishes_finished_work_from_attention_and_active_turns() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, _| {
            view.history_read = history::ReadState::Idle;
            view.status = "Ready".into();
            view.summary.has_messages = true;
            assert_eq!(view.bot_status_label(), "Done");
            view.set_running_for_test(true);
            view.status = "Thinking…".into();
            assert_eq!(view.bot_status_label(), "Thinking");
            view.status = "Running a tool".into();
            assert_eq!(view.bot_status_label(), "Working");
            view.settings.usage_limit = Some(Default::default());
            assert_eq!(view.bot_status_label(), "Usage limit reached");
            view.settings.usage_limit = None;
            view.set_running_for_test(false);
            view.status = "Provider disconnected".into();
            assert_eq!(
                view.bot_status_label(),
                "Needs attention",
                "an error must never look done"
            );
        })
        .unwrap();
}

#[test]
fn operator_is_limited_to_the_current_bot_turn_and_its_access() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    window
        .update(cx, |view, _, _| {
            assert!(view.completion.is_none());
            assert!(!view.operator_allows("models.list"));
            view.settings.access = AccessMode::ReadOnly;
            view.set_running_for_test(true);
            assert!(view.operator_allows("models.list"));
            assert!(!view.operator_allows("bots.send"));
            view.settings.access = AccessMode::FullAccess;
            assert!(!view.operator_allows("bots.send"));
            view.set_running_for_test(false);
            assert!(!view.operator_allows("models.list"));
            view.set_running_for_test(true);
            assert!(view.operator_allows("bots.send"));
            view.loaded = false;
            assert!(!view.operator_allows("bots.send"));
            view.loaded = true;
            view.turn.state = TurnState::Stopping;
            assert!(!view.operator_allows("models.list"));
        })
        .unwrap();
}

#[test]
fn typing_keeps_the_unchanged_bot_transcript_rendered() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(size(px(900.), px(680.)));
    window
        .update(visual, |view, window, cx| {
            window.focus(&view.input.focus_handle(cx), cx);
        })
        .unwrap();
    visual.run_until_parked();
    // Establish the nonempty composer and its final geometry before measuring.
    visual.simulate_input("a");
    visual.run_until_parked();
    let (transcript, draft, source, renders) = window
        .read_with(visual, |view, cx| {
            let transcript = view.transcript.read(cx);
            (
                view.transcript.clone(),
                view.input.read(cx).content.to_string(),
                transcript.source_rows().to_vec(),
                transcript.render_passes,
            )
        })
        .unwrap();
    for _ in 0..60 {
        visual.simulate_input("a");
        visual.run_until_parked();
    }
    transcript.read_with(visual, |view, _| {
        assert_eq!(view.render_passes, renders);
        assert_eq!(view.source_rows(), source);
    });
    window
        .update(visual, |view, window, cx| {
            assert_eq!(
                view.input.read(cx).content.as_str(),
                draft + &"a".repeat(60)
            );
            assert!(view.input.focus_handle(cx).is_focused(window));
        })
        .unwrap();

    window
        .update(visual, |view, _, cx| {
            view.bot_post_reports(&[("assistant", "A newly published reply.")], cx)
                .unwrap();
        })
        .unwrap();
    visual.run_until_parked();
    transcript.read_with(visual, |view, _| {
        assert!(view.render_passes > renders);
        assert_eq!(
            view.source_rows().last().unwrap().text,
            "A newly published reply."
        );
    });
}

#[test]
fn unchanged_header_does_not_notify_the_chat_or_rebuild_its_transcript() {
    let cx = &mut vorkui::TestAppContext::new();
    use std::cell::Cell;
    let window = chat(cx);
    window
        .update(cx, |view, _, cx| view.show_bot_header(None, cx))
        .unwrap();
    cx.run_until_parked();
    let transcript = window
        .read_with(cx, |view, _| view.transcript.clone())
        .unwrap();
    let chat = window.root(cx).unwrap();
    let notifications = Rc::new(Cell::new(0));
    let observed = notifications.clone();
    let _subscription =
        cx.update(|cx| cx.observe(&chat, move |_, _| observed.set(observed.get() + 1)));
    let renders = transcript.read_with(cx, |view, _| view.render_passes);
    window
        .update(cx, |view, _, cx| view.show_bot_header(None, cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 0);
    assert_eq!(
        transcript.read_with(cx, |view, _| view.render_passes),
        renders
    );
}

fn card_fixture(
    cx: &mut TestAppContext,
) -> (
    WindowHandle<Conversation>,
    Database,
    i64,
    usize,
    serde_json::Value,
) {
    let window = chat(cx);
    let (store, id, index, card) = window.update(cx, |view, _, cx| {
        let card = serde_json::json!({"id":"refresh-card","type":"session","sessionId":1,"title":"Old"});
        let index = view.bot_rows(cx).len();
        view.bot_post_reports(&[("bot-card", &card.to_string())], cx).unwrap();
        (view.store.clone(), view.summary.id, index, card)
    }).unwrap();
    (window, store, id, index, card)
}

#[test]
fn card_save_admission_stays_responsive_and_publishes_latest_at_the_current_row() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, store, id, index, card) = card_fixture(cx);
    let guard = locked(&store).unwrap();
    window
        .update(cx, |view, _, cx| {
            // This would deadlock if admission took the Store mutex on the UI.
            view.bot_patch_card(
                index,
                "refresh-card",
                view.submission_generation,
                card.clone(),
                card.clone(),
                cx,
            )
            .unwrap();
            assert!(view.bot_ui.card_versions.is_empty());
            for title in ["One", "Two"] {
                let mut next = card.clone();
                next["title"] = serde_json::json!(title);
                view.bot_patch_card(
                    index,
                    "refresh-card",
                    view.submission_generation,
                    card.clone(),
                    next,
                    cx,
                )
                .unwrap();
            }
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&view.bot_rows(cx)[index].text).unwrap(),
                card
            );
            view.input.update(cx, |input, cx| {
                input.set_text("Still responsive".into(), cx)
            });
            // A reprojected row position cannot redirect the completion's identity.
            let mut rows = view.bot_rows(cx).to_vec();
            rows.insert(
                0,
                vorkspace_core::transcript::Row {
                    role: "assistant".into(),
                    text: "Synthetic prefix".into(),
                    first: true,
                    sent_at: None,
                },
            );
            view.transcript.update(cx, |t, cx| t.patch(0, rows, cx));
        })
        .unwrap();
    drop(guard);
    cx.update(|cx| crate::card_saves::finish_for_test(cx));
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            let (_, saved) = card_at(view.bot_rows(cx), index, "refresh-card").unwrap();
            assert_eq!(saved["title"], "Two");
            assert_eq!(view.bot_rows(cx)[0].text, "Synthetic prefix");
            assert_eq!(view.input.read(cx).content, "Still responsive");
        })
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &locked(&store).unwrap().load(id).unwrap().rows[index].text
        )
        .unwrap()["title"],
        "Two"
    );
}

#[test]
fn committed_card_refresh_survives_a_new_submission_and_the_next_refresh() {
    let cx = &mut vorkui::TestAppContext::new();
    for advance_before_commit in [true, false] {
        let (window, store, session, index, original) = card_fixture(cx);
        let mut committed = original.clone();
        committed["title"] = serde_json::json!("Committed");
        let guard = locked(&store).unwrap();
        let generation = window
            .update(cx, |view, _, cx| {
                let generation = view.submission_generation;
                view.bot_patch_card(
                    index,
                    "refresh-card",
                    generation,
                    original.clone(),
                    committed.clone(),
                    cx,
                )
                .unwrap();
                if advance_before_commit {
                    view.submission_generation += 1;
                }
                generation
            })
            .unwrap();
        drop(guard);
        // Wait for the actual worker's commit without handling the UI receipt
        // or closing the worker that must perform the following refresh.
        cx.update(|cx| crate::card_saves::wait_for_saves_for_test(cx));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &locked(&store).unwrap().load(session).unwrap().rows[index].text
            )
            .unwrap(),
            committed
        );
        window
            .update(cx, |view, _, cx| {
                assert_eq!(
                    card_at(view.bot_rows(cx), index, "refresh-card").unwrap().1,
                    original
                );
                if !advance_before_commit {
                    view.submission_generation += 1;
                }
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert_eq!(
                    card_at(view.bot_rows(cx), index, "refresh-card").unwrap().1,
                    committed
                );
                assert!(view.bot_ui.card_versions.is_empty());
                assert_eq!(view.input.read(cx).content, "Unsent draft");
                // A fetch begun in the old submission is still inadmissible,
                // even though it now happens to match the reconciled base.
                let mut delayed = committed.clone();
                delayed["title"] = serde_json::json!("Obsolete fetch");
                view.bot_patch_card(
                    index,
                    "refresh-card",
                    generation,
                    committed.clone(),
                    delayed,
                    cx,
                )
                .unwrap();
                assert!(view.bot_ui.card_versions.is_empty());
                let mut latest = committed.clone();
                latest["title"] = serde_json::json!("Latest");
                let expected = card_at(view.bot_rows(cx), index, "refresh-card").unwrap().1;
                view.bot_patch_card(
                    index,
                    "refresh-card",
                    view.submission_generation,
                    expected,
                    latest,
                    cx,
                )
                .unwrap();
                assert!(!view.bot_ui.card_versions.is_empty());
            })
            .unwrap();
        cx.update(|cx| crate::card_saves::wait_for_saves_for_test(cx));
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert_eq!(
                    card_at(view.bot_rows(cx), index, "refresh-card").unwrap().1["title"],
                    "Latest"
                );
                assert!(view.bot_ui.card_versions.is_empty());
            })
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &locked(&store).unwrap().load(session).unwrap().rows[index].text
            )
            .unwrap()["title"],
            "Latest"
        );
    }
    cx.update(|cx| crate::card_saves::finish_for_test(cx));
}

#[test]
fn card_save_completion_keeps_replacements_and_reconciles_new_submissions() {
    let cx = &mut vorkui::TestAppContext::new();
    let first = card_fixture(cx);
    let second = card_fixture(cx);
    let guard1 = locked(&first.1).unwrap();
    let guard2 = locked(&second.1).unwrap();
    for (fixture, replacement) in [(&first, true), (&second, false)] {
        let (window, _, _, index, card) = fixture;
        window
            .update(cx, |view, _, cx| {
                let mut next = card.clone();
                next["title"] = serde_json::json!("New");
                view.bot_patch_card(
                    *index,
                    "refresh-card",
                    view.submission_generation,
                    card.clone(),
                    next,
                    cx,
                )
                .unwrap();
                if replacement {
                    let mut row = view.bot_rows(cx)[*index].clone();
                    let mut new_card = card.clone();
                    new_card["id"] = serde_json::json!("replacement");
                    row.text = new_card.to_string();
                    view.transcript
                        .update(cx, |t, cx| t.patch(*index, vec![row], cx));
                } else {
                    view.submission_generation += 1;
                }
            })
            .unwrap();
    }
    drop(guard1);
    drop(guard2);
    cx.update(|cx| crate::card_saves::finish_for_test(cx));
    cx.run_until_parked();
    for (fixture, replacement) in [(&first, true), (&second, false)] {
        let (window, store, id, index, _) = fixture;
        window
            .update(cx, |view, _, cx| {
                let visible: serde_json::Value =
                    serde_json::from_str(&view.bot_rows(cx)[*index].text).unwrap();
                assert_eq!(visible["title"], if replacement { "Old" } else { "New" });
                assert_eq!(
                    visible["id"],
                    if replacement {
                        "replacement"
                    } else {
                        "refresh-card"
                    }
                );
            })
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(
                &locked(store).unwrap().load(*id).unwrap().rows[*index].text
            )
            .unwrap()["title"],
            "New"
        );
    }
}

#[test]
fn delayed_pr_reply_is_rejected_at_the_owning_card_before_admission() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, store, id, index, card) = card_fixture(cx);
    let mut newer = card.clone();
    newer["title"] = serde_json::json!("Newer");
    let row = locked(&store)
        .unwrap()
        .refresh_bot_card(id, &card, &newer)
        .unwrap()
        .unwrap();
    window
        .update(cx, |view, _, cx| {
            view.transcript
                .update(cx, |t, cx| t.patch(index, vec![row], cx));
            let mut delayed = card.clone();
            delayed["title"] = serde_json::json!("Delayed");
            view.bot_patch_card(
                index,
                "refresh-card",
                view.submission_generation,
                card,
                delayed,
                cx,
            )
            .unwrap();
            assert!(view.bot_ui.card_versions.is_empty());
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&view.bot_rows(cx)[index].text).unwrap(),
                newer
            );
        })
        .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(
            &locked(&store).unwrap().load(id).unwrap().rows[index].text
        )
        .unwrap(),
        newer
    );
}

#[test]
fn card_refresh_from_an_older_submission_is_rejected_before_store_admission() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, store, _, index, card) = card_fixture(cx);
    let guard = locked(&store).unwrap();
    window
        .update(cx, |view, _, cx| {
            let generation = view.submission_generation;
            view.submission_generation += 1;
            let mut delayed = card.clone();
            delayed["title"] = serde_json::json!("Delayed");
            view.bot_patch_card(index, "refresh-card", generation, card.clone(), delayed, cx)
                .unwrap();
            assert!(view.bot_ui.card_versions.is_empty());
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&view.bot_rows(cx)[index].text).unwrap(),
                card
            );
        })
        .unwrap();
    drop(guard);
}

impl Conversation {
    pub(crate) fn test_live_controls(&mut self) -> std::sync::mpsc::Receiver<Control> {
        let (controls, receive) = std::sync::mpsc::channel();
        self.set_running_for_test(true);
        self.turn.connect_for_test(controls);
        self.turn.set_ready(true);
        receive
    }

    pub(crate) fn test_peer_result(&mut self, id: String, result: Result<(), String>) {
        self.apply_peer_receipt(false, Some(&(id, result)));
    }
}

#[test]
fn direct_peer_cannot_expand_the_senders_access_or_wait_for_an_idle_slot() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            view.settings.access = AccessMode::FullAccess;
            let controls = view.test_live_controls();
            let (reply, _) = async_channel::bounded(1);
            let denied =
                view.send_peer_prompt("Provide context".into(), 1, AccessMode::Auto, reply, cx);
            assert!(denied.unwrap_err().contains("broader access"));
            assert!(controls.try_recv().is_err());

            view.turn.set_ready(false);
            let (reply, _) = async_channel::bounded(1);
            let refused = view.send_peer_prompt(
                "Provide context".into(),
                1,
                AccessMode::FullAccess,
                reply,
                cx,
            );
            assert!(refused.unwrap_err().contains("Waiting for the agent"));
            view.turn.set_ready(true);
            assert!(
                controls.try_recv().is_err(),
                "an earlier refusal cannot run later"
            );

            let (reply, receipt) = async_channel::bounded(1);
            view.send_peer_prompt(
                "A fresh message".into(),
                3,
                AccessMode::FullAccess,
                reply,
                cx,
            )
            .unwrap();
            let sent = controls.try_recv().unwrap();
            assert!(view.live_input_available(Kind::Codex, cx).is_err());
            receipt.close();
            assert!(view.live_input_available(Kind::Codex, cx).is_ok());
            view.test_peer_result(sent.id, Ok(()));
            assert!(
                controls.try_recv().is_err(),
                "a late acknowledgement cannot resend the message"
            );
            let (reply, _receipt) = async_channel::bounded(1);
            view.send_peer_prompt("A nearer Bot".into(), 1, AccessMode::FullAccess, reply, cx)
                .unwrap();
            let Decision::Send(message) = controls.try_recv().unwrap().decision else {
                panic!("Expected a live Bot message")
            };
            assert_eq!(message.peer_hop, 1);
        })
        .unwrap();
}
