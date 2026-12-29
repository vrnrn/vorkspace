use crate::shell::tests::window as fixture;
use vorkspace_core::transcript::Row;
use vorkui::{TestAppContext, VisualTestContext};

fn row(role: &str, text: String) -> Row {
    Row {
        role: role.into(),
        text,
        first: true,
        sent_at: None,
    }
}

#[test]
fn find_refreshes_when_a_message_changes_without_adding_rows() {
    let cx = &mut TestAppContext::new();
    let (window, _, id) = fixture(cx);
    let chat = window
        .update(cx, |shell, _, cx| {
            shell.seed_chat_for_test(
                id,
                &[
                    row("user", "Found the file?".into()),
                    row("assistant", "found here".into()),
                    row("user", "Check this".into()),
                    row("assistant", "found".into()),
                ],
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, w, cx| {
            chat.update(cx, |chat, cx| {
                chat.open_find(w, cx);
                let input = chat.find.as_ref().unwrap().input.clone();
                input.update(cx, |i, cx| i.set_text("found".into(), cx));
                chat.find_matches(0, cx);
            })
        })
        .unwrap();
    let settle = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(super::PAUSE);
        cx.run_until_parked();
    };
    settle(cx);
    chat.update(cx, |chat, cx| {
        assert_eq!(chat.find.as_ref().unwrap().hits, [3, 1, 0]);
        chat.transcript.update(cx, |view, cx| {
            view.patch(3, vec![row("assistant", "other".into())], cx)
        });
        chat.step_find(1, cx);
    });
    settle(cx);
    chat.update(cx, |chat, cx| {
        let find = chat.find.as_ref().unwrap();
        assert_eq!(find.hits, [1, 0]);
        assert_eq!(find.index, 0, "do not skip the next surviving match");
        chat.transcript.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Check this".into()),
                    row("assistant", "other".into()),
                    row("user", "What else?".into()),
                    row("assistant", "nothing".into()),
                ],
                cx,
            )
        });
        chat.step_find(1, cx);
    });
    settle(cx);
    chat.update(cx, |chat, cx| {
        let find = chat.find.as_ref().unwrap();
        assert!(matches!(find.results, super::Results::Ready));
        assert!(find.hits.is_empty());
        assert!(chat.transcript.read(cx).search_match_row().is_none());
    });
}

#[test]
fn find_steps_back_through_a_whole_chat_and_returns_to_the_composer() {
    let cx = &mut TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    bind_find(cx);
    let (window, _, id) = fixture(cx);
    // 25 turns: only the last ten are loaded.
    let mut rows = Vec::new();
    for turn in 0..25 {
        rows.push(row("user", format!("Question {turn}")));
        let word = if [2, 20, 24].contains(&turn) {
            "Harbour"
        } else {
            "Answer"
        };
        rows.push(row("assistant", format!("{word} {turn}")));
    }
    let chat = window
        .update(cx, |shell, _, cx| shell.seed_chat_for_test(id, &rows, cx))
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let settle = |visual: &mut VisualTestContext| {
        for _ in 0..12 {
            visual
                .background_executor()
                .advance_clock(std::time::Duration::from_millis(100));
            visual.run_until_parked();
        }
    };
    let shown = |visual: &mut VisualTestContext| {
        chat.update(visual, |chat, cx| {
            let find = chat.find.as_ref().unwrap();
            let view = chat.transcript.read(cx);
            let origin = view.storage_origin().unwrap_or(0);
            let at = view
                .search_match_row()
                .map(|at| view.source_rows()[at].text.clone());
            (find.index, find.hits.len(), origin, at)
        })
    };
    settle(visual);
    visual.simulate_keystrokes("cmd-f");
    settle(visual);
    assert!(visual.debug_bounds("chat-find").is_some());
    visual.simulate_input("harbour");
    settle(visual);
    assert_eq!(shown(visual), (0, 3, 30, Some("Harbour 24".into())));
    visual.simulate_keystrokes("enter");
    settle(visual);
    assert_eq!(shown(visual), (1, 3, 30, Some("Harbour 20".into())));
    visual.simulate_keystrokes("cmd-g");
    settle(visual);
    let (index, _, origin, at) = shown(visual);
    assert_eq!((index, at), (2, Some("Harbour 2".into())));
    assert!(origin <= 5, "earlier turns load to reach it: {origin}");
    visual.simulate_keystrokes("cmd-shift-g");
    settle(visual);
    assert_eq!(shown(visual).3, Some("Harbour 20".into()));
    // A longer query keeps the place while it still matches.
    visual.simulate_input(" 2");
    settle(visual);
    assert_eq!(shown(visual).3, Some("Harbour 20".into()));
    visual.simulate_input("zz");
    settle(visual);
    assert_eq!((shown(visual).1, shown(visual).3), (0, None));

    visual.simulate_keystrokes("escape");
    settle(visual);
    assert!(visual.debug_bounds("chat-find").is_none());
    window
        .update(visual, |_, window, cx| {
            use vorkui::Focusable;
            let input = chat.read(cx).input.clone();
            assert!(input.focus_handle(cx).is_focused(window));
            assert_eq!(
                input.read(cx).content,
                "",
                "the query never reached the composer"
            );
        })
        .unwrap();
}

