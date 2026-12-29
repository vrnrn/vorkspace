use super::*;

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: Some(1_000),
    }
}

fn tool(id: &str) -> Row {
    row(
        "tool",
        &serde_json::to_string(&ToolCall::new(id, "Read")).unwrap(),
    )
}

// Compare the actual presentation, including every step of the work,
// against the session projection. Bot identity is its only additional row.
fn projection(view: &TranscriptView) -> Vec<(usize, String, bool)> {
    view.rows
        .iter()
        .filter_map(|row| {
            let body = match &row.body {
                Body::BotHeader { .. } => return None,
                Body::Plain(text) => text.to_string(),
                Body::Markdown(md) => markdown::row_text(md),
                Body::Tool(call) => format!("{call:?}"),
                Body::WorkLine { turn, expandable } => format!("work/{turn}/{expandable}"),
                Body::Actions { turn, complete } => format!("actions/{turn}/{complete}"),
                _ => panic!("unexpected row in work projection"),
            };
            Some((row.key.0, body, row.work))
        })
        .collect()
}

#[test]
fn missing_session_divider_has_no_own_receipt_or_actions() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    for bot in [false, true] {
        let transcript = cx.new_entity(|_| {
            let mut view = TranscriptView::new();
            if bot {
                view.bot_mode("squircle", 0xe86b5f, "Chief");
            }
            view
        });
        transcript.update(cx, |view, cx| {
            let divider = row("session-boundary", "Previous session ended");
            view.install_rows(vec![divider.clone()], cx);
            assert_eq!(view.rows.len(), 1);
            let mut rows = vec![row("user", "Question"), row("assistant", "Answer")];
            view.install_rows(rows.clone(), cx);
            view.patch(2, vec![divider.clone()], cx);
            rows.push(divider);
            for reload in [false, true] {
                if reload {
                    view.install_rows(rows.clone(), cx);
                }
                assert_eq!(view.rows.iter().filter(|r| r.key.0 == 2).count(), 1);
                let end = &view.rows[view.rows.len() - 2..];
                assert!(matches!(
                    end[0].body,
                    Body::Actions {
                        turn: 1,
                        complete: true
                    }
                ));
                assert!(matches!(end[1].body, Body::Plain(_)));
                assert_eq!(&view.source_rows()[..view.response_end(1)], &rows[..2]);
            }
        });
    }
}

