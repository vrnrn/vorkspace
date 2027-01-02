use super::*;
use crate::transcript::{Body, UiRow};
use serde_json::{Value, json};
use vorkspace_core::transcript::Row;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

fn call(name: &str, input: Value, output: &str, state: ToolState) -> Row {
    let mut call = ToolCall::new(name, name);
    call.input = input.to_string();
    call.output = output.into();
    call.state = state;
    row("tool", &serde_json::to_string(&call).unwrap())
}

fn open(cx: &mut TestAppContext, rows: Vec<Row>) -> WindowHandle<TranscriptView> {
    vorkspace_ui::clock::use_test_clock(cx);
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| {
                let mut view = TranscriptView::new();
                view.expand_work = true;
                view
            })
        })
        .unwrap()
    });
    window
        .update(cx, |view, _, cx| view.patch(0, rows, cx))
        .unwrap();
    window
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing control: {selector}"))
        .center();
    visual.simulate_click(at, Default::default());
    visual.run_until_parked();
}

#[test]
fn every_step_is_one_line_that_opens_to_its_call_and_then_its_output() {
    let cx = &mut TestAppContext::new();
    let long = "line\n".repeat(60);
    let window = open(
        cx,
        vec![
            row("user", "Go"),
            call(
                "Edit",
                json!({"file_path":"/p/a.rs","old_string":"a","new_string":"b"}),
                "ok",
                ToolState::Completed,
            ),
            call(
                "Bash",
                json!({"command":"cargo test"}),
                &long,
                ToolState::Completed,
            ),
            call(
                "Read",
                json!({"file_path":"/p/a.rs"}),
                "fn main() {}",
                ToolState::Completed,
            ),
            call(
                "Read",
                json!({"file_path":"/p/b.rs"}),
                "No such file",
                ToolState::Failed,
            ),
            row("assistant", "Done"),
        ],
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(900.), px(3_000.)));
    visual.run_until_parked();
    for step in ["tool-1", "tool-2", "tool-3", "tool-4"] {
        let height = visual.debug_bounds(step).unwrap().size.height;
        assert!(height <= px(28.), "{step} takes one line: {height:?}");
    }
    for body in ["tool-body-1", "tool-body-2", "tool-body-3", "tool-body-4"] {
        assert!(visual.debug_bounds(body).is_none(), "{body} waits");
    }

    // A change has no output of its own to open.
    click(visual, "tool-toggle-1");
    assert!(visual.debug_bounds("tool-body-1").is_some());
    assert!(visual.debug_bounds("tool-output-toggle-1").is_none());

    click(visual, "tool-toggle-2");
    let command = visual.debug_bounds("tool-body-2").unwrap().size.height;
    assert!(visual.debug_bounds("tool-output-2").is_none());
    click(visual, "tool-output-toggle-2");
    let full = visual.debug_bounds("tool-body-2").unwrap().size.height;
    assert!(full > command + px(1_100.), "every line is there to read");
    click(visual, "tool-output-toggle-2");
    assert_eq!(
        visual.debug_bounds("tool-body-2").unwrap().size.height,
        command
    );
    click(visual, "tool-toggle-2");
    assert!(visual.debug_bounds("tool-body-2").is_none());

    click(visual, "tool-toggle-4");
    click(visual, "tool-output-toggle-4");
    assert!(visual.debug_bounds("tool-output-4").is_some());
}

#[test]
fn open_output_updates_in_place_even_when_the_byte_count_stays_the_same() {
    let cx = &mut TestAppContext::new();
    let result = |text: &str| {
        call(
            "Bash",
            json!({"command":"cargo test"}),
            text,
            ToolState::Running,
        )
    };
    let window = open(cx, vec![row("user", "Go"), result("abcdefghij")]);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(900.), px(800.)));
    visual.run_until_parked();
    click(visual, "tool-toggle-1");
    click(visual, "tool-output-toggle-1");
    let before = visual.debug_bounds("tool-output-1").unwrap().size.height;
    window
        .update(visual, |view, _, cx| {
            view.patch_live(1, [result("a\nb\nc\nd\nef")].into_iter(), cx);
        })
        .unwrap();
    visual.run_until_parked();
    let after = visual.debug_bounds("tool-output-1").unwrap().size.height;
    assert!(
        after >= before + px(75.),
        "expected five lines instead of one, {before:?} -> {after:?}"
    );
}