fn bind_find(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::input::bind(cx);
        crate::shell::bind_keys(cx);
        crate::file_tools::file_viewer::bind(cx);
    });
}

#[test]
fn escape_after_refocusing_a_chat_closes_find_before_stopping_work() {
    let cx = &mut TestAppContext::new();
    bind_find(cx);
    let (window, _, id) = fixture(cx);
    let chat = window
        .update(cx, |shell, w, cx| {
            let chat = shell.seed_chat_for_test(id, &[row("user", "Check this".into())], cx);
            chat.update(cx, |chat, cx| {
                chat.set_running_for_test(true);
                chat.open_find(w, cx);
            });
            chat
        })
        .unwrap();
    cx.run_until_parked();
    // Switching back to this pane puts focus on the composer.
    window
        .update(cx, |shell, w, cx| shell.focus_active(w, cx))
        .unwrap();
    let v = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(v.debug_bounds("chat-find").is_some());
    v.simulate_keystrokes("escape");
    v.run_until_parked();
    v.update(|_, cx| {
        assert!(chat.read(cx).responding(), "Escape stopped the active turn");
        assert!(!chat.read(cx).finding());
    });
    v.simulate_keystrokes("escape");
    v.run_until_parked();
    v.update(|_, cx| assert!(chat.read(cx).is_stopping()));
}

#[test]
fn find_before_the_first_message_keeps_search_text_out_of_the_draft() {
    use vorkui::Focusable;
    for bot in [false, true] {
        let cx = &mut TestAppContext::new();
        bind_find(cx);
        let (window, _, id) = fixture(cx);
        if bot {
            window
                .update(cx, |shell, w, cx| {
                    shell.bot_manager().update(cx, |bots, cx| {
                        bots.create_named(w, cx);
                        bots.dismiss_settings(w, cx);
                    });
                })
                .unwrap();
        }
        cx.run_until_parked();
        let chat = window
            .update(cx, |shell, w, cx| {
                let chat = if bot {
                    shell.bot_manager().read(cx).chat().unwrap()
                } else {
                    shell.bot_session_entity(id).unwrap()
                };
                assert!(!chat.read(cx).summary.has_messages);
                w.focus(&chat.read(cx).input.focus_handle(cx), cx);
                chat
            })
            .unwrap();
        let v = &mut VisualTestContext::from_window(window.into(), cx);
        v.simulate_input("Unsent");
        v.simulate_keystrokes("cmd-f");
        v.run_until_parked();
        assert!(v.debug_bounds("chat-find").is_some(), "Bot chat: {bot}");
        v.simulate_input("recovery");
        v.simulate_keystrokes("enter escape");
        v.run_until_parked();
        v.update(|w, cx| {
            let view = chat.read(cx);
            assert!(view.find.is_none());
            assert_eq!(view.input.read(cx).content, "Unsent");
            assert!(view.input.focus_handle(cx).is_focused(w));
            assert!(!view.turn_in_flight());
        });
    }
}

#[test]
fn find_in_a_bot_chat_leaves_the_draft_untouched() {
    use vorkui::Focusable;
    let cx = &mut TestAppContext::new();
    bind_find(cx);
    let (window, _, _) = fixture(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(w, cx);
                bots.dismiss_settings(w, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let chat = window
        .update(cx, |shell, w, cx| {
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            chat.update(cx, |view, cx| {
                view.summary.has_messages = true;
                view.transcript.update(cx, |t, cx| {
                    t.patch(
                        0,
                        vec![
                            row("user", "Check the release".into()),
                            row("assistant", "The release passes".into()),
                        ],
                        cx,
                    )
                });
                view.input
                    .update(cx, |input, cx| input.set_text("Keep this".into(), cx));
                w.focus(&view.input.focus_handle(cx), cx);
                cx.notify();
            });
            chat
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_keystrokes("cmd-f");
    visual.run_until_parked();
    assert!(visual.debug_bounds("chat-find").is_some());
    visual.simulate_input("release");
    visual.run_until_parked();
    visual.advance_clock(super::PAUSE);
    visual.run_until_parked();
    chat.update(visual, |chat, _| {
        assert_eq!(chat.find.as_ref().unwrap().hits, [1, 0])
    });
    visual.simulate_keystrokes("cmd-g");
    visual.run_until_parked();
    chat.update(visual, |chat, _| {
        assert_eq!(chat.find.as_ref().unwrap().index, 1)
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert!(visual.debug_bounds("chat-find").is_none());
    visual.update(|w, cx| {
        let input = &chat.read(cx).input;
        assert_eq!(input.read(cx).content, "Keep this");
        assert!(input.focus_handle(cx).is_focused(w));
    });
}