#[test]
fn bot_work_matches_sessions_while_streaming_settled_and_reloaded() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let session = cx.new_entity(|_| TranscriptView::new());
    let bot = cx.new_entity(|_| {
        let mut view = TranscriptView::new();
        view.bot_mode("squircle", 0xe86b5f, "BotCat");
        view
    });
    for view in [&session, &bot] {
        view.update(cx, |view, cx| {
            view.model = "GPT-6-Luna".into();
            view.streaming(true, cx);
            view.patch(
                0,
                vec![
                    row("user", "Check this"),
                    row("assistant", "Checking the files."),
                ],
                cx,
            );
            view.patch(
                2,
                vec![
                    tool("read-a"),
                    row("reasoning", "Compare the paths"),
                    tool("read-b"),
                ],
                cx,
            );
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, cx| {
            assert!(
                view.rows
                    .iter()
                    .any(|r| r.key.0 == 1 && matches!(r.body, Body::Markdown(_)))
            );
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool(_)))
                    .count(),
                2
            );
            assert!(
                view.rows.iter().any(|r| r.key.0 == 3),
                "the thought is shown while it is written"
            );
            view.patch(5, vec![row("assistant", "")], cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, _| {
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool(_)))
                    .count(),
                2,
                "an empty answer must not hide the live work"
            );
        });
    }
    assert_eq!(
        bot.read_with(cx, |view, _| projection(view)),
        session.read_with(cx, |view, _| projection(view))
    );
    for view in [&session, &bot] {
        view.update(cx, |view, cx| {
            view.patch(5, vec![row("assistant", "Everything checks out.")], cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, cx| {
            assert!(view.streaming, "the receipt is available before completion");
            assert!(view.rows.iter().any(|r| matches!(
                r.body,
                Body::WorkLine {
                    turn: 1,
                    expandable: true
                }
            )));
            assert!(
                view.rows
                    .iter()
                    .any(|r| matches!(&r.body, Body::Markdown(markdown) if markdown::row_text(markdown) == "Everything checks out."))
            );
            assert!(
                view.rows.iter().any(|r| matches!(r.body, Body::Tool(_))),
                "the answer leaves the work open above it"
            );
            view.rebuild(1, cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, cx| {
            assert!(view.rows.iter().any(|r| r.key.0 == 1 && r.work));
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool(_)))
                    .count(),
                2
            );
            view.streaming(false, cx);
            assert!(!view.work_open(1, true), "a finished turn folds its work");
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.read_with(cx, |view, _| {
            assert!(view.rows.iter().all(|r| !matches!(r.body, Body::Tool(_))));
        });
    }
    assert_eq!(
        bot.read_with(cx, |view, _| projection(view)),
        session.read_with(cx, |view, _| projection(view))
    );
    let (source, turns) = bot.read_with(cx, |view, _| {
        (view.source_rows().to_vec(), view.turns.clone())
    });
    let reloaded = cx.new_entity(|cx| {
        let mut view = TranscriptView::new();
        view.bot_mode("squircle", 0xe86b5f, "BotCat");
        view.turns = turns;
        view.install_prepared_history(PreparedHistory::new(source.clone()), cx);
        assert_eq!(view.source_rows(), source);
        assert!(view.rows.iter().any(|r| matches!(
            r.body,
            Body::WorkLine {
                expandable: true,
                ..
            }
        )));
        assert_eq!(view.turns[&1].model, "GPT-6-Luna");
        assert!(
            view.rows.iter().all(|r| r.key.0 != 3),
            "reloaded work stays folded"
        );
        view
    });
    TranscriptView::settle_animation_frames(&reloaded, cx);
    assert_eq!(
        reloaded.read_with(cx, |view, _| projection(view)),
        bot.read_with(cx, |view, _| projection(view))
    );
}

#[test]
fn bot_inline_disclosures_preserve_reaction_final_reply_and_saved_work() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let source = vec![
        row("user", "Write the report"),
        row("assistant", "<reaction>👍</reaction>"),
        row("assistant", "Checking the report."),
        tool("read"),
        row("assistant", "Written and checked."),
        row(
            "bot-card",
            r#"{"id":"report-card","type":"document","documentId":"report","title":"Report","kind":"html"}"#,
        ),
    ];
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xe86b5f, "BotCat");
        view.install_prepared_history(PreparedHistory::new(source.clone()), cx);
    });
    for open in [false, true, false] {
        view.update(cx, |view, cx| {
            view.work_folds.insert(1, open);
            view.rebuild(1, cx);
        });
        TranscriptView::settle_animation_frames(&view, cx);
        view.update(cx, |view, _| {
            assert!(
                view.rows.iter().any(|r| matches!(
                    r.body,
                    Body::WorkLine {
                        turn: 1,
                        expandable: true
                    }
                )),
                "leading reactions and saved references must not swallow the receipt"
            );
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool(_)))
                    .count(),
                usize::from(open), "the work is visible when its disclosure is open"
            );
            let answer = view
                .rows
                .iter()
                .position(|r| matches!(&r.body, Body::Markdown(markdown) if markdown::row_text(markdown) == "Written and checked."))
                .unwrap();
            let document = view
                .rows
                .iter()
                .position(|r| matches!(r.body, Body::BotCard(_)))
                .unwrap();
            assert!(answer < document);
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::BotCard(_)))
                    .count(),
                1
            );
            assert!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::BotCard(_)))
                    .all(|r| !r.work)
            );
            assert_eq!(view.reactions[&0].0, "👍");
            assert!(
                view.rows.iter().filter(|r| r.key.0 == 0).all(|r| !r.work),
                "the user's prompt stays outside the work trail"
            );
            assert_eq!(view.source_rows(), source);
        });
    }
}
