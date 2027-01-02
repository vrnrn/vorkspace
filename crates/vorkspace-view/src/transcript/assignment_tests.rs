use super::*;
use vorkspace_core::{bot::tasks::assignment_prompt, store::Store, transcript::Transcript};

fn shown(view: &TranscriptView, start: usize) -> String {
    view.rows
        .iter()
        .filter(|row| view.messages[row.message].start == start)
        .filter_map(|row| match &row.body {
            Body::Plain(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn ticket_numbers_become_links_only_in_bot_answers() {
    let mut transcript = Transcript::default();
    let user = transcript.begin("user");
    transcript.append("T-1");
    let thought = transcript.begin("reasoning");
    transcript.append("T-2");
    let answer = transcript.begin("assistant");
    transcript.append("Reviewed T-3 and T-4.");
    let cx = &mut vorkui::TestAppContext::new();
    for bot in [false, true] {
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            if bot {
                view.bot_mode("squircle", 0xffffff, "Chief");
            }
            view.expand_work = true;
            view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
            let links = |start| {
                view.rows
                    .iter()
                    .filter(|r| r.key.0 == start)
                    .flat_map(|r| match &r.body {
                        Body::Markdown(MarkdownRow {
                            part: Part::Text { runs, .. },
                            ..
                        }) => runs.as_slice(),
                        _ => &[],
                    })
                    .filter_map(|run| run.style.link.as_deref().and_then(crate::task_link::target))
                    .collect::<Vec<_>>()
            };
            assert!(links(user).is_empty());
            assert!(links(thought).is_empty());
            if bot {
                assert_eq!(links(answer), ["T-3", "T-4"]);
            } else {
                assert!(links(answer).is_empty());
            }
            assert_eq!(view.source_rows(), &transcript.rows);
        });
    }
}

#[test]
fn internal_assignments_show_the_saved_request_and_keep_exact_machine_evidence_after_reload() {
    let cx = &mut vorkui::TestAppContext::new();
    let human = "Review the CLI parser.\n\nDone when\nEvery concern has evidence.";
    let machine = format!(
        "Check the parser and explain each failure.\n{}Leave the release branch alone.",
        "Test quoted Unicode paths in the CLI.\n".repeat(90)
    );
    let machine = machine.as_str();
    let prompt = assignment_prompt(human, machine);
    let mut transcript = Transcript::default();
    let app = transcript.begin("bot-system");
    transcript.append(&prompt);
    transcript.begin("assistant");
    transcript.append("The parser handles quoted paths.");
    let literal = transcript.begin("user");
    transcript.append(&prompt);
    transcript.begin("assistant");
    transcript.append("That is the exact text you sent.");
    let legacy = transcript.begin("user");
    transcript.append(machine);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("assignments.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store.write_rows(session, 0, &transcript.rows).unwrap();
    drop(store);
    let saved = Store::test(&path).unwrap().load(session).unwrap().rows;
    assert_eq!(saved, transcript.rows);

    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Tempo");
        view.expanded_prompts.insert(literal);
        view.install_prepared_history(PreparedHistory::new(saved), cx);
        assert_eq!(shown(view, app), human);
        assert_eq!(shown(view, literal), prompt);
        assert_eq!(view.assignment_instructions(app).as_deref(), Some(machine));
        assert_eq!(view.assignment_instructions(literal), None);
        view.toggle_prompt(app, cx);
        assert_eq!(shown(view, app), format!("{human}{machine}"));
        assert_eq!(view.assignment_instructions(app).as_deref(), Some(machine));
        view.toggle_prompt(app, cx);
        assert_eq!(
            shown(view, app),
            human,
            "even long details disappear immediately"
        );
        assert!(view.clamped_prompts.contains(&legacy));
        view.toggle_prompt(legacy, cx);
        assert_eq!(shown(view, legacy), machine);
        let message = view
            .messages
            .iter()
            .find(|message| message.start == app)
            .unwrap();
        assert_eq!(message.role, "bot-system");
        assert!(message.assignment.is_some());
        assert!(
            view.messages
                .iter()
                .find(|message| message.start == literal)
                .unwrap()
                .assignment
                .is_none()
        );
        assert!(
            view.messages
                .iter()
                .find(|message| message.start == legacy)
                .unwrap()
                .assignment
                .is_none()
        );
        assert_eq!(view.source_rows(), transcript.rows);
    });
}

#[test]
fn task_continuations_keep_their_own_assignment_boundaries_and_do_not_claim_human_replies() {
    let cx = &mut vorkui::TestAppContext::new();
    let mut transcript = Transcript::default();
    let first = transcript.begin("bot-system");
    transcript.append(&assignment_prompt("Check the CLI parser", "Machine first"));
    transcript.begin("assistant");
    transcript.append("The first check is done.");
    let continuation = transcript.begin("bot-system");
    transcript.append(&assignment_prompt(
        "Check the CLI parser",
        "Machine continuation",
    ));
    transcript.begin("assistant");
    transcript.append("The follow-up is done.");
    let user = transcript.begin("user");
    transcript.append("Please also check the tests.");
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Chief");
        view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
        assert_eq!(shown(view, first), "Check the CLI parser");
        assert_eq!(shown(view, continuation), "Check the CLI parser");
        assert_eq!(shown(view, user), "Please also check the tests.");
        assert!(
            view.messages
                .iter()
                .find(|message| message.start == user)
                .unwrap()
                .assignment
                .is_none()
        );
        view.toggle_prompt(continuation, cx);
        assert_eq!(shown(view, first), "Check the CLI parser");
        assert_eq!(
            shown(view, continuation),
            "Check the CLI parserMachine continuation"
        );
        assert_eq!(
            view.assignment_instructions(first).as_deref(),
            Some("Machine first")
        );
        assert_eq!(
            view.assignment_instructions(continuation).as_deref(),
            Some("Machine continuation")
        );
        view.toggle_prompt(first, cx);
        view.toggle_prompt(continuation, cx);
        assert_eq!(shown(view, first), "Check the CLI parserMachine first");
        assert_eq!(shown(view, continuation), "Check the CLI parser");
        for start in [first, continuation] {
            let turn = view
                .messages
                .iter()
                .find(|message| message.start == start + 1)
                .unwrap()
                .turn;
            assert_eq!(bot_continues(view.source_rows(), start + 1), None);
            assert_eq!(turn, start + 1, "an assignment owns its response turn");
        }
        assert_eq!(view.source_rows(), transcript.rows);
    });
}

