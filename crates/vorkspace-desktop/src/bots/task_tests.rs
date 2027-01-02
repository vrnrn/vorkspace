use super::*;
use vorkspace_core::bot::{TaskOutcome, TaskResult};

const ASKED: &str = "user-request";

/// A call made while answering the user's confirmed message.
fn asked(
    s: &Setup,
    request: &str,
    action: &str,
    input: Value,
    cx: &mut TestAppContext,
) -> mpsc::Receiver<Result<Value, String>> {
    let db = locked(&s.store).unwrap();
    if db
        .local_submission_by_message(s.session, ASKED)
        .unwrap()
        .is_none()
    {
        db.accept_test_request(s.session, ASKED).unwrap();
    }
    drop(db);
    let origin = bot::RequestOrigin {
        session: s.session,
        message_id: ASKED.into(),
    };
    call_for(s, request, action, input, Some(origin), cx)
}

fn start(s: &Setup, request: &str, cx: &mut TestAppContext) -> i64 {
    let ticket = asked(
        s,
        &format!("{request}-ticket"),
        "tasks.create",
        json!({"title":"Check the build"}),
        cx,
    )
    .try_recv()
    .unwrap()
    .unwrap();
    let reply = asked(
        s,
        request,
        "sessions.start",
        json!({"ticket":ticket["id"],"title":"Check the build","instructions":"Run the build and report"}),
        cx,
    );
    let result = reply.try_recv().unwrap().unwrap();
    assert_eq!(result["status"], "queued");
    result["id"].as_i64().unwrap()
}

fn record(s: &Setup, session: i64, cx: &mut TestAppContext) -> vorkspace_core::bot::BotTask {
    s.manager.read_with(cx, |m, cx| {
        let shared = m.shared_roster.read(cx);
        let bot = shared.committed().unwrap().get(&s.id).unwrap();
        bot.tasks
            .iter()
            .find(|task| task.session == session)
            .unwrap()
            .clone()
    })
}

#[test]
fn a_paused_queue_is_visible_to_the_bot_and_waiting_cards_are_idle() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let roster = s.manager.read_with(cx, |m, _| m.shared_roster.clone());
    let pause = roster.update(cx, |r, cx| r.set_work_queue_paused(true, cx));
    cx.run_until_parked();
    pause.try_recv().unwrap().unwrap();
    let session = start(&s, "held", cx);
    let list = asked(&s, "check", "sessions.list", json!({}), cx)
        .try_recv()
        .unwrap()
        .unwrap();
    assert_eq!(list["queuePaused"], true);
    assert_eq!(list["sessions"][0]["status"], "Queued");
    roster.read_with(cx, |r, _| {
        let look = r.task_look(session).unwrap();
        assert_eq!(look.state, crate::transcript::bot_cards::TaskState::Queued);
        assert!(look.steps.is_none());
    });
    assert!(record(&s, session, cx).queued_prompt.is_some());
}

#[test]
fn a_queued_session_links_its_owner_without_sending_the_draft() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let roster = s.manager.read_with(cx, |m, _| m.shared_roster.clone());
    let pause = roster.update(cx, |r, cx| r.set_work_queue_paused(true, cx));
    cx.run_until_parked();
    pause.try_recv().unwrap().unwrap();
    let session = start(&s, "held", cx);
    let chat = s
        .window
        .update(cx, |shell, window, cx| {
            let chat = shell.workspace.active.unwrap();
            shell.open(session, window, cx);
            chat
        })
        .unwrap();
    cx.run_until_parked();
    let mut visual = vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1260.), px(870.)));
    let draft = s
        .window
        .update(cx, |shell, _, cx| {
            let view = shell.bot_session_entity(session).unwrap();
            let draft = view.read(cx).input.clone();
            draft.update(cx, |input, cx| {
                input.set_text("Check the archive".into(), cx)
            });
            draft
        })
        .unwrap();
    visual.run_until_parked();
    let ticket = visual.debug_bounds("assignment-ticket").unwrap();
    visual.simulate_click(ticket.center(), Default::default());
    visual.run_until_parked();
    s.window
        .update(cx, |shell, window, cx| {
            let active = shell.workspace.active.unwrap();
            assert_eq!(
                shell.workspace.app_panes[&active],
                crate::workspace::AppPane::Board
            );
            assert_eq!(draft.read(cx).content, "Check the archive");
            shell.open(session, window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    let link = visual.debug_bounds("ask-session-owner").unwrap();
    visual.simulate_click(link.center(), Default::default());
    visual.run_until_parked();
    s.window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(chat));
            assert!(shell.is_bot_pane(chat));
            let view = shell.bot_session_entity(session).unwrap();
            assert!(!view.read(cx).turn_in_flight());
            assert_eq!(draft.read(cx).content, "Check the archive");
            assert!(
                s.manager.read(cx).chats[&s.id]
                    .read(cx)
                    .input
                    .read(cx)
                    .content
                    .is_empty()
            );
        })
        .unwrap();
    assert!(record(&s, session, cx).queued_prompt.is_some());
}

