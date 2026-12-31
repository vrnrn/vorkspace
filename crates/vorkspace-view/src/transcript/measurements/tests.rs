use super::*;
use std::{cell::RefCell, rc::Rc, time::Duration};
use vorkui::{Entity, Render, TestAppContext, WindowBounds, WindowOptions, point};

type Probe = Box<dyn FnOnce(&mut TranscriptView, &mut Window, &mut Context<TranscriptView>)>;

struct Fixture {
    transcript: Entity<TranscriptView>,
    probe: Option<Probe>,
}
impl Render for Fixture {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let transcript = self.transcript.clone();
        let probe = self.probe.take();
        div()
            .relative()
            .size_full()
            .child(self.transcript.clone())
            .child(
                canvas(
                    move |_, window, cx| {
                        if let Some(probe) = probe {
                            transcript.update(cx, |view, cx| probe(view, window, cx));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

fn chat(cx: &mut TestAppContext) -> vorkui::WindowHandle<Fixture> {
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(900.), px(600.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                let transcript = cx.new_entity(|cx| {
                    let mut view = TranscriptView::new();
                    view.visible = false;
                    view.streaming = true;
                    view.patch(
                        0,
                        vec![row("user", "Question"), row("assistant", "A short answer.")],
                        cx,
                    );
                    view.visible = true;
                    view
                });
                cx.new_entity(|_| Fixture {
                    transcript,
                    probe: None,
                })
            },
        )
        .unwrap()
    });
    render(window, cx);
    render(window, cx);
    window
}

fn render(window: vorkui::WindowHandle<Fixture>, cx: &mut TestAppContext) {
    window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
}

// VorkUI layout must run in a real draw phase, rather than an update handler.
fn probe<R: 'static>(
    window: vorkui::WindowHandle<Fixture>,
    cx: &mut TestAppContext,
    inspect: impl FnOnce(&mut TranscriptView, &mut Window, &mut Context<TranscriptView>) -> R + 'static,
) -> R {
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    window
        .update(cx, |fixture, _, cx| {
            fixture.probe = Some(Box::new(move |view, window, cx| {
                *output.borrow_mut() = Some(inspect(view, window, cx));
            }));
            cx.notify();
        })
        .unwrap();
    render(window, cx);

    result.borrow_mut().take().expect("the layout probe ran")
}

fn answer(view: &TranscriptView) -> usize {
    view.rows
        .iter()
        .position(|row| matches!(row.body, Body::Markdown(_)))
        .unwrap()
}

#[test]
fn retained_row_measurements_skip_unchanged_layout_and_match_fresh_heights() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let ix = answer(view);
        let scroll = view.list.logical_scroll_top();
        view.begin_measurements(window);
        let before = view.measurements.fresh;
        let retained = view.measure_row_height(ix, window, cx);
        assert_eq!(view.measurements.fresh, before);
        view.measurements.clear();
        let fresh = view.measure_row_height(ix, window, cx);
        assert!((retained - fresh).abs() < px(0.01));
        assert_eq!(view.measurements.fresh, before + 1);
        assert_eq!(view.list.logical_scroll_top().item_ix, scroll.item_ix);
        assert_eq!(
            view.list.logical_scroll_top().offset_in_item,
            scroll.offset_in_item
        );
        view.begin_measurements(window);
        view.update_follow(window, cx);
    });
}

