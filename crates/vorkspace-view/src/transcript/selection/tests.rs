use super::*;
#[test]
fn prepending_history_preserves_the_selected_text() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        let row = |text: &str| Row {
            role: "assistant".into(),
            text: text.into(),
            first: true,
            sent_at: None,
        };
        view.install_prepared_history(PreparedHistory::new(vec![row("First answer")]), cx);
        let key = view
            .rows
            .iter()
            .find(|row| matches!(row.body, Body::Markdown(_)))
            .unwrap()
            .key;
        {
            let mut state = view.selection.0.borrow_mut();
            state.response = 0;
            state.anchor = Some(Position { row: key, byte: 0 });
            state.head = Some(Position { row: key, byte: 5 });
        }
        view.replace_rebased_history(
            PreparedHistory::new(vec![row("Older"), row("First answer")]),
            1,
            cx,
        );
        assert_eq!(view.selected_text().as_deref(), Some("First"));
    });
}
#[test]
fn authoritative_snapshots_replace_rows_and_keep_valid_selection_and_reading_anchor() {
    let cx = &mut vorkui::TestAppContext::new();
    for bot in [false, true] {
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            if bot {
                view.bot_mode("visor", 0xffffff, "Bot");
            }
            let mut rows: Vec<_> = ["First answer", "Second answer", "Last answer"]
                .into_iter()
                .map(|text| Row {
                    role: "assistant".into(),
                    text: text.into(),
                    first: true,
                    sent_at: None,
                })
                .collect();
            view.install_rows(rows.clone(), cx);
            assert_eq!(view.source_rows(), rows);
            rows[1].text = "Changed second answer".into();
            view.install_rows(rows.clone(), cx);
            assert_eq!(view.source_rows(), rows);

            let item_ix = view
                .rows
                .iter()
                .position(|row| matches!(row.body, Body::Markdown(_)))
                .unwrap();
            let key = view.rows[item_ix].key;
            view.list.pause_following_tail();
            view.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(7.),
            });
            let select = |view: &mut TranscriptView, key| {
                let mut selection = view.selection.0.borrow_mut();
                selection.response = 0;
                selection.anchor = Some(Position { row: key, byte: 0 });
                selection.head = Some(Position { row: key, byte: 5 });
            };
            select(view, key);
            view.install_rows(rows[..1].to_vec(), cx);
            assert_eq!(view.source_rows(), &rows[..1]);
            assert_eq!(view.selected_text().as_deref(), Some("First"));
            assert!(view.rows.iter().all(|row| row.key.0 == 0));
            assert!(
                view.motions.is_empty(),
                "removed rows do not linger for an exit animation"
            );
            let restored = view.list.logical_scroll_top();
            assert_eq!(view.rows[restored.item_ix].key, key);
            assert_eq!(restored.offset_in_item, px(7.));
            assert!(!view.list.is_following_tail());
            view.patch(1, rows[1..].to_vec(), cx);
            view.install_rows(
                vec![Row {
                    text: "Rewritten answer".into(),
                    ..rows[0].clone()
                }],
                cx,
            );
            let rewritten = view
                .rows
                .iter()
                .find(|row| {
                    matches!(&row.body, Body::Markdown(markdown)
                    if crate::markdown::selection_text(markdown) == "Rewritten answer")
                })
                .expect("a shorter changed tail resets the reused Markdown parser")
                .key;
            assert!(
                view.selected_text().is_none(),
                "selection in rewritten text is stale"
            );
            assert_eq!(view.source.len(), 1);
            assert!(view.motions.is_empty());
            select(view, rewritten);
            assert_eq!(view.selected_text().as_deref(), Some("Rewri"));
            view.install_rows(Vec::new(), cx);
            assert!(view.selected_text().is_none());
            assert!(!view.selection.active());
            assert!(view.source.is_empty() && view.rows.is_empty() && view.messages.is_empty());
            assert_eq!(view.source_bytes, 0);
            assert_eq!(view.list.item_count(), 1);
            assert_eq!(view.list.logical_scroll_top().item_ix, 0);
        });
    }
}

struct ReaderFixture {
    transcript: vorkui::Entity<TranscriptView>,
    show: bool,
}
impl Render for ReaderFixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .when(self.show, |d| d.child(self.transcript.clone()))
    }
}