#[test]
fn a_bot_starts_a_task_in_its_project_with_no_more_access_than_its_own() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let session = start(&s, "start", cx);
    s.window
        .update(cx, |shell, _, cx| {
            assert!(
                shell.is_bot_pane(shell.workspace.active.unwrap()),
                "delegating leaves the user in the chat"
            );
            let view = shell.bot_session_entity(session).unwrap();
            let view = view.read(cx);
            assert_eq!(view.summary.cwd, s.project);
            assert_eq!(view.summary.title, "Check the build");
            let own = s.manager.read(cx).chats[&s.id].read(cx).settings.access;
            assert_eq!(view.settings.access, own);
            assert!(view.settings.bot.is_none(), "a task cannot delegate again");
        })
        .unwrap();
    // The start is one durable command: its card and record survive a replay.
    let db = locked(&s.store).unwrap();
    assert!(
        db.has_pending_cards(s.session).unwrap()
            || db
                .load(s.session)
                .unwrap()
                .rows
                .iter()
                .any(|row| row.role == "bot-card" && row.text.contains("\"task\""))
    );
    drop(db);
    let refused = asked(
        &s,
        "elsewhere",
        "sessions.start",
        json!({"ticket":"T-1","title":"Escape","instructions":"Look around","cwd":"/etc"}),
        cx,
    );
    assert!(refused.try_recv().unwrap().is_err());
    let foreign = call(&s, "foreign", "sessions.read", json!({"id":s.session}), cx);
    assert!(foreign.try_recv().unwrap().is_err());
}

#[test]
fn a_result_is_recorded_once_and_stays_owed_until_the_bot_receives_it() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let session = start(&s, "start", cx);
    // No provider runs here, so the task may already have failed to launch.
    s.manager.update(cx, |m, cx| {
        m.edit_tasks_for_test(
            &s.id,
            move |tasks| {
                for task in tasks {
                    task.result = None;
                }
            },
            cx,
        )
    });
    cx.run_until_parked();
    s.manager.update(cx, |m, cx| {
        m.delivering_results.insert(s.id.clone());
        m.finish_task_for_test(&s.id, session, TaskOutcome::Done, "Build passes", cx);
        m.finish_task_for_test(&s.id, session, TaskOutcome::Failed, "Late", cx);
    });
    cx.run_until_parked();
    let result = record(&s, session, cx).result.unwrap();
    assert_eq!(result.outcome, TaskOutcome::Done);
    assert_eq!(result.summary, "Build passes");
    assert!(!result.delivered, "nothing has reached the Bot yet");
    let look = s
        .manager
        .read_with(cx, |m, cx| m.shared_roster.read(cx).task_look(session));
    assert_eq!(look.unwrap().detail, "Build passes");
    let list = call(&s, "list", "sessions.list", json!({}), cx)
        .try_recv()
        .unwrap()
        .unwrap();
    let mut read = call(&s, "read", "sessions.read", json!({"id":session}), cx)
        .try_recv()
        .unwrap()
        .unwrap();
    assert!(
        read.as_object_mut()
            .unwrap()
            .remove("answer")
            .unwrap()
            .is_string()
    );
    assert_eq!(list["sessions"], json!([read]));
    assert_eq!(read["id"], session);
    assert_eq!(read["ticket"], "T-1");
    assert_eq!(read["status"], "Finished");
    assert_eq!(read["detail"], "Build passes");
}