#[test]
fn follow_ups_show_the_change_and_never_repeat_the_title_or_the_ticket_snapshot() {
    use vorkspace_core::bot::tasks::working_instructions;

    let cx = &mut vorkui::TestAppContext::new();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    db.initialize_main_bot(None).unwrap();
    let title = "Bring in selected files";
    let (_, id) = db
        .edit_work_item(
            "tasks.create",
            &serde_json::json!({
                "title": title, "description": "Unrelated ticket details"
            }),
        )
        .unwrap();
    let ticket = db.ticket(&id).unwrap();
    let mut transcript = Transcript::default();
    let first = transcript.begin("bot-system");
    transcript.append(&assignment_prompt(
        title,
        &working_instructions(Some(&ticket), "Build a picker."),
    ));
    transcript.begin("assistant");
    transcript.append("Checking the limit.");
    let short = transcript.begin("bot-system");
    let change = "Keep every existing photo.";
    transcript.append(&assignment_prompt(
        title,
        &working_instructions(Some(&ticket), change),
    ));
    let update = transcript.begin("bot-system");
    let lead = "Count free slots when I confirm.";
    let rest = format!("{lead}\n\n{}", "Check one more edge case.\n".repeat(80));
    let full = working_instructions(Some(&ticket), &rest);
    transcript.append(&assignment_prompt(title, &full));
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
        assert_eq!(shown(view, first), title);
        assert_eq!(shown(view, short), change);
        assert_eq!(shown(view, update), lead);
        let message = view.messages.iter().find(|m| m.start == update).unwrap();
        assert_eq!(
            message.assignment.as_ref().unwrap().ticket.as_deref(),
            Some(id.as_str())
        );
        view.toggle_prompt(update, cx);
        assert_eq!(shown(view, update), rest);
        assert_eq!(
            view.assignment_instructions(update).as_deref(),
            Some(full.as_str())
        );
        view.toggle_prompt(update, cx);
        assert_eq!(shown(view, update), lead);
        assert_eq!(view.source_rows(), transcript.rows);
    });
}

