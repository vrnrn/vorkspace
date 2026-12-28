use super::*;
use vorkspace_core::bot::TaskOutcome;

fn start(s: &Setup, request: &str, cx: &mut TestAppContext) -> i64 {
    let reply = call(
        s,
        request,
        "tasks.start",
        json!({"title":"Check the build","instructions":"Run the build and report"}),
        cx,
    );
    let result = reply.try_recv().unwrap().unwrap();
    assert_eq!(result["status"], "working");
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
    let refused = call(
        &s,
        "elsewhere",
        "tasks.start",
        json!({"title":"Escape","instructions":"Look around","project":"/etc"}),
        cx,
    );
    assert!(refused.try_recv().unwrap().is_err());
    let foreign = call(&s, "foreign", "tasks.read", json!({"id":s.session}), cx);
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
    let stopped = call(&s, "stop", "tasks.stop", json!({"id":session}), cx);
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
    let beside = |id: i64, placement: &str, target: i64| json!({"kind":"task","id":id,"placement":placement,"targetPaneId":target});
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
    for (request, kind) in [("e", "task"), ("missing-session", "session")] {
        let missing = show(request, json!({"kind":kind,"id":999_999}), cx);
        assert_eq!(
            missing.unwrap_err(),
            "No such session in this folder. Check the session ID and folder."
        );
        assert_eq!(leaves(cx), shown);
    }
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