#[test]
fn stopping_a_task_needs_no_result_message_and_deleting_it_drops_the_claim() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let session = start(&s, "start", cx);
    s.manager.update(cx, |m, cx| {
        m.edit_tasks_for_test(
            &s.id,
            move |tasks| {
                for task in tasks {
                    task.result = None;
                }
            },
            cx,
        )
    });
    cx.run_until_parked();
    let stopped = asked(&s, "stop", "sessions.stop", json!({"id":session}), cx);
    assert_eq!(stopped.try_recv().unwrap().unwrap()["stopped"], true);
    let result = record(&s, session, cx).result.unwrap();
    assert_eq!(result.outcome, TaskOutcome::Stopped);
    assert!(result.delivered);
    s.manager.update(cx, |m, cx| m.forget_tasks(&[session], cx));
    cx.run_until_parked();
    s.manager.read_with(cx, |m, cx| {
        assert!(m.shared_roster.read(cx).task_owner(session).is_none());
    });
}

#[test]
fn a_bot_arranges_its_tasks_and_files_beside_its_chat() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkui::VisualTestContext::from_window(s.window.into(), cx)
        .simulate_resize(vorkui::size(px(1600.), px(1000.)));
    let tasks = ["one", "two", "three", "four"].map(|request| start(&s, request, cx));
    let chat = s
        .window
        .update(cx, |shell, _, _| shell.workspace.active.unwrap())
        .unwrap();
    let show = |request: &str, input: Value, cx: &mut TestAppContext| {
        call(&s, request, "workspace.open", input, cx)
            .try_recv()
            .unwrap()
    };
    let beside = |id: i64, placement: &str, target: i64| json!({"kind":"session","id":id,"placement":placement,"targetPaneId":target});
    show("a", beside(tasks[0], "right", chat), cx).unwrap();
    show("b", beside(tasks[1], "down", tasks[0]), cx).unwrap();
    show("c", beside(tasks[2], "down", tasks[1]), cx).unwrap();
    let leaves = |cx: &mut TestAppContext| {
        s.window
            .update(cx, |shell, _, _| {
                let tab = shell.workspace.tab_of(chat).unwrap();
                shell.workspace.layout(tab).leaves()
            })
            .unwrap()
    };
    let shown = leaves(cx);
    assert_eq!(
        shown.iter().map(|leaf| leaf.id).collect::<Vec<_>>(),
        [chat, tasks[0], tasks[1], tasks[2]]
    );
    assert!(shown[1..].iter().all(|leaf| leaf.rect.x > 0.));
    assert!(
        shown[1..]
            .iter()
            .all(|leaf| (leaf.rect.h - 1. / 3.).abs() < 0.001),
        "the column is shared evenly: {shown:?}"
    );
    // A full column refuses a fourth and leaves the layout alone.
    assert!(show("d", beside(tasks[3], "down", tasks[2]), cx).is_err());
    assert_eq!(leaves(cx), shown);
    let missing = show("e", json!({"kind":"session","id":999_999}), cx);
    assert_eq!(
        missing.unwrap_err(),
        "No such session in this folder. Check the session ID and folder."
    );
    assert_eq!(leaves(cx), shown);
    // Without a placement the session gets its own tab.
    show("f", json!({"kind":"session","id":tasks[3]}), cx).unwrap();
    assert_eq!(leaves(cx), shown);

    // The Bot's own chat gives a file somewhere to open.
    let focus = call(&s, "g", "workspace.focus", json!({"paneId":chat}), cx);
    focus.try_recv().unwrap().unwrap();
    std::fs::write(Path::new(&s.project).join("one.log"), "one").unwrap();
    std::fs::write(Path::new(&s.project).join("two.log"), "two").unwrap();
    let file = |path: &str, target: i64| json!({"kind":"file","path":path,"placement":"down","targetPaneId":target});
    let first = show("h", file("one.log", chat), cx).unwrap()["paneId"]
        .as_i64()
        .unwrap();
    assert!(leaves(cx).iter().any(|leaf| leaf.id == first));
    let again = show("i", file("two.log", first), cx).unwrap();
    assert_eq!(again["paneId"], first, "files beside one Bot share a pane");
}

#[test]
fn a_result_that_could_not_be_saved_is_saved_again() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let session = start(&s, "start", cx);
    s.manager.update(cx, |m, cx| {
        m.edit_tasks_for_test(
            &s.id,
            move |tasks| tasks.iter_mut().for_each(|task| task.result = None),
            cx,
        )
    });
    cx.run_until_parked();
    let fail = |error| locked(&s.store).unwrap().fail_setting_for_test(error);
    fail(Some(("bot-roster", "disk full")));
    s.manager.update(cx, |m, cx| {
        m.delivering_results.insert(s.id.clone());
        m.finish_task_for_test(&s.id, session, TaskOutcome::Done, "Build passes", cx);
    });
    cx.run_until_parked();
    assert!(record(&s, session, cx).result.is_none());
    fail(None);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(6));
    cx.run_until_parked();
    let result = record(&s, session, cx).result.unwrap();
    assert_eq!(result.outcome, TaskOutcome::Done);
    assert_eq!(result.summary, "Build passes");
}