#[test]
fn only_a_deep_absolute_folder_is_shortened() {
    assert_eq!(
        short_folder("src/transcript/tools/body"),
        "src/transcript/tools/body/"
    );
    assert_eq!(short_folder("/work/demo"), "/work/demo/");
    assert_eq!(
        short_folder("/private/var/x/T/project/src"),
        "…/project/src/"
    );
}

#[test]
fn a_long_command_wraps_inside_its_card_at_any_width() {
    let cx = &mut TestAppContext::new();
    let command = format!("echo {} && cargo test --workspace", "unbroken".repeat(60));
    for state in [ToolState::Running, ToolState::Completed, ToolState::Failed] {
        let window = open(
            cx,
            vec![
                row("user", "Go"),
                call("Bash", json!({"command":command}), "out", state),
            ],
        );
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        click(visual, "tool-toggle-1");
        let mut heights = Vec::new();
        for width in [900., 320.] {
            visual.simulate_resize(vorkui::size(px(width), px(1_200.)));
            visual.run_until_parked();
            let body = visual.debug_bounds("tool-body-1").unwrap();
            assert!(body.right() <= px(width));
            heights.push(body.size.height);
        }
        assert!(heights[1] > heights[0], "a narrower card needs more lines");
    }
}

#[test]
fn progress_updates_show_the_latest_and_open_in_place_for_clicks_and_find() {
    let cx = &mut TestAppContext::new();
    let text = "**Reading**\n\n**Planning**\n\n**Editing**\n\n**Verifying**";
    let window = open(cx, vec![row("user", "Check"), row("reasoning", text)]);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let updates = |view: &TranscriptView| {
        view.rows
            .iter()
            .filter_map(|row| match &row.body {
                Body::Markdown(md) => Some(crate::markdown::row_text(md)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    window
        .update(visual, |view, _, cx| {
            assert_eq!(updates(view), ["Verifying"]);
            view.streaming(true, cx);
            view.patch(
                1,
                vec![row("reasoning", &format!("{text}\n\n**Measuring"))],
                cx,
            );
            assert_eq!(updates(view), ["Measuring"]);
        })
        .unwrap();
    visual.run_until_parked();
    click(visual, "progress-updates-1");
    let all = ["Reading", "Planning", "Editing", "Verifying", "Measuring"];
    window
        .update(visual, |view, _, _| assert_eq!(updates(view), all))
        .unwrap();
    click(visual, "progress-updates-1");
    window
        .update(visual, |view, _, cx| {
            assert_eq!(updates(view), ["Measuring"]);
            view.reveal_search(1, "Planning", cx);
            assert_eq!(updates(view), all);
        })
        .unwrap();
}

#[test]
fn progress_updates_leave_mixed_content_short_messages_and_answers_open() {
    let cx = &mut TestAppContext::new();
    let short = "**First**\n\n**Second**\n\n**Third**";
    let window = open(
        cx,
        vec![
            row("user", "Check"),
            row("reasoning", short),
            row("reasoning", &format!("{short}\n\nExplanation.")),
            row(
                "reasoning",
                &format!("{short}\n\n**[Result](https://example.com)**"),
            ),
            row("reasoning", &format!("{short}\n\n**`make`**")),
            row("assistant", &format!("{short}\n\n**Fourth**")),
        ],
    );
    window
        .update(cx, |view, _, _| {
            assert!(view.messages.iter().all(|m| m.earlier_updates == 0));
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|r| matches!(r.body, Body::Markdown(_)))
                    .count(),
                19
            );
        })
        .unwrap();
}

#[test]
fn ordinary_thoughts_show_in_full_and_join_only_their_neighbours() {
    let cx = &mut TestAppContext::new();
    let window = open(
        cx,
        vec![
            row("user", "Check"),
            row("reasoning", "First.\n\nStill the first."),
            row("reasoning", " \n"),
            row("reasoning", "Second."),
            call(
                "Read",
                json!({"file_path":"/p/a.rs"}),
                "x",
                ToolState::Completed,
            ),
            row("reasoning", "Alone."),
            row("assistant", "Done"),
        ],
    );
    let thoughts = |view: &TranscriptView| -> Vec<(usize, bool, bool)> {
        view.rows
            .iter()
            .filter(|row: &&UiRow| view.messages[row.message].role == "reasoning")
            .filter(|row| matches!(row.body, Body::Markdown(_)))
            .map(|row| (row.key.0, row.joined.above, row.joined.below))
            .collect()
    };
    window
        .update(cx, |view, _, cx| {
            assert_eq!(
                thoughts(view),
                [
                    (1, false, true),
                    (1, true, true),
                    (3, true, false),
                    (5, false, false),
                ]
            );
            // A thought that arrives later extends the line above it.
            view.streaming(true, cx);
            view.patch(6, vec![row("reasoning", "Now another.")], cx);
            assert_eq!(thoughts(view)[3..], [(5, false, true), (6, true, false)]);
        })
        .unwrap();
}

#[test]
fn a_finished_list_leaves_the_pin_and_stays_in_the_chat() {
    let cx = &mut TestAppContext::new();
    let list = |status: &str| {
        call(
            "TodoWrite",
            json!({"todos":[{"content":"Ship","status":status}]}),
            "",
            ToolState::Completed,
        )
    };
    let window = open(cx, Vec::new());
    let settled = |view: &TranscriptView| {
        view.rows
            .iter()
            .filter(|row| matches!(row.body, Body::Todos(_)))
            .map(|row| row.key.0)
            .collect::<Vec<_>>()
    };
    window
        .update(cx, |view, _, cx| {
            view.streaming(true, cx);
            view.patch(0, vec![row("user", "Ship it"), list("in_progress")], cx);
            assert!(view.todos().is_some() && settled(view).is_empty());
            view.patch(2, vec![list("completed"), row("assistant", "Shipped")], cx);
            assert!(view.todos().is_some(), "pinned until the reply is complete");
            view.streaming(false, cx);
            assert!(view.todos().is_none());
            assert_eq!(settled(view), [2], "once, where it was finished");
            // Folding the work away never takes the list with it.
            view.work_folds.insert(1, false);
            view.rebuild(0, cx);
            assert_eq!(settled(view), [2]);

            view.streaming(true, cx);
            view.patch(4, vec![row("user", "Next"), row("assistant", "Sure")], cx);
            assert!(view.todos().is_none());
            assert_eq!(settled(view), [2]);
        })
        .unwrap();
}

#[test]
fn a_list_with_only_cancelled_or_finished_steps_leaves_the_pin() {
    let cx = &mut TestAppContext::new();
    let list = |status: &str| {
        call(
            "TodoWrite",
            json!({"todos":[
                {"content":"Ship","status":status},
                {"content":"Announce","status":"cancelled"}
            ]}),
            "",
            ToolState::Completed,
        )
    };
    for (status, settled) in [("cancelled", 0), ("completed", 1)] {
        let window = open(cx, vec![row("user", "Ship it"), list("in_progress")]);
        window
            .update(cx, |view, _, cx| {
                assert!(view.todos().is_some());
                view.streaming(true, cx);
                view.patch(2, vec![list(status)], cx);
                if status == "cancelled" {
                    assert!(view.todos().is_none());
                }
                view.streaming(false, cx);
                assert!(view.todos().is_none());
                let lists = view
                    .rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Todos(_)));
                assert_eq!(lists.count(), settled, "no stale or empty list in the chat");
            })
            .unwrap();
    }
}