#[test]
fn an_open_live_assignment_follows_its_brief_when_an_earlier_reply_grows() {
    let cx = &mut vorkui::TestAppContext::new();
    let view = cx.new_entity(|_| TranscriptView::new());
    let mut transcript = Transcript::default();
    transcript.begin("bot-system");
    transcript.append(&assignment_prompt("Scan the tree", "Build an index"));
    let reply = transcript.begin("assistant");
    transcript.append(&"x".repeat(vorkspace_core::transcript::ROW_BYTES));
    let first = transcript.begin("bot-system");
    transcript.append(&assignment_prompt("Check renames", "Move a file"));
    let second = transcript.begin("bot-system");
    transcript.append(&assignment_prompt("Check deletion", "Delete a file"));

    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Probe");
        view.streaming = true;
        view.patch(0, transcript.rows.clone(), cx);
        view.toggle_prompt(second, cx);
        assert_eq!(shown(view, second), "Check deletionDelete a file");

        // Growing the earlier reply by one row puts the first follow-up at
        // the exact position where the second one used to be expanded.
        transcript.append_at(reply, " continued");
        view.patch_live(reply, transcript.rows[reply..].iter().cloned(), cx);
        view.flush_live_rebuild();
        assert_eq!(shown(view, first + 1), "Check renames");
        assert_eq!(shown(view, second + 1), "Check deletionDelete a file");
        assert_eq!(
            view.assignment_instructions(second + 1).as_deref(),
            Some("Delete a file")
        );
        view.toggle_prompt(second + 1, cx);
        assert_eq!(shown(view, second + 1), "Check deletion");
    });
}

#[test]
fn a_collapsed_report_wraps_its_preview_in_narrow_bot_chats() {
    use vorkspace_core::bot::{Bot, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let sender = Bot {
        id: "tempo".into(),
        name: "Tempo".into(),
        ..Default::default()
    };
    let lead = "I checked the export against a reopened copy and verified that all the original annotations were removed from the three pages you selected.";
    let report = format!("{lead}\n\n{}", "Extra detail.\n".repeat(24));
    let (reply, _) = peers::reply_for(&sender, &report, 1, Some("request".into()), None).unwrap();
    let mut transcript = Transcript::default();
    let start = transcript.begin("bot-system");
    transcript.append(&peers::mark_main_reply(reply));
    let window = cx.add_window(|_, _| TranscriptView::new());
    let mut visual = vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(380.), px(600.)));
    window
        .update(cx, |view, _, cx| {
            view.visible(true, cx);
            view.bot_mode("squircle", 0xffffff, "Chief");
            view.install_prepared_history(PreparedHistory::new(transcript.rows), cx);
            assert_eq!(shown(view, start), lead);
        })
        .unwrap();
    visual.run_until_parked();
    let card = visual.debug_bounds("main-bot-report").unwrap();
    let action = visual.debug_bounds("main-report-disclosure").unwrap();
    assert!(card.bottom() - action.bottom() > px(48.), "{card:?}");
    visual.simulate_click(action.center(), Default::default());
    visual.run_until_parked();
    window
        .update(cx, |view, _, _| assert_eq!(shown(view, start), report))
        .unwrap();
}

#[test]
fn long_reports_for_the_main_bot_use_a_disclosure_without_changing_regular_peers_or_user_text() {
    use vorkspace_core::bot::{Bot, RequestOrigin, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let sender = Bot {
        id: "tempo".into(),
        name: "Tempo".into(),
        ..Default::default()
    };
    let body = format!(
        "The parser checks are complete.\n\n{}Exact final detail.",
        "A verified finding with evidence.\n".repeat(90)
    );
    let (ordinary, _) = peers::reply_for(
        &sender,
        &body,
        1,
        Some("request".into()),
        Some(RequestOrigin {
            session: 1,
            message_id: "human-request".into(),
        }),
    )
    .unwrap();
    let marked = peers::mark_main_reply(ordinary.clone());
    assert!(peers::for_main(&marked));
    assert!(!peers::for_main(&ordinary));
    let mut transcript = Transcript::default();
    transcript.begin("user");
    transcript.append("Review the CLI parser.");
    transcript.begin("assistant");
    transcript.append("Tempo is checking the parser.");
    let main_report = transcript.begin("bot-system");
    transcript.append(&marked);
    transcript.begin("assistant");
    transcript.append("Here are the important results.");
    let normal_peer = transcript.begin("bot-system");
    transcript.append(&ordinary);
    let literal = transcript.begin("user");
    transcript.append(&marked);
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::test(&directory.path().join("reports.db")).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store.write_rows(session, 0, &transcript.rows).unwrap();
    let saved = store.load(session).unwrap().rows;
    assert_eq!(saved, transcript.rows);
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Chief");
        view.expanded_prompts.insert(literal);
        view.install_prepared_history(PreparedHistory::new(saved), cx);
        assert_eq!(shown(view, main_report), main_report_summary(&body));
        assert_eq!(
            view.report_text(main_report).as_deref(),
            Some(body.as_str())
        );
        assert!(view.report_text(literal).is_none());
        assert!(!shown(view, main_report).contains("Exact final detail."));
        assert_eq!(shown(view, normal_peer), body);
        assert_eq!(shown(view, literal), marked);
        assert!(
            view.messages
                .iter()
                .find(|message| message.start == main_report)
                .unwrap()
                .main_report
        );
        assert!(
            !view
                .messages
                .iter()
                .find(|message| message.start == normal_peer)
                .unwrap()
                .main_report
        );
        assert!(
            !view
                .messages
                .iter()
                .find(|message| message.start == literal)
                .unwrap()
                .main_report
        );
        view.toggle_prompt(main_report, cx);
        assert_eq!(shown(view, main_report), body);
        assert!(view.expanded_prompts.contains(&main_report));
        view.toggle_prompt(main_report, cx);
        assert_eq!(shown(view, main_report), main_report_summary(&body));
        assert!(!view.expanded_prompts.contains(&main_report));
        assert_eq!(view.source_rows(), transcript.rows);
        let raw: String = view.source[main_report..]
            .iter()
            .take_while(|row| !row.first || row.text.starts_with("<bot_peer_message>"))
            .map(|row| row.text.as_str())
            .collect();
        assert_eq!(peers::presentation(&raw).unwrap().1, body);
    });
}