#[test]
fn resetting_a_chat_tells_the_bot_that_was_waiting() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let id = s.id.clone();
    let saved = s.manager.update(cx, |m, cx| {
        m.shared_roster.update(cx, |shared, cx| {
            shared.update_roster(
                move |roster| {
                    let mut asker = roster.draft();
                    asker.name = "Asker".into();
                    let asker = roster.create(asker).unwrap().id.clone();
                    let bot = roster.get_mut(&id).unwrap();
                    bot.owe_answer("open".into(), &asker, 1);
                },
                cx,
            )
        })
    });
    cx.run_until_parked();
    saved.try_recv().unwrap().unwrap();
    s.window
        .update(cx, |_, window, cx| {
            s.manager
                .update(cx, |m, cx| m.reset_conversation(&s.id, window, cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_prompt_answer("Reset");
    cx.run_until_parked();
    let roster = bot::Roster::load(&locked(&s.store).unwrap()).unwrap();
    let bot = roster.get(&s.id).unwrap();
    assert_ne!(bot.session_id, Some(s.session));
    let (stage, answer) = bot.asks[0].pending_answer().unwrap();
    assert_eq!(stage, bot::AskState::Finished);
    assert!(answer.contains("reset this Bot’s chat"), "{answer}");
}

#[test]
fn a_session_never_starts_with_a_model_its_provider_does_not_have() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let roster = s.manager.read_with(cx, |m, _| m.shared_roster.clone());
    let pause = roster.update(cx, |r, cx| r.set_work_queue_paused(true, cx));
    cx.run_until_parked();
    pause.try_recv().unwrap().unwrap();
    let ticket = asked(
        &s,
        "ticket",
        "tasks.create",
        json!({"title":"Fix the heading"}),
        cx,
    )
    .try_recv()
    .unwrap()
    .unwrap();
    s.manager.update(cx, |m, cx| {
        m.chats[&s.id].update(cx, |chat, _| {
            chat.offer_models_for_test(&["gpt-6.1-terra", "gpt-6-luna", "gpt-5.6-luna"])
        })
    });
    let mut launch = |request: &str, model: &str| {
        let input =
            json!({"ticket":ticket["id"],"title":"Fix","instructions":"Fix it","model":model});
        asked(&s, request, "sessions.start", input, cx)
            .try_recv()
            .unwrap()
    };
    let refused = launch("unclear", "luna").unwrap_err();
    assert!(refused.contains("gpt-6-luna, gpt-5.6-luna"), "{refused}");
    assert!(
        launch("unknown", "sol")
            .unwrap_err()
            .contains("gpt-6.1-terra")
    );
    let started = launch("short", "Terra").unwrap()["id"].as_i64().unwrap();
    let settings = locked(&s.store)
        .unwrap()
        .agent_preferences(started)
        .unwrap()
        .unwrap();
    assert_eq!(settings.model.as_deref(), Some("gpt-6.1-terra"));
}

#[test]
fn bot_settings_hides_a_web_page_open_beside_the_chat() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let path = Path::new(&s.project).join("index.html");
    std::fs::write(&path, "<h1>Films</h1>").unwrap();
    s.window
        .update(cx, |shell, window, cx| {
            shell.open_file_for_test(
                crate::file_tools::file_pane::FileTab {
                    cwd: s.project.clone(),
                    path: path.to_string_lossy().into_owned(),
                },
                window,
                cx,
            )
        })
        .unwrap();
    cx.run_until_parked();
    let covered = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        s.window
            .update(cx, |shell, _, cx| shell.preview_covered_for_test(cx))
            .unwrap()
    };
    // A new Bot starts with its settings open.
    s.manager.update(cx, |m, cx| {
        m.settings = None;
        cx.notify();
    });
    assert!(!covered(cx));
    s.manager
        .update(cx, |m, cx| m.show_settings_section("general", cx));
    assert!(covered(cx));
    s.manager.update(cx, |m, cx| {
        m.settings = None;
        cx.notify();
    });
    assert!(!covered(cx));
}