#[test]
fn an_abandoned_list_moves_to_the_chat_with_the_next_request() {
    let cx = &mut TestAppContext::new();
    let window = open(cx, Vec::new());
    window
        .update(cx, |view, _, cx| {
            let list = call(
                "TodoWrite",
                json!({"todos":[{"content":"Ship","status":"pending"}]}),
                "",
                ToolState::Completed,
            );
            view.patch(
                0,
                vec![row("user", "Ship it"), list, row("assistant", "Which one?")],
                cx,
            );
            assert!(view.todos().is_some(), "unfinished work stays pinned");
            view.streaming(true, cx);
            view.patch(3, vec![row("user", "Never mind")], cx);
            assert!(view.todos().is_none());
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(row.body, Body::Todos(_)))
            );
        })
        .unwrap();
}

#[test]
fn work_folds_when_its_turn_ends_unless_the_reader_or_the_setting_keeps_it_open() {
    let cx = &mut TestAppContext::new();
    let steps = || {
        vec![
            row("user", "Go"),
            call(
                "Read",
                json!({"file_path":"/p/a.rs"}),
                "x",
                ToolState::Completed,
            ),
            row("assistant", "Done"),
        ]
    };
    let shown = |view: &TranscriptView| {
        view.rows
            .iter()
            .any(|row| matches!(row.body, Body::Tool(_)) && !view.motions.contains_key(&row.key))
    };
    for (setting, reader) in [(false, false), (true, false), (false, true)] {
        let window = open(cx, Vec::new());
        window
            .update(cx, |view, _, cx| {
                view.apply_preferences(
                    &vorkspace_ui::preferences::Preferences {
                        expand_work: setting,
                        ..Default::default()
                    },
                    cx,
                );
                view.streaming(true, cx);
                view.patch(0, steps(), cx);
                assert!(shown(view), "live work never folds under the reader");
                if reader {
                    view.work_folds.insert(1, true);
                }
                view.streaming(false, cx);
                assert_eq!(shown(view), setting || reader);
            })
            .unwrap();
    }
}