#[test]
fn report_disclosures_preserve_first_line_and_space_only_boundaries_without_exit_rows() {
    use vorkspace_core::bot::{Bot, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let sender = Bot {
        id: "sable".into(),
        name: "Sable".into(),
        ..Default::default()
    };
    let cases = [
        (
            format!(
                "\n  \r\n  **The tests pass**  \r\n \r\n{}",
                "Exact detail.\n".repeat(70)
            ),
            Some("The tests pass".to_owned()),
        ),
        (
            format!(
                "Changed [cli.py](/repo/cli.py) and [the tests](/repo/tests/cli.py).\n{}",
                "The details.\n".repeat(40)
            ),
            Some("Changed cli.py and the tests.".to_owned()),
        ),
        (
            format!("{}\n\nExact tail.", "é".repeat(400)),
            Some(format!("{}…", "é".repeat(180))),
        ),
        (" \t ".repeat(130), None),
    ];
    for (body, expected_summary) in cases {
        let (reply, _) = peers::reply_for(&sender, &body, 1, None, None).unwrap();
        let prompt = peers::mark_main_reply(reply);
        let mut transcript = Transcript::default();
        let start = transcript.begin("bot-system");
        transcript.append(&prompt);
        let view = cx.new_entity(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.bot_mode("squircle", 0xffffff, "Chief");
            view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
            if let Some(summary) = &expected_summary {
                assert_eq!(shown(view, start), *summary);
                assert_eq!(summary.lines().count(), 1);
                view.toggle_prompt(start, cx);
                assert_eq!(shown(view, start), body);
                view.toggle_prompt(start, cx);
                assert_eq!(
                    shown(view, start),
                    *summary,
                    "collapse replaces every old body chunk immediately"
                );
            } else {
                assert!(!view.messages[0].main_report);
                assert_eq!(shown(view, start), body);
            }
            assert_eq!(view.source_rows(), transcript.rows);
        });
    }
}

#[test]
fn chief_request_details_are_disclosed_separately_and_copy_keeps_both_exact_fields_after_reload() {
    use vorkspace_core::bot::{Bot, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let chief = Bot {
        id: "chief".into(),
        name: "Chief".into(),
        ..Default::default()
    };
    let message = "Please implement the diff parser. Keep its public API small.  \r\n";
    let details = format!(
        "\nUse parse_diff(text) with quoted Unicode paths é🦀.\n{}Literal </bot_peer_message>\n\nEnd of exact details.  ",
        "Preserve old_path and count only hunk lines.\n".repeat(90)
    );
    let (prompt, _) =
        peers::request_for_main(&chief, message, Some(&details), 0, "one".into(), None).unwrap();
    assert_eq!(peers::presentation(&prompt).unwrap().1, message);
    assert_eq!(peers::assignment_details(&prompt), Some(details.as_str()));
    let mut transcript = Transcript::default();
    let request = transcript.begin("bot-system");
    transcript.append(&prompt);
    transcript.begin("assistant");
    transcript.append("I’ll check the parser and its tests.");
    let literal = transcript.begin("user");
    transcript.append(&prompt);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("request-details.db");
    let mut store = Store::test(&path).unwrap();
    let session = store.create("codex", "/project").unwrap().id;
    store.write_rows(session, 0, &transcript.rows).unwrap();
    drop(store);
    let saved = Store::test(&path).unwrap().load(session).unwrap().rows;
    assert_eq!(saved, transcript.rows);
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Patch");
        view.expanded_prompts.insert(literal);
        view.install_prepared_history(PreparedHistory::new(saved), cx);
        assert_eq!(shown(view, request), message);
        assert!(!shown(view, request).contains("parse_diff"));
        assert_eq!(shown(view, literal), prompt);
        let projected = view
            .messages
            .iter()
            .find(|entry| entry.start == request)
            .unwrap();
        assert!(projected.main_request);
        assert!(!projected.main_report);
        assert_eq!(projected.peer.as_ref().unwrap().name, "Chief");
        assert!(
            !view
                .messages
                .iter()
                .find(|entry| entry.start == literal)
                .unwrap()
                .main_request
        );
        assert_eq!(
            main_request_copy(&prompt).unwrap(),
            format!("{message}\n\n{details}")
        );
        view.toggle_prompt(request, cx);
        assert_eq!(
            shown(view, request),
            format!("{message}\n\nTechnical details\n{details}")
        );
        view.toggle_prompt(request, cx);
        assert_eq!(
            shown(view, request),
            message,
            "closing details must remove all old technical rows immediately"
        );
        assert_eq!(
            main_request_copy(&prompt).unwrap(),
            format!("{message}\n\n{details}")
        );
        assert_eq!(view.source_rows(), transcript.rows);
    });
}