#[test]
fn the_sidebar_lists_a_bots_running_sessions_until_they_finish() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let roster = s.manager.read_with(cx, |m, _| m.shared_roster.clone());
    let pause = roster.update(cx, |r, cx| r.set_work_queue_paused(true, cx));
    cx.run_until_parked();
    pause.try_recv().unwrap().unwrap();
    let ids: Vec<_> = ["a", "b", "c", "d", "e"]
        .map(|name| start(&s, name, cx))
        .into();
    s.manager.update(cx, |m, cx| {
        m.settings = None;
        cx.notify();
    });
    let (window, more) = (s.window, format!("bot-more-{}", s.id));
    let seen = |cx: &mut TestAppContext, id: &str| {
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(vorkui::size(px(1200.), px(900.)));
        visual.run_until_parked();
        visual.debug_bounds(&id.to_owned().leak()[..])
    };
    let row = |id: i64| format!("bot-session-{id}");
    assert!(
        seen(cx, &row(ids[0])).is_none(),
        "a queued session is not at work"
    );

    // The oldest leads, whatever order they were recorded in.
    let edit = |cx: &mut TestAppContext, change: fn(usize, &mut vorkspace_core::bot::BotTask)| {
        s.manager.update(cx, |m, cx| {
            m.edit_tasks_for_test(
                &s.id,
                move |tasks| tasks.iter_mut().enumerate().for_each(|(i, t)| change(i, t)),
                cx,
            )
        });
        cx.run_until_parked();
    };
    edit(cx, |i, task| {
        task.queued_prompt = None;
        task.started_at = 1_000 - i as u64;
    });
    let (fifth, fourth) = (
        seen(cx, &row(ids[4])).unwrap(),
        seen(cx, &row(ids[3])).unwrap(),
    );
    assert!(fifth.bottom() <= fourth.top());
    assert!(seen(cx, &row(ids[2])).is_some());
    assert!(seen(cx, &row(ids[1])).is_none() && seen(cx, &more).is_some());

    // One that needs an answer comes first, even past the limit.
    roster.update(cx, |r, cx| {
        let live = LiveTask {
            needs_you: true,
            detail: String::new(),
            steps: None,
        };
        r.publish_task(ids[0], live, cx);
    });
    s.manager.update(cx, |_, cx| cx.emit(RailTicked));
    assert!(seen(cx, &row(ids[0])).unwrap().bottom() <= seen(cx, &row(ids[4])).unwrap().top());

    let target = seen(cx, &row(ids[4])).unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.simulate_click(target.center(), Default::default());
    visual.run_until_parked();
    window
        .update(cx, |shell, _, _| {
            assert_eq!(shell.workspace.active, Some(ids[4]))
        })
        .unwrap();

    window
        .update(cx, |shell, _, cx| shell.toggle_rail_for_test(cx))
        .unwrap();
    assert!(seen(cx, "rail-bot-running").is_some());
    assert!(seen(cx, &row(ids[4])).is_none());
    window
        .update(cx, |shell, _, cx| shell.toggle_rail_for_test(cx))
        .unwrap();

    edit(cx, |_, task| {
        task.result = Some(TaskResult {
            outcome: TaskOutcome::Done,
            finished_at: 2_000,
            summary: "Done".into(),
            end_row: None,
            history_revision: None,
            batch: None,
            delivered: true,
        })
    });
    assert!(seen(cx, &row(ids[4])).is_none() && seen(cx, &more).is_none());
}

#[test]
fn the_sidebar_clock_runs_only_beside_running_sessions() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let roster = s.manager.read_with(cx, |m, _| m.shared_roster.clone());
    let pause = roster.update(cx, |r, cx| r.set_work_queue_paused(true, cx));
    cx.run_until_parked();
    pause.try_recv().unwrap().unwrap();
    start(&s, "held", cx);
    let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
    let _ticked = cx.update(|cx| {
        let ticks = ticks.clone();
        cx.subscribe(&s.manager, move |_, _: &RailTicked, _| {
            ticks.set(ticks.get() + 1)
        })
    });
    let pass = |cx: &mut TestAppContext, minutes: u64| {
        for _ in 0..minutes {
            cx.run_until_parked();
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(60));
            cx.run_until_parked();
        }
    };
    pass(cx, 3);
    assert_eq!(ticks.get(), 0, "waiting work keeps the app idle");
    s.manager.update(cx, |m, cx| {
        m.edit_tasks_for_test(&s.id, |tasks| tasks[0].queued_prompt = None, cx)
    });
    pass(cx, 2);
    assert_eq!(ticks.get(), 2);
}
