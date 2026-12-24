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

// Compare the actual presentation, including nested phases and work rails,
// against the session projection. Bot identity is its only additional row.
fn projection(view: &TranscriptView) -> Vec<(usize, String, bool, bool, Option<usize>)> {
    view.rows
        .iter()
        .filter_map(|row| {
            let body = match &row.body {
                Body::BotHeader { .. } => return None,
                Body::Plain(text) => text.to_string(),
                Body::Markdown(md) => markdown::row_text(md),
                Body::Tool { call, group, tail } => format!("{call:?}/{group:?}/{tail}"),
                Body::Phase {
                    title,
                    group,
                    active,
                    icon,
                } => format!("{title}/{group}/{active}/{icon}"),
                Body::WorkLine { turn, expandable } => format!("work/{turn}/{expandable}"),
                Body::Reasoning => "reasoning".into(),
                Body::Actions { turn, complete } => format!("actions/{turn}/{complete}"),
                _ => panic!("unexpected row in work projection"),
            };
            Some((row.key.0, body, row.work, row.work_tail, row.phase_group()))
        })
        .collect()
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
                    .filter(|r| matches!(r.body, Body::Tool { .. }))
                    .count(),
                2
            );
            assert!(view.rows.iter().any(|r| matches!(r.body, Body::Reasoning)));
            assert!(view.rows.iter().any(|r| matches!(
                r.body,
                Body::Phase {
                    group: 2,
                    active: true,
                    ..
                }
            )));
            view.toggle_phase(2, false, cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, cx| {
            assert!(!view.rows.iter().any(|r| r.in_phase()));
            view.toggle_phase(2, true, cx);
            view.patch(5, vec![row("assistant", "")], cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, _| {
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool { .. }))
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
                !view
                    .rows
                    .iter()
                    .any(|r| matches!(r.body, Body::Tool { .. }))
            );
            view.work_folds.insert(1, true);
            view.rebuild(1, cx);
        });
        TranscriptView::settle_animation_frames(view, cx);
        view.update(cx, |view, cx| {
            assert!(view.rows.iter().any(|r| r.key.0 == 1 && r.work));
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Tool { .. }))
                    .count(),
                2
            );
            assert!(
                view.rows
                    .iter()
                    .any(|r| matches!(r.body, Body::Reasoning) && r.in_phase())
            );
            view.streaming(false, cx);
            assert_eq!(view.work_folds.get(&1), Some(&true));
            assert_eq!(view.phases.get(&2), Some(&true));
            assert!(
                !view.list.is_following_tail(),
                "incoming patches honor a disclosure's reading position"
            );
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
        assert!(view.rows.iter().any(|r| matches!(r.body, Body::WorkLine { expandable: true, .. })));
        assert!(!view.rows.iter().any(|r| matches!(r.body, Body::Tool { .. })));
        assert_eq!(view.turns[&1].model, "GPT-6-Luna");
        view.work_folds.insert(1, true);
        view.phases.insert(2, true);
        view.expanded.insert(3);
        view.rebuild(1, cx);
        assert!(view.rows.iter().any(|r| r.key.0 == 3 && matches!(&r.body, Body::Markdown(md) if markdown::row_text(md) == "Compare the paths")));
        view.expanded.remove(&3);
        view.rebuild(3, cx);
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
                    .filter(|r| matches!(r.body, Body::Tool { .. }))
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

#[test]
fn snapshot_patches_replace_changed_rows_and_remove_a_stale_tail() {
    let cx = &mut vorkui::TestAppContext::new();
    let row = |role: &str, text: &str| vorkspace_core::transcript::Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    };
    let original = row("user", "Original message");
    for bot in [false, true] {
        let view = cx.new_entity(|_| crate::transcript::TranscriptView::new());
        view.update(cx, |view, cx| {
            if bot {
                view.bot_mode("visor", 0xffffff, "Bot");
            }
            for rows in [
                vec![original.clone(), row("assistant", "First answer")],
                vec![original.clone(), row("assistant", "Changed answer")],
                vec![original.clone()],
                Vec::new(),
            ] {
                view.install_rows(rows.clone(), cx);
                assert_eq!(view.source_rows(), rows);
            }
        });
    }
}
