use super::*;
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn bot(id: &str, project: &str) -> Bot {
    Bot {
        id: id.into(),
        name: id.into(),
        projects: vec![project.into()],
        ..Bot::default()
    }
}

fn assign(bot: &mut Bot, main: &str, request: &str) {
    bot.owe_answer(request.into(), main, 1);
    bot.asks.last_mut().unwrap().main_assignment = true;
}

#[test]
fn membership_requires_explicit_main_links_and_project_access() {
    let main = bot("chief", "/project");
    let mut created = bot("created", "/project");
    created.created_by = Some(main.id.clone());
    let mut reused = bot("reused", "/project");
    assign(&mut reused, &main.id, "current-assignment");
    let outsider = bot("outsider", "/project");
    let mut ordinary_peer = bot("ordinary-peer", "/project");
    ordinary_peer.owe_answer("ordinary".into(), &main.id, 1);
    let mut elsewhere = bot("elsewhere", "/other");
    elsewhere.created_by = Some(main.id.clone());
    let mut another_chief = bot("another-chief", "/project");
    another_chief.created_by = Some("other-main".into());
    assign(&mut another_chief, "other-main", "other-request");
    let mut unnamed = bot("unnamed", "/project");
    unnamed.name = " ".into();
    unnamed.created_by = Some(main.id.clone());
    let mut roster = Roster::default();
    roster.bots = vec![
        main.clone(),
        created,
        reused,
        outsider,
        ordinary_peer,
        elsewhere,
        another_chief,
        unnamed,
    ];
    let ids = participants(&roster, &main, "/project")
        .iter()
        .map(|bot| bot.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["created", "reused"]);
    assert!(participants(&roster, &main, "/other").is_empty());
}

#[test]
fn created_members_remain_after_delivery_and_reused_members_only_while_assigned() {
    let main = bot("chief", "/project");
    let mut created = bot("created", "/project");
    created.created_by = Some(main.id.clone());
    assign(&mut created, &main.id, "created-work");
    created.answer_ask("created-work", None, "The check failed, see the report.");
    assert_eq!(
        Status::for_bot(&created, &main.id, "idle"),
        Status::ReportPending
    );
    created.answer_received("created-work", AskState::Finished);
    assert!(created.asks.is_empty());
    assert!(member(&created, &main, "/project"));
    assert_eq!(Status::for_bot(&created, &main.id, "idle"), Status::Idle);
    let mut reused = bot("reused", "/project");
    assign(&mut reused, &main.id, "reused-work");
    assert!(member(&reused, &main, "/project"));
    reused.answer_ask("reused-work", None, "Evidence saved.");
    reused.answer_received("reused-work", AskState::Finished);
    assert!(!member(&reused, &main, "/project"));
}

#[test]
fn live_attention_and_work_take_priority_over_delivery_without_claiming_success() {
    let mut member = bot("compiler", "/project");
    assign(&mut member, "chief", "build-check");
    assert_eq!(Status::for_bot(&member, "chief", "idle"), Status::Idle);
    assert_eq!(
        Status::for_bot(&member, "chief", "working"),
        Status::Working
    );
    member.asks[0].state = AskState::Finished;
    assert_eq!(Status::for_bot(&member, "chief", "idle"), Status::Idle);
    member.asks[0].answer = Some("Build failed before the tests could run.".into());
    assert_eq!(
        Status::for_bot(&member, "chief", "idle"),
        Status::ReportPending
    );
    assert_eq!(
        Status::for_bot(&member, "chief", "working"),
        Status::Working
    );
    assert_eq!(
        Status::for_bot(&member, "chief", "needs-you"),
        Status::NeedsYou
    );
    assert_eq!(Status::for_bot(&member, "other-main", "idle"), Status::Idle);
}

#[test]
fn team_scope_uses_an_assigned_current_project_then_the_main_bots_primary_project() {
    let mut main = bot("chief", "/primary");
    main.projects.push("/current".into());
    assert_eq!(team_project(&main, "/current"), Some("/current"));
    assert_eq!(team_project(&main, "/unrelated"), Some("/primary"));
    assert_eq!(team_project(&main, ""), Some("/primary"));
    main.projects.clear();
    assert_eq!(team_project(&main, "/current"), None);
}