#[test]
fn legacy_long_chief_requests_use_the_native_preview_and_preserve_regular_peer_messages() {
    use vorkspace_core::bot::{Bot, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let chief = Bot {
        id: "chief".into(),
        name: "Chief".into(),
        ..Default::default()
    };
    let body = format!(
        "Please review the parser and CLI.\n\n{}Keep the final result exact.",
        "Check escaped paths, renames and binary input.\n".repeat(100)
    );
    let (request, _) =
        peers::request_for_main(&chief, &body, None, 0, "legacy".into(), None).unwrap();
    let (ordinary, _) = peers::request(&chief, &body, 0, "ordinary".into()).unwrap();
    assert!(peers::assignment_details(&request).is_none());
    let mut transcript = Transcript::default();
    let delegated = transcript.begin("bot-system");
    transcript.append(&request);
    transcript.begin("assistant");
    transcript.append("I’ll review those cases.");
    let regular = transcript.begin("bot-system");
    transcript.append(&ordinary);
    let literal = transcript.begin("user");
    transcript.append(&body);
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.bot_mode("squircle", 0xffffff, "Probe");
        view.expanded_prompts.insert(literal);
        view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
        let preview = shown(view, delegated);
        assert!(!preview.is_empty());
        assert!(
            body.starts_with(&preview),
            "the preview is the exact original beginning"
        );
        assert!(preview.len() < body.len());
        assert!(view.clamped_prompts.contains(&delegated));
        assert_eq!(shown(view, regular), body);
        assert_eq!(shown(view, literal), body);
        assert!(
            !view
                .messages
                .iter()
                .find(|entry| entry.start == regular)
                .unwrap()
                .main_request
        );
        assert!(
            !view
                .messages
                .iter()
                .find(|entry| entry.start == literal)
                .unwrap()
                .main_request
        );
        view.toggle_prompt(delegated, cx);
        assert_eq!(shown(view, delegated), body);
        assert!(!view.clamped_prompts.contains(&delegated));
        view.toggle_prompt(delegated, cx);
        assert_eq!(shown(view, delegated), preview);
        assert_eq!(main_request_copy(&request).unwrap(), body);
        assert_eq!(view.source_rows(), transcript.rows);
    });
}

#[test]
fn short_chief_requests_and_literal_details_headings_do_not_acquire_technical_payloads() {
    use vorkspace_core::bot::{Bot, peers};
    let cx = &mut vorkui::TestAppContext::new();
    let chief = Bot {
        id: "chief".into(),
        name: "Chief".into(),
        ..Default::default()
    };
    let message = "Check the CLI.\n\nTechnical details\nThis is literal message text.";
    let (prompt, _) =
        peers::request_for_main(&chief, message, None, 0, "short".into(), None).unwrap();
    let mut transcript = Transcript::default();
    let start = transcript.begin("bot-system");
    transcript.append(&prompt);
    let view = cx.new_entity(|_| TranscriptView::new());
    view.update(cx, |view, cx| {
        view.install_prepared_history(PreparedHistory::new(transcript.rows.clone()), cx);
        assert_eq!(shown(view, start), message);
        assert!(!view.clamped_prompts.contains(&start));
        assert_eq!(main_request_parts(&prompt).unwrap(), (message, None));
        assert_eq!(main_request_copy(&prompt).unwrap(), message);
        view.toggle_prompt(start, cx);
        assert_eq!(shown(view, start), message);
        assert_eq!(view.source_rows(), transcript.rows);
    });
}