#[test]
fn retained_row_measurements_refresh_after_text_resize_and_font_changes() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    let short = probe(window, cx, |view, window, cx| {
        let short = view.measure_row_height(answer(view), window, cx);
        view.patch(
            1,
            vec![row("assistant", &"More words in the answer. ".repeat(40))],
            cx,
        );
        view.motions.clear();
        let ix = answer(view);
        view.begin_measurements(window);
        let before = view.measurements.fresh;
        let grown = view.measure_row_height(ix, window, cx);
        assert!(grown > short);
        assert_eq!(view.measurements.fresh, before + 1);
        short
    });
    let wide = probe(window, cx, |view, window, cx| {
        view.measure_row_height(answer(view), window, cx)
    });
    cx.simulate_window_resize(window.into(), size(px(400.), px(600.)));
    render(window, cx);
    render(window, cx);
    probe(window, cx, move |view, window, cx| {
        let ix = answer(view);
        let narrow = view.measure_row_height(ix, window, cx);
        assert!(narrow > wide);
        assert!(wide > short);
        window.set_rem_size(px(22.));
        view.begin_measurements(window);
        let before = view.measurements.fresh;
        let _ = view.measure_row_height(ix, window, cx);
        assert_eq!(view.measurements.fresh, before + 1);
    });
}

#[test]
fn growing_reply_preserves_unchanged_paragraph_heights() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let first = "First paragraph.";
        let second = "This paragraph keeps its text and layout.";
        let third = "A short ending.";
        let reply = format!("{first}\n\n{second}\n\n{third}");
        view.patch(1, vec![row("assistant", &reply)], cx);
        view.motions.clear();
        view.begin_measurements(window);
        let middle = answer(view) + 1;
        let end = middle + 1;
        let middle_height = view.measure_row_height(middle, window, cx);
        let end_height = view.measure_row_height(end, window, cx);
        let expanded = format!("{reply} {}", "More words for the ending.".repeat(45));
        view.patch(1, vec![row("assistant", &expanded)], cx);
        view.motions.clear();
        view.begin_measurements(window);
        let before = view.measurements.fresh;
        assert_eq!(view.measure_row_height(middle, window, cx), middle_height);
        assert_eq!(view.measurements.fresh, before);
        assert!(view.measure_row_height(end, window, cx) > end_height);
        assert_eq!(view.measurements.fresh, before + 1);
    });
}

#[test]
fn streamed_code_keeps_one_line_of_height_across_virtual_rows() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let mut height = |count| {
            let reply = format!("```rs\n{}```", "let n = 0;\n".repeat(count));
            view.patch(1, vec![row("assistant", &reply)], cx);
            view.motions.clear();
            view.begin_measurements(window);
            let mut total = px(0.);
            for ix in 0..view.rows.len() {
                if matches!(view.rows[ix].body, Body::Markdown(_)) {
                    total += view.measure_row_height(ix, window, cx);
                }
            }
            total
        };
        let first = height(1);
        let line = height(2) - first;
        assert!(line > px(0.));
        assert_eq!(height(100) - first, line * 99.);
        assert_eq!(height(101) - first, line * 100.);
    });
}

#[test]
fn growing_table_keeps_its_finished_parts_until_a_column_widens() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let mut table = format!("| a | b |\n|---|---|\n{}", "| one | two |\n".repeat(82));
        let mut fresh = |view: &mut TranscriptView, table: &str| {
            view.patch(1, vec![row("assistant", table)], cx);
            view.motions.clear();
            view.begin_measurements(window);
            let before = view.measurements.fresh;
            let rows: Vec<_> = (0..view.rows.len())
                .filter(|&ix| matches!(view.rows[ix].body, Body::Markdown(_)))
                .collect();
            for &ix in &rows {
                let height = view.measure_row_height(ix, window, cx);
                let mut row = view.row(ix, window, cx);
                let width = AvailableSpace::Definite(view.viewport.size.width);
                let exact = row.layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
                assert_eq!(height, exact.height);
            }
            (rows.len(), view.measurements.fresh - before)
        };
        let (parts, _) = fresh(view, &table);
        assert!(parts > 3);
        table.push_str("| one | two");
        // A message's first row is always measured, with the part that grew.
        assert_eq!(fresh(view, &table).1, 2);
        table.push_str(" and a much longer cell that widens its whole column |\n");
        let (parts, measured) = fresh(view, &table);
        assert_eq!(measured, parts);
    });
}