fn fixture(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    vorkspace_ui::clock::use_test_clock(cx);
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let project = store
        .database_path()
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut roster = Roster::default();
    for (id, specialty, creator) in [
        ("chief", "", None),
        ("compiler", "Rust implementation and tests", Some("chief")),
        ("designer", "Native interaction and layout", Some("chief")),
        ("outsider", "An unrelated specialist", None),
    ] {
        let session = store.create("codex", &project).unwrap().id;
        let mut member = bot(id, &project);
        member.specialty = specialty.into();
        member.created_by = creator.map(str::to_owned);
        member.session_id = Some(session);
        roster.bots.push(member);
        roster.hidden_sessions.push(session);
    }
    roster.save(&store).unwrap();
    let compiler = roster.bots[1].session_id.unwrap();
    let designer = roster.bots[2].session_id.unwrap();
    let summaries = store.sessions().unwrap();
    let mut workspace = Workspace {
        project: project.clone(),
        main_bot: Some("chief".into()),
        ..Workspace::default()
    };
    workspace.add_project(&project);
    let saved = serde_json::to_string(&workspace).unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    Arc::new(Mutex::new(store)),
                    summaries,
                    project,
                    Some(saved),
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    (window, compiler, designer)
}

fn has(visual: &mut VisualTestContext, selector: &str) -> bool {
    visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

#[test]
fn the_native_panel_shows_live_named_teammates_and_opens_only_the_clicked_existing_chat() {
    let cx = &mut TestAppContext::new();
    let (window, compiler, designer) = fixture(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1440.), px(900.)));
    let (manager, store, summaries) = window
        .update(visual, |shell, _, cx| {
            let manager = shell.bot_manager();
            let summaries = locked(&shell.store).unwrap().sessions().unwrap();
            assert!(manager.read(cx).notification_entity(compiler, cx).is_none());
            assert!(manager.read(cx).notification_entity(designer, cx).is_none());
            (manager, shell.store.clone(), summaries)
        })
        .unwrap();
    visual.update(|native, cx| manager.update(cx, |bots, cx| bots.open("chief", native, cx)));
    visual.run_until_parked();
    assert!(has(visual, "task-panel-teammates"));
    assert!(has(visual, "task-panel-teammate-compiler"));
    assert!(has(visual, "task-panel-teammate-designer"));
    assert!(has(visual, "task-panel-teammate-specialty-compiler"));
    assert!(!has(visual, "task-panel-teammate-outsider"));
    assert!(!has(visual, "rail-sessions-empty"));
    visual.update(|_, cx| {
        for session in [compiler, designer] {
            assert!(
                manager.read(cx).notification_entity(session, cx).is_none(),
                "listing a teammate must not open its chat"
            );
            let summary = summaries
                .iter()
                .find(|summary| summary.id == session)
                .unwrap()
                .clone();
            let chat = cx.new_entity(|cx| Conversation::new(summary, store.clone(), cx));
            manager.update(cx, |bots, cx| {
                bots.bind_test_chat(session, chat.clone(), cx)
            });
            chat.update(cx, |chat, cx| {
                chat.set_running_for_test(true);
                cx.emit(SessionChanged::Attention);
                cx.notify();
            });
        }
    });
    visual.run_until_parked();
    assert!(has(visual, "task-panel-teammate-status-compiler-working"));
    assert!(has(visual, "task-panel-teammate-status-designer-working"));
    visual.update(|_, cx| {
        let chat = manager.read(cx).notification_entity(compiler, cx).unwrap();
        chat.update(cx, |chat, cx| {
            chat.request_approval_for_test("review-budget", "Review the action");
            cx.emit(SessionChanged::Attention);
            cx.notify();
        });
    });
    visual.run_until_parked();
    assert!(has(visual, "task-panel-teammate-status-compiler-needs-you"));
    for _ in 0..2 {
        let row = visual.debug_bounds("task-panel-teammate-designer").unwrap();
        visual.simulate_click(row.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace_bot_context().as_deref(), Some("designer"));
                assert_eq!(shell.workspace.tabs.len(), 2);
                assert_eq!(
                    locked(&shell.store).unwrap().sessions().unwrap().len(),
                    summaries.len()
                );
            })
            .unwrap();
        assert!(!has(visual, "task-panel-teammates"));
        visual.update(|native, cx| manager.update(cx, |bots, cx| bots.open("chief", native, cx)));
        visual.run_until_parked();
    }
}
