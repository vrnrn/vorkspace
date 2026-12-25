use super::*;
use vorkspace_core::bot::{TaskOutcome, tasks as core_tasks};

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
fn the_saved_result_message_reads_as_rows_not_as_its_envelope() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let mut task = vorkspace_core::bot::BotTask {
        session: 9,
        title: "Check".into(),
        started_at: 0,
        result: None,
    };
    task.result = Some(vorkspace_core::bot::TaskResult {
        outcome: TaskOutcome::Done,
        finished_at: 5_000,
        summary: "Fine".into(),
        delivered: true,
    });
    let prompt = core_tasks::prompt(&[(&task, "All fine".into())], &[]).unwrap();
    let chat = s.manager.update(cx, |m, cx| {
        let chat = m.chat().unwrap();
        chat.update(cx, |chat, cx| {
            chat.bot_post_reports(
                &[
                    ("user", "Check it"),
                    ("bot-system", &prompt),
                    ("assistant", "It is fine"),
                ],
                cx,
            )
            .unwrap();
        });
        chat
    });
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1440.), px(900.)));
    visual.run_until_parked();
    assert!(chat.read_with(visual, |chat, _| chat.summary.has_messages));
    assert!(visual.debug_bounds("bot-task-result-9").is_some());
}