#[test]
fn retained_row_measurements_keep_height_animation_live() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let ix = answer(view);
        let full = view.measure_row_height(ix, window, cx);
        let now = Instant::now();
        view.motions
            .insert(view.rows[ix].key, Motion::new(true, now));
        view.frame_now = now + Duration::from_millis(30);
        view.begin_measurements(window);
        let opening = view.measure_row_height(ix, window, cx);
        view.frame_now = now + Duration::from_millis(150);
        view.begin_measurements(window);
        let later = view.measure_row_height(ix, window, cx);
        assert!(opening < later);
        assert!(later < full);
    });
}

#[test]
fn retained_row_measurements_refresh_when_closing_rows_leave() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        view.patch(
            1,
            vec![row(
                "assistant",
                &format!("Short.\n\n{}", "A wrapped second paragraph. ".repeat(25)),
            )],
            cx,
        );
        view.motions.clear();
        view.begin_measurements(window);
        let indices: Vec<_> = view
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row.body, Body::Markdown(_)))
            .map(|(ix, _)| ix)
            .collect();
        assert_eq!(indices.len(), 2);
        let short = view.measure_row_height(indices[0], window, cx);
        let long = view.measure_row_height(indices[1], window, cx);
        assert!(long > short);
        view.motions.insert(
            view.rows[indices[0]].key,
            Motion::new(false, Instant::now() - Duration::from_secs(2)),
        );
        view.animate_frame(cx);
        view.begin_measurements(window);
        let before = view.measurements.fresh;
        assert_eq!(view.measure_row_height(indices[0], window, cx), long);
        assert_eq!(view.measurements.fresh, before + 1);
    });
}

#[test]
fn a_settled_chat_uses_the_painted_rows_as_its_follow_baseline() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    let previous = probe(window, cx, |view, _, _| {
        view.streaming = false;
        view.follow = Follow::default();
        view.measurements.clear();
        view.measurements.fresh
    });
    probe(window, cx, move |view, _, _| {
        assert_eq!(
            view.measurements.fresh, previous,
            "an idle frame should lay out its list only once"
        );
        let baseline = view.follow.measured.as_ref().unwrap();
        let ix = answer(view);
        let actual = view.list.bounds_for_item(ix).unwrap().size.height;
        assert!(
            baseline
                .rows
                .contains(&(view.rows[ix].key, actual.as_f32()))
        );
    });
}

#[test]
fn a_closed_tool_reuses_its_height_until_its_contents_open() {
    let cx = &mut TestAppContext::new();
    let window = chat(cx);
    probe(window, cx, |view, window, cx| {
        let mut tool = ToolCall::new("build", "commandExecution");
        tool.state = ToolState::Completed;
        tool.input = r#"{"command":"cargo check"}"#.into();
        tool.output = "All targets passed".into();
        view.patch(
            1,
            vec![row("tool", &serde_json::to_string(&tool).unwrap())],
            cx,
        );
        view.motions.clear();
        view.begin_measurements(window);
        let ix = view
            .rows
            .iter()
            .position(|r| matches!(r.body, Body::Tool(_)))
            .unwrap();
        let closed = view.measure_row_height(ix, window, cx);
        let before = view.measurements.fresh;
        view.begin_measurements(window);
        assert_eq!(closed, view.measure_row_height(ix, window, cx));
        assert_eq!(view.measurements.fresh, before);

        view.toggle_tool_details(1, cx);
        view.begin_measurements(window);
        let open = view.measure_row_height(ix, window, cx);
        assert!(open > closed);
        view.toggle_tool_details(1, cx);
        view.begin_measurements(window);
        assert_eq!(closed, view.measure_row_height(ix, window, cx));
        view.reveal_search(1, "passed", cx);
        view.begin_measurements(window);
        assert!(view.measure_row_height(ix, window, cx) > closed);
        view.clear_search_match(cx);
        view.begin_measurements(window);
        assert_eq!(closed, view.measure_row_height(ix, window, cx));
    });
}