#[test]
fn resizing_a_long_paragraph_keeps_the_reading_glyph_at_the_same_height() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(
            vorkui::WindowOptions {
                window_bounds: Some(vorkui::WindowBounds::Windowed(Bounds::new(
                    vorkui::point(px(0.), px(0.)),
                    size(px(900.), px(600.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                let transcript = cx.new_entity(|_| TranscriptView::new());
                cx.new_entity(|_| ReaderFixture {
                    transcript,
                    show: true,
                })
            },
        )
        .unwrap()
    });
    vorkui::VisualTestContext::from_window(window.into(), cx).activate_accessibility();
    let view = window
        .update(cx, |fixture, _, _| fixture.transcript.clone())
        .unwrap();
    view.update(cx, |view, cx| {
        let text = (0..1500)
            .map(|i| format!("word{i} café "))
            .collect::<String>();
        view.patch(
            0,
            vec![Row {
                role: "assistant".into(),
                text,
                first: true,
                sent_at: None,
            }],
            cx,
        );
        view.motions.clear();
        view.rebuild(0, cx);
        view.list.pause_following_tail();
        let item_ix = view
            .rows
            .iter()
            .position(|row| matches!(row.body, Body::Markdown(_)))
            .unwrap();
        view.list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: px(400.),
        });
        cx.notify();
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    let anchor = view.read_with(cx, |view, _| {
        view.selection
            .0
            .borrow()
            .reader
            .clone()
            .expect("a painted reading glyph")
    });
    for (width, hidden) in [
        (500., false),
        (650., false),
        (420., false),
        (880., true),
        (500., false),
    ] {
        if hidden {
            view.update(cx, |view, cx| view.visible(false, cx));
            window
                .update(cx, |fixture, _, cx| {
                    fixture.show = false;
                    cx.notify();
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
        }
        cx.simulate_window_resize(window.into(), size(px(width), px(600.)));
        if hidden {
            view.update(cx, |view, cx| view.visible(true, cx));
            window
                .update(cx, |fixture, _, cx| {
                    fixture.show = true;
                    cx.notify();
                })
                .unwrap();
            cx.refresh().unwrap();
        }
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| {
                assert!(
                    window
                        .debug_a11y_tree_json()
                        .is_some_and(|tree| tree.contains("word150 café")),
                    "the final transcript remains exposed to assistive tools after reflow"
                );
            })
            .unwrap();
        view.read_with(cx, |view, _| {
            let state = view.selection.0.borrow();
            let new_y = anchor_y(&state, &anchor).unwrap() - view.viewport.top();
            assert!(
                (new_y - anchor.top).abs() <= px(1.),
                "reading glyph moved from {:?} to {new_y:?} at width {width}",
                anchor.top
            );
            assert_eq!(
                state.reader.as_ref().unwrap().position,
                anchor.position,
                "a divider drag retains one glyph"
            );
        });
    }
    window
        .update(cx, |_, window, cx| {
            window.dispatch_event(
                vorkui::PlatformInput::ScrollWheel(vorkui::ScrollWheelEvent {
                    position: vorkui::point(px(250.), px(180.)),
                    delta: vorkui::ScrollDelta::Pixels(vorkui::point(px(0.), px(-160.))),
                    ..Default::default()
                }),
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    let new_reader = view.read_with(cx, |view, _| view.selection.0.borrow().reader.clone());
    assert!(
        new_reader
            .as_ref()
            .is_none_or(|a| a.position != anchor.position),
        "manual scroll supersedes the old bookmark"
    );
}

#[test]
fn table_selection_uses_display_bytes_across_styles_and_empty_cells() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| TranscriptView::new())
        })
        .unwrap()
    });
    window.update(cx, |view, _, cx| {
        view.patch(0, vec![Row {
            role: "assistant".into(),
            text: "| Name | Test | Count |\n|---|---|---|\n| **café** | | 7 |\n| 東京 | `build` | [last](https://example.com) |".into(),
            first: true,
            sent_at: None,
        }], cx);
    }).unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| {
            let expected = "Name\tTest\tCount\ncafé\t\t7\n東京\tbuild\tlast";
            let state = view.selection.0.borrow();
            let cells = state
                .layouts
                .values()
                .filter(|f| f.row_text.as_str() == expected);
            for value in ["Name", "café", "7", "東京", "build", "last"] {
                let cell = cells
                    .clone()
                    .find(|f| f.text.as_str() == value)
                    .unwrap_or_else(|| panic!("missing cell {value}"));
                assert_eq!(cell.offset, expected.find(value).unwrap(), "{value}");
            }
        })
        .unwrap();
}

#[test]
fn resizing_a_transcript_keeps_the_selected_text_identity() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| TranscriptView::new())
        })
        .unwrap()
    });
    window
        .update(cx, |view, _, cx| {
            view.patch(
                0,
                vec![Row {
                    role: "assistant".into(),
                    text: "Keep café selected while this paragraph wraps at another width.".into(),
                    first: true,
                    sent_at: None,
                }],
                cx,
            );
        })
        .unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            let key = view
                .rows
                .iter()
                .find(|row| matches!(&row.body, Body::Markdown(_)))
                .unwrap()
                .key;
            let mut state = view.selection.0.borrow_mut();
            state.response = 0;
            state.anchor = Some(Position { row: key, byte: 5 });
            state.head = Some(Position { row: key, byte: 10 });
            drop(state);
            assert_eq!(view.selected_text().as_deref(), Some("café"));
            cx.notify();
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_window_resize(window.into(), vorkui::size(px(300.), px(450.)));
    cx.run_until_parked();
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.selected_text().as_deref(), Some("café"))
        })
        .unwrap();
}