#[test]
fn a_turn_that_only_thought_folds_too() {
    let cx = &mut TestAppContext::new();
    let window = open(cx, Vec::new());
    window
        .update(cx, |view, _, cx| {
            view.expand_work = false;
            view.patch(
                0,
                vec![
                    row("user", "Why?"),
                    row("reasoning", "Because of the cache."),
                    row("assistant", "The cache."),
                ],
                cx,
            );
            assert!(view.rows.iter().any(|row| matches!(
                row.body,
                Body::WorkLine {
                    expandable: true,
                    ..
                }
            )));
            assert!(
                view.rows
                    .iter()
                    .all(|row| view.messages[row.message].role != "reasoning"
                        || !matches!(row.body, Body::Markdown(_)))
            );
        })
        .unwrap();
}

#[test]
fn a_task_result_message_adds_nothing_beside_its_card() {
    let cx = &mut TestAppContext::new();
    let task = vorkspace_core::bot::BotTask {
        ticket: None,
        queued_prompt: None,
        request_origin: None,
        session: 9,
        title: "Check".into(),
        message_id: None,
        peer_request: None,
        peer_hop: 0,
        started_at: 0,
        result: Some(vorkspace_core::bot::TaskResult {
            history_revision: None,
            outcome: vorkspace_core::bot::TaskOutcome::Done,
            finished_at: 5_000,
            summary: "Fine".into(),
            end_row: None,
            batch: None,
            delivered: true,
        }),
    };
    let result = vorkspace_core::bot::tasks::prompt(&[(&task, "All fine".into())], &[]);
    let window = open(cx, Vec::new());
    window
        .update(cx, |view, _, cx| {
            view.bot_mode("squircle", 0xe86b5f, "BotCat");
            view.patch(
                0,
                vec![
                    row("user", "Check it"),
                    row("assistant", "Started."),
                    row("bot-system", &result),
                    row("assistant", "It is fine"),
                ],
                cx,
            );
            assert!(view.rows.iter().all(|row| row.key.0 != 2));
            assert!(view.rows.iter().any(|row| row.key.0 == 3));
        })
        .unwrap();
}

#[test]
fn a_folded_tool_search_shows_the_match_and_keeps_details_closed() {
    let cx = &mut TestAppContext::new();
    let window = open(
        cx,
        vec![
            row("user", "Review recovery"),
            call(
                "Read",
                json!({"file_path":"test-log.txt"}),
                r#"{"result":"Recovery passes on restart"}"#,
                ToolState::Completed,
            ),
            row("assistant", "The tests pass."),
        ],
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let preview = |visual: &mut VisualTestContext, at, query: &str, expected: Option<&str>| {
        window
            .update(visual, |view, _, cx| {
                view.reveal_search(at, query, cx);
                let hit = view.search_match.as_ref().unwrap();
                assert_eq!(hit.tool_preview.as_deref(), expected);
                assert!(view.tool_details.is_empty() && view.tool_outputs.is_empty());
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(
            visual.debug_bounds("tool-search-match").is_some(),
            expected.is_some()
        );
    };
    preview(visual, 1, "recovery", Some("Recovery passes on restart"));
    preview(visual, 1, "", None);
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.search_match_row(), Some(1));
            assert!(view.search_highlight(1).is_none());
        })
        .unwrap();
    preview(visual, 0, "recovery", None);
    preview(visual, 1, "recovery", Some("Recovery passes on restart"));
    window
        .update(visual, |view, _, cx| view.clear_search_match(cx))
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("tool-search-match").is_none());
}