#[test]
fn rendered_selection_crosses_markdown_and_code_without_chrome_or_other_responses() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx,|view,cx|{
            view.patch(0,vec![Row{role:"assistant".into(),text:"Hello **café**.\n\n```rs\nlet x = 1;\n```\n\nTail".into(),first:true,sent_at:None},Row{role:"user".into(),text:"Next".into(),first:true,sent_at:None},Row{role:"assistant".into(),text:"Other response".into(),first:true,sent_at:None}],cx);
            let first=view.rows.iter().find(|row|matches!(&row.body,Body::Markdown(md) if crate::markdown::selection_text(md)=="Hello café.")).unwrap().key;
            let code=view.rows.iter().find(|row|matches!(&row.body,Body::Markdown(md) if matches!(md.part,Part::Code{..}))).unwrap().key;
            {let mut selection=view.selection.0.borrow_mut();selection.response=0;selection.quote=true;selection.anchor=Some(Position{row:first,byte:6});selection.head=Some(Position{row:code,byte:10});}
            assert_eq!(view.selected_text().as_deref(),Some("café.\nlet x = 1;"));
            {let mut selection=view.selection.0.borrow_mut();let anchor=selection.anchor;selection.anchor=selection.head;selection.head=anchor;}
            assert_eq!(view.selected_text().as_deref(),Some("café.\nlet x = 1;"));
            view.selection.clear();assert!(view.selected_text().is_none());
        });
}
#[test]
fn selection_ranges_are_direction_independent_and_response_scoped() {
    let selection = Selection::default();
    {
        let mut state = selection.0.borrow_mut();
        state.response = 5;
        state.anchor = Some(Position {
            row: (5, 2),
            byte: 8,
        });
        state.head = Some(Position {
            row: (5, 0),
            byte: 3,
        });
    }
    assert_eq!(selection.range((5, 0), 5, 0, 10), 3..10);
    assert_eq!(selection.range((5, 1), 5, 0, 20), 0..20);
    assert_eq!(selection.range((5, 2), 5, 4, 20), 0..4);
    assert_eq!(selection.range((5, 1), 6, 0, 20), 0..0);
}
#[test]
fn unicode_anchors_do_not_split_composed_graphemes() {
    assert_eq!(snap("e\u{301}🙂", 2), 0);
    assert_eq!(snap("e\u{301}🙂", 4), 3);
    assert_eq!(word("hello café", 7), 6..11);
}

#[test]
fn hover_cursor_links_and_text_in_sessions_and_bots() {
    let cx = &mut vorkui::TestAppContext::new();
    use vorkui::{CursorStyle, VisualTestContext};
    cx.update(|cx| cx.set_reduce_motion(true));
    for bot in [false, true] {
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|_| {
                    let mut view = TranscriptView::new();
                    if bot {
                        view.bot_mode("visor", 0xffffff, "Bot");
                    }
                    view
                })
            })
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![Row {
                        role: "assistant".into(),
                        text: "Plain [Website](https://example.invalid) `src/main.rs`".into(),
                        first: true,
                        sent_at: None,
                    }],
                    cx,
                );
                view.motions.clear();
                view.rebuild(0, cx);
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.update(|w, _| w.activate_window());
        visual.run_until_parked();
        for width in [900., 320., 900.] {
            visual.simulate_resize(size(px(width), px(600.)));
            visual.run_until_parked();
            let points = window
                .update(visual, |view, _, _| {
                    let state = view.selection.0.borrow();
                    ["Plain", "Website", "src/main.rs"].map(|text| {
                        let fragment = state
                            .layouts
                            .values()
                            .find(|f| f.text.trim_end() == text)
                            .expect(text);
                        fragment.layout.bounds().center()
                    })
                })
                .unwrap();
            for (position, expected) in [
                (points[0], CursorStyle::IBeam),
                (points[1], CursorStyle::PointingHand),
                (points[2], CursorStyle::PointingHand),
                (points[0], CursorStyle::IBeam),
                (vorkui::point(px(width - 1.), px(599.)), CursorStyle::Arrow),
            ] {
                visual.simulate_mouse_move(position, None, Default::default());
                visual.run_until_parked();
                assert_eq!(
                    visual.cursor_style(),
                    expected,
                    "Bot={bot}, width={width}, position={position:?}"
                );
                visual.refresh().unwrap();
                assert_eq!(visual.cursor_style(), expected, "stationary repaint");
            }
        }
    }
}
