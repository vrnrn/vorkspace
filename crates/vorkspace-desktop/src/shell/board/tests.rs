use super::*;

#[test]
fn opening_an_earlier_dependency_removes_a_navigation_loop() {
    let mut work = WorkPages {
        page: 3,
        ..Default::default()
    };
    let a = Detail::Ticket("T-1".into());
    let b = Detail::Ticket("T-2".into());
    work.scroll.set_offset(vorkui::point(px(0.), px(-320.)));
    work.visit(a.clone());
    assert_eq!(work.page, 0);
    work.visit(b);
    work.visit(a.clone());
    assert!(work.path().eq([&a]));
    work.back();
    assert_eq!(work.path().count(), 0);
    assert_eq!(work.page, 3);
    assert_eq!(work.scroll.offset().y, px(-320.));
}

use crate::shell::home::tests::click;
use vorkspace_core::{bot::Roster, store::Store};
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn work_window(cx: &mut TestAppContext) -> (WindowHandle<Shell>, String) {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let folder = store
        .database_path()
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    store.initialize_main_bot(Some(&folder)).unwrap();
    let mut roster = Roster::load(&store).unwrap();
    let mut coworker = roster.draft();
    coworker.name = "River".into();
    let id = roster.create(coworker).unwrap().id.clone();
    roster.save(&store).unwrap();
    let mut state = Workspace {
        main_bot: Some(roster.bots[0].id.clone()),
        project: folder.clone(),
        ..Workspace::default()
    };
    state.add_project(&folder);
    state.preferences.ui_scale = 80;
    let saved = serde_json::to_string(&state).unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(Arc::new(Mutex::new(store)), vec![], folder, Some(saved), cx)
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    (window, id)
}

#[test]
fn returning_from_home_keeps_the_last_view_and_owner_shortcuts_stay_scoped() {
    let cx = &mut TestAppContext::new();
    let (win, owner) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    for (mode, button) in [
        (View::Board, "work-view-Board"),
        (View::Epics, "work-view-Epics"),
        (View::List, "work-view-List"),
    ] {
        click(visual, button);
        click(visual, "rail-home");
        click(visual, "rail-board");
        win.update(visual, |shell, window, cx| {
            assert_eq!(shell.pages.board.view, mode);
            shell.show_board(Some(owner.clone()), window, cx);
            assert_eq!(shell.pages.board.filters.owner.as_ref(), Some(&owner));
            assert_ne!(shell.pages.board.view, View::Epics);
        })
        .unwrap();
        visual.run_until_parked();
        click(visual, "rail-board");
        win.update(visual, |shell, _, _| {
            assert_eq!(shell.pages.board.view, mode);
            assert!(shell.pages.board.filters.owner.is_none());
        })
        .unwrap();
    }
}

#[test]
fn unrelated_roster_publications_and_hidden_tabs_skip_board_reads() {
    let cx = &mut TestAppContext::new();
    let (win, _) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    let shared = win
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.pages.board.reads, 1);
            shell.app_core.read(cx).bot_roster.clone()
        })
        .unwrap();
    for _ in 0..20 {
        shared.update(visual, |_, cx| cx.notify());
        visual.run_until_parked();
    }
    let setting = shared.update(visual, |roster, cx| roster.set_execution_limit(true, 2, cx));
    visual.run_until_parked();
    setting.try_recv().unwrap().unwrap();
    win.update(visual, |shell, _, cx| {
        assert_eq!(shell.pages.board.reads, 1);
        for _ in 0..50 {
            shell.refresh_board(cx);
        }
    })
    .unwrap();
    visual.run_until_parked();
    win.update(visual, |shell, _, _| assert_eq!(shell.pages.board.reads, 3))
        .unwrap();
    shared.update(visual, |_, cx| cx.emit(crate::bots::BoardChanged));
    visual.run_until_parked();
    win.update(visual, |shell, _, _| assert_eq!(shell.pages.board.reads, 4))
        .unwrap();
    click(visual, "rail-home");
    shared.update(visual, |_, cx| cx.emit(crate::bots::WorkChanged));
    visual.run_until_parked();
    win.update(visual, |shell, _, _| assert_eq!(shell.pages.board.reads, 4))
        .unwrap();
}

#[test]
fn create_an_epic_assign_a_task_and_log_progress_without_starting_a_session() {
    let cx = &mut TestAppContext::new();
    let (win, owner) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1320.), px(1040.)));
    visual.run_until_parked();
    click(visual, "home-all-tasks");
    click(visual, "work-view-Epics");
    click(visual, "work-create");
    visual.simulate_input("Improve offline editing");
    visual.run_until_parked();
    click(visual, "work-save");
    win.update(visual, |shell, _, _| {
        assert_eq!(
            shell.pages.board.path().cloned().collect::<Vec<_>>(),
            [Detail::Epic("E-1".into())],
            "{:?}",
            shell.pages.board.error
        );
    })
    .unwrap();
    click(visual, "work-create");
    visual.simulate_input("Persist edits during a disconnect");
    visual.run_until_parked();
    click(visual, &format!("work-edit-Owner-{owner}"));
    click(visual, "work-edit-Priority-high");
    click(visual, "work-save");
    click(visual, "work-note");
    visual.simulate_input("Keep a copy until the server confirms the edit.");
    visual.run_until_parked();
    click(visual, "work-save");
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        let board = db.work_board().unwrap();
        assert_eq!(board.epics[0].title, "Improve offline editing");
        assert_eq!(board.tickets.len(), 1);
        assert!(
            board.tickets[0].log.is_empty(),
            "a list never reads history"
        );
        let ticket = &db.ticket("T-1").unwrap();
        assert_eq!(ticket.owner, owner);
        assert_eq!(ticket.epic.as_deref(), Some("E-1"));
        assert_eq!(ticket.status, Status::Todo);
        assert_eq!(ticket.priority, Priority::High);
        assert!(ticket.sessions.is_empty());
        assert_eq!(
            ticket.log.last().unwrap().text,
            "Keep a copy until the server confirms the edit."
        );
        assert!(db.sessions().unwrap().is_empty());
        assert!(shell.sessions.is_empty());
        assert_eq!(
            shell.pages.board.path().cloned().collect::<Vec<_>>(),
            [Detail::Epic("E-1".into()), Detail::Ticket("T-1".into())]
        );
    })
    .unwrap();
    click(visual, "work-back");
    assert!(visual.debug_bounds("work-ticket-T-1").is_some());
    click(visual, "rail-board");
    click(visual, "work-view-Board");
    click(visual, "work-filter-priority");
    click(visual, "work-filter-priority-urgent");
    assert!(visual.debug_bounds("work-ticket-T-1").is_none());
    click(visual, "work-clear-filters");
    click(visual, "work-ticket-T-1");
    click(visual, "work-edit");
    click(visual, "work-edit-Status-in-review");
    click(visual, "work-save");
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        let ticket = db.ticket("T-1").unwrap();
        assert_eq!(ticket.status, Status::InReview);
        assert_eq!(ticket.log.len(), 3);
        assert_eq!(ticket.log[2].text, "To do → In review");
        assert!(db.sessions().unwrap().is_empty());
    })
    .unwrap();
}

#[test]
fn visible_work_updates_cannot_overwrite_an_open_draft_and_old_edits_fail_safely() {
    let cx = &mut TestAppContext::new();
    let (win, _) = work_window(cx);
    win.update(cx, |shell, _, _| {
        locked(&shell.store)
            .unwrap()
            .edit_work(
                "tasks.create",
                &json!({"title":"Save the edit","criteria":["First line\nSecond line"]}),
            )
            .unwrap();
    })
    .unwrap();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    click(visual, "work-edit");
    visual.simulate_input(" before closing");
    visual.run_until_parked();
    win.update(visual, |shell, _, cx| {
        locked(&shell.store)
            .unwrap()
            .edit_work(
                "tasks.update",
                &json!({"id":"T-1","title":"Newer decision","priority":"urgent"}),
            )
            .unwrap();
        shell
            .app_core
            .read(cx)
            .bot_roster
            .clone()
            .update(cx, |_, cx| cx.emit(crate::bots::WorkChanged));
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("work-newer-version").is_some());
    click(visual, "work-keep-edits");
    // A second write can arrive just before the next publication. The
    // storage revision still protects that race and keeps the draft.
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        assert_eq!(db.ticket("T-1").unwrap().title, "Newer decision");
        db.edit_work(
            "tasks.update",
            &json!({"id":"T-1","description":"Keep both drafts"}),
        )
        .unwrap();
    })
    .unwrap();
    click(visual, "work-save");
    win.update(visual, |shell, _, _| {
        assert!(
            shell
                .pages
                .board
                .error
                .as_ref()
                .is_some_and(|s| s.contains("changed"))
        );
        assert!(shell.pages.board.edit.is_some());
        let db = locked(&shell.store).unwrap();
        assert_eq!(db.ticket("T-1").unwrap().title, "Newer decision");
        assert!(db.sessions().unwrap().is_empty());
    })
    .unwrap();
    click(visual, "work-keep-edits");
    click(visual, "work-save");
    win.update(visual, |shell, _, _| {
        assert!(shell.pages.board.edit.is_none());
        let ticket = locked(&shell.store).unwrap().ticket("T-1").unwrap();
        assert_eq!(ticket.title, "Save the edit before closing");
        assert_eq!(ticket.priority, Priority::Urgent);
        assert_eq!(ticket.description, "Keep both drafts");
        assert_eq!(ticket.criteria, ["First line\nSecond line"]);
    })
    .unwrap();
    click(visual, "rail-home");
    win.update(visual, |shell, _, _| {
        assert!(!shell.pages.board.visible);
        assert!(shell.pages.board.read.is_none());
        assert!(shell.pages.board.data.is_none());
    })
    .unwrap();
}

#[test]
fn session_browser_visits_a_conversation_without_creating_a_task_or_an_extra_chat() {
    let cx = &mut TestAppContext::new();
    let (win, first, _) = crate::shell::tests::window_with_scale(cx, 80);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-tasks");
    assert!(visual.debug_bounds("all-sessions").is_some());
    click(visual, &format!("sessions-row-{first}"));
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, Some(first));
        assert!(shell.app_pane_id(&AppPane::Sessions).is_some());
        let db = locked(&shell.store).unwrap();
        assert_eq!(db.sessions().unwrap().len(), 2);
        assert!(db.work_board().unwrap().tickets.is_empty());
    })
    .unwrap();
}

#[test]
fn sessions_keeps_the_scroll_position_across_the_loading_frame() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = crate::shell::home::tests::work_window(cx, 18);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1170.), px(670.)));
    click(visual, "rail-tasks");
    let scroll = win
        .update(visual, |shell, _, _| {
            shell.pages.board.sessions.scroll.clone()
        })
        .unwrap();
    scroll.set_offset(vorkui::point(px(0.), px(-240.)));
    visual.refresh().unwrap();
    let position = scroll.offset();
    assert!(position.y < px(0.));
    click(visual, "rail-home");
    win.update(visual, |shell, window, cx| {
        shell.show_sessions(window, cx);
        assert!(shell.pages.board.data.is_none());
    })
    .unwrap();
    // Draw the loading frame before the pending database read can finish.
    visual.refresh().unwrap();
    assert_eq!(scroll.offset(), position);
    visual.run_until_parked();
    assert_eq!(scroll.offset(), position);
}

#[test]
fn a_damaged_ticket_leaves_direct_chats_and_working_sessions_available() {
    let cx = &mut TestAppContext::new();
    let (win, chat, worker) = crate::shell::home::tests::work_window(cx, 1);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    win.update(visual, |shell, _, _| {
        locked(&shell.store)
            .unwrap()
            .save_setting("work/ticket/T-1", "broken")
            .unwrap();
    })
    .unwrap();
    click(visual, "rail-tasks");
    assert!(visual.debug_bounds("board-retry").is_some());
    for id in [worker, chat] {
        assert!(
            visual.debug_bounds(&format!("sessions-row-{id}")).is_some(),
            "missing {id}"
        );
    }
}

#[test]
fn original_request_opens_the_exact_cold_history_without_restoring_folder_access() {
    use vorkspace_core::bot::RequestOrigin;
    let cx = &mut TestAppContext::new();
    let (win, _) = work_window(cx);
    let session = win
        .update(cx, |shell, _, _| {
            let db = locked(&shell.store).unwrap();
            let id = db.create("codex", "/work/retired").unwrap().id;
            db.deliver_test_prompt(id, 0, "merge-drafts", "Keep both edits on reconnect.")
                .unwrap();
            db.edit_work("tasks.create", &json!({"title":"Merge edits"}))
                .unwrap();
            shell.workspace.apply_filesystem(&["/work/current".into()]);
            id
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    for message_id in ["removed", "merge-drafts"] {
        win.update(visual, |shell, _, cx| {
            let ticket = &mut shell.pages.board.data.as_mut().unwrap().tickets[0];
            ticket.origin = Some(RequestOrigin {
                session,
                message_id: message_id.into(),
            });
            cx.notify();
        })
        .unwrap();
        visual.run_until_parked();
        click(visual, "work-origin");
        win.update(visual, |shell, _, _| {
            if message_id == "removed" {
                assert!(shell.on_work_page(AppPane::Board));
                assert!(shell.pages.board.error.is_some());
            } else {
                assert_eq!(shell.workspace.active, Some(session));
                assert!(shell.pages.board.error.is_none());
            }
            assert!(!shell.workspace.shared_folder("/work/retired"));
            assert_eq!(shell.workspace.projects, ["/work/current"]);
        })
        .unwrap();
    }
}

/// Seed ordinary provider histories, plus two working sessions that reported
/// to the same ticket. Every projection and link uses the production store.
fn populated(cx: &mut TestAppContext) -> (WindowHandle<Shell>, i64, i64) {
    populated_store(cx, std::path::Path::new(":memory:"), false)
}

fn populated_store(
    cx: &mut TestAppContext,
    path: &std::path::Path,
    reopen: bool,
) -> (WindowHandle<Shell>, i64, i64) {
    use vorkspace_core::bot::{BotTask, TaskOutcome, TaskResult};
    let mut db = Store::test(path).unwrap();
    let cwd = db
        .database_path()
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    db.initialize_main_bot(Some(&cwd)).unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let chief = roster.bots[0].id.clone();
    let mut bot = roster.draft();
    bot.name = "River".into();
    let owner = roster.create(bot).unwrap().id.clone();
    roster.save(&db).unwrap();
    db.edit_work("epics.create",&json!({"title":"Offline editing","description":"Keep drafts intact across disconnects, restarts and device changes."})).unwrap();
    for (title, status, priority) in [
        ("Resolve concurrent edits", "in-review", "high"),
        ("Expose save status in the editor", "todo", "normal"),
        ("Retain draft history across restarts", "done", "normal"),
        (
            "Reconcile offline edits on reconnect",
            "in-progress",
            "high",
        ),
        (
            "Avoid running suggestions on stale edits",
            "blocked",
            "normal",
        ),
        ("Keep document previews in sync", "in-progress", "normal"),
        ("Show conflicting changes side by side", "todo", "low"),
        ("Restore the active document on launch", "done", "normal"),
    ] {
        let (_,id)=db.edit_work_item("tasks.create",&json!({"title":title,"owner":if priority=="high"{&owner}else{&chief},"epic":"E-1","priority":priority})).unwrap();
        db.edit_work("tasks.update", &json!({"id":id,"status":status}))
            .unwrap();
    }
    db.edit_work("tasks.update",&json!({"id":"T-4","description":"Restore the latest local edits after a network interruption. Keep remote updates visible while the copy is merging.","dependencies":["T-3"],"criteria":["No edits are lost during reconnect.","The local copy stays available if the server rejects the update."]})).unwrap();
    let mut ids = vec![];
    for (provider, title, summary) in [
        (
            "codex",
            "Check the document history",
            "Found a missing check on the saved revision.\n• [document.rs](/Users/example/Work/editor/src/document.rs)",
        ),
        (
            "claude",
            "Test overlapping edits",
            "Verified the two-client case in [merge.rs](/Users/example/Work/editor/src/merge.rs). Added regression coverage.",
        ),
    ] {
        let session = db.create(provider, &cwd).unwrap();
        db.title(session.id, title).unwrap();
        db.write_rows(
            session.id,
            0,
            &[vorkspace_core::transcript::Row {
                role: "assistant".into(),
                text: summary.into(),
                first: true,
                sent_at: None,
            }],
        )
        .unwrap();
        let now = vorkspace_core::time::now_ms();
        roster.get_mut(&owner).unwrap().tasks.push(BotTask {
            ticket: Some("T-4".into()),
            session: session.id,
            title: title.into(),
            started_at: now,
            request_origin: None,
            queued_prompt: None,
            message_id: None,
            peer_request: None,
            peer_hop: 0,
            result: Some(TaskResult {
                outcome: TaskOutcome::Done,
                finished_at: now,
                summary: summary.into(),
                end_row: None,
                history_revision: None,
                batch: None,
                delivered: true,
            }),
        });
        ids.push(session.id);
    }
    roster.save(&db).unwrap();
    let sessions = if reopen {
        drop(db);
        db = Store::test(path).unwrap();
        // Simulate a window whose history index hasn't arrived yet.
        vec![]
    } else {
        db.sessions().unwrap()
    };
    let mut state = Workspace {
        main_bot: Some(chief),
        project: cwd.clone(),
        ..Workspace::default()
    };
    state.add_project(&cwd);
    state.preferences.ui_scale = 80;
    state.task_panel_open = false;
    state.sidebar_visible = false;
    let saved = serde_json::to_string(&state).unwrap();
    let win = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(Arc::new(Mutex::new(db)), sessions, cwd, Some(saved), cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    (win, ids[0], ids[1])
}

#[test]
fn work_log_reopens_the_original_history_from_disk_before_the_session_index_arrives() {
    let temp = tempfile::tempdir().unwrap();
    let cx = &mut TestAppContext::new();
    let (win, _, id) = populated_store(cx, &temp.path().join("db.sqlite"), true);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1320.), px(1140.)));
    click(visual, "rail-board");
    click(visual, "work-ticket-T-4");
    let index = win
        .update(visual, |shell, _, _| {
            let ticket = locked(&shell.store).unwrap().ticket("T-4").unwrap();
            assert!(shell.directory.get(id).is_none());
            assert!(!shell.sessions.contains_key(&id));
            let index = ticket
                .log
                .iter()
                .position(|entry| entry.session == Some(id))
                .unwrap();
            let entry = &ticket.log[index];
            assert!(entry.text.contains("[merge.rs](/Users/"));
            let event = activity::session_event(entry, None).unwrap();
            assert_eq!(
                event.preview.as_deref(),
                Some("Verified the two-client case in merge.rs.")
            );
            index
        })
        .unwrap();
    click(visual, &format!("work-log-session-{index}"));
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, Some(id));
        assert!(shell.sessions.contains_key(&id));
        let store = locked(&shell.store).unwrap();
        assert_eq!(store.sessions().unwrap().len(), 2);
        assert!(
            store.ticket("T-4").unwrap().log[index]
                .text
                .contains("[merge.rs](/Users/")
        );
    })
    .unwrap();
}

#[test]
fn a_ticket_link_while_editing_waits_for_save_or_cancel_and_keeps_the_draft() {
    for save in [false, true] {
        let cx = &mut TestAppContext::new();
        let (win, session, _) = populated(cx);
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        visual.simulate_resize(vorkui::size(px(1320.), px(1020.)));
        click(visual, "rail-board");
        click(visual, "work-ticket-T-2");
        click(visual, "work-edit");
        click(visual, "work-field-description");
        visual.simulate_input("Show the timestamp after a save.");
        visual.run_until_parked();
        click(visual, "rail-tasks");
        click(visual, &format!("sessions-task-{session}"));
        assert!(visual.debug_bounds("work-follow-link").is_some());
        assert!(visual.debug_bounds("work-field-description").is_some());
        click(visual, if save { "work-save" } else { "work-cancel" });
        assert!(visual.debug_bounds("work-follow-link").is_none());
        assert!(
            visual
                .debug_bounds(&format!("work-session-{session}"))
                .is_some()
        );
        win.update(visual, |shell, _, _| {
            assert_eq!(
                shell.pages.board.path().next_back(),
                Some(&Detail::Ticket("T-4".into()))
            );
            let db = locked(&shell.store).unwrap();
            assert_eq!(
                db.ticket("T-2").unwrap().description,
                if save {
                    "Show the timestamp after a save."
                } else {
                    ""
                }
            );
            assert!(
                db.ticket("T-4")
                    .unwrap()
                    .description
                    .starts_with("Restore the latest")
            );
        })
        .unwrap();
        click(visual, "work-back");
        win.update(visual, |shell, _, _| {
            assert_eq!(
                shell.pages.board.path().next_back(),
                Some(&Detail::Ticket("T-2".into()))
            );
        })
        .unwrap();
    }
}

#[test]
fn session_and_ticket_links_keep_both_providers_and_the_owners_main_conversation_separate() {
    let cx = &mut TestAppContext::new();
    let (win, a, b) = populated(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1320.), px(1020.)));
    click(visual, "rail-board");
    click(visual, "work-ticket-T-4");
    assert!(visual.debug_bounds(&format!("work-session-{a}")).is_some());
    assert!(visual.debug_bounds(&format!("work-session-{b}")).is_some());
    click(visual, &format!("work-session-{b}"));
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, Some(b));
        assert!(shell.app_pane_id(&AppPane::Board).is_some());
    })
    .unwrap();
    click(visual, "rail-tasks");
    click(visual, &format!("sessions-task-{a}"));
    click(visual, "work-dependency-T-3");
    click(visual, "work-back");
    win.update(visual, |shell, _, _| {
        assert_eq!(
            shell.pages.board.path().cloned().collect::<Vec<_>>(),
            [Detail::Ticket("T-4".into())]
        );
        assert_eq!(
            locked(&shell.store).unwrap().ticket("T-4").unwrap().status,
            Status::InProgress
        );
    })
    .unwrap();
    click(visual, &format!("work-session-{a}"));
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.workspace.active, Some(a));
        assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), 2);
    })
    .unwrap();
}

#[test]
#[ignore = "Requires Metal and VORKSPACE_FLUID_CAPTURE_DIR"]
fn board_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_FLUID_CAPTURE_DIR").unwrap());
    assert!(output.is_dir() && output.is_absolute());
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    let (window, _, _) = populated(&mut cx);
    for (width, height, size) in [
        (1240., 820., "wide"),
        (690., 640., "narrow"),
        (540., 620., "compact"),
    ] {
        cx.simulate_window_resize(window.into(), vorkui::size(px(width), px(height)));
        for name in ["list", "board", "detail", "editor", "epics", "sessions"] {
            {
                let visual = &mut VisualTestContext::from_window(window.into(), &mut cx);
                match name {
                    "list" => {
                        click(visual, "rail-board");
                        click(visual, "work-view-List");
                    }
                    "board" => click(visual, "work-view-Board"),
                    "detail" => click(visual, "work-ticket-T-4"),
                    "editor" => click(visual, "work-edit"),
                    "epics" => {
                        click(visual, "work-cancel");
                        click(visual, "rail-board");
                        click(visual, "work-view-Epics");
                    }
                    "sessions" => click(visual, "rail-tasks"),
                    _ => unreachable!(),
                }
            }
            vorkspace_ui::clock::settle_animations(window, &mut cx);
            cx.update_window(window.into(), |_, w, cx| {
                w.simulate_next_frame(cx);
                w.draw(cx);
                assert!((w.ui_scale() - 0.8).abs() < f32::EPSILON);
            })
            .unwrap();
            cx.capture_screenshot(window.into())
                .unwrap()
                .save(output.join(format!("tasks-{name}-{size}.png")))
                .unwrap();
        }
    }
}

#[test]
fn a_task_can_open_folder_settings_without_sending_or_losing_its_place() {
    let cx = &mut TestAppContext::new();
    let (win, owner) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let folder = win
        .update(visual, |shell, _, cx| {
            locked(&shell.store)
                .unwrap()
                .edit_work(
                    "tasks.create",
                    &json!({"title":"Check recovery","owner":owner}),
                )
                .unwrap();
            let folder = shell.workspace.projects[0].clone();
            shell.change_folders(vec![], Some(folder.clone()), cx);
            folder
        })
        .unwrap();
    visual.run_until_parked();
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    assert!(visual.debug_bounds("work-start").is_none());
    click(visual, "work-start-folder");
    assert!(visual.debug_bounds("settings-add-folders").is_some());
    win.update(visual, |shell, _, cx| {
        assert!(shell.workspace.projects.is_empty());
        shell.change_folders(vec![folder.into()], None, cx);
    })
    .unwrap();
    visual.run_until_parked();
    win.update(visual, |shell, window, cx| shell.close_settings(window, cx))
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("work-start").is_some());
    assert!(visual.debug_bounds("work-start-folder").is_none());
    win.update(visual, |shell, _, _| {
        let store = locked(&shell.store).unwrap();
        assert!(store.sessions().unwrap().is_empty());
        assert!(store.ticket("T-1").unwrap().sessions.is_empty());
        assert!(shell.pages.board.error.is_none());
    })
    .unwrap();
}

#[test]
fn waiting_tasks_explain_disabled_buttons_without_starting_or_finishing_work() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = populated(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    win.update(visual, |shell, _, _| {
        locked(&shell.store)
            .unwrap()
            .edit_work("tasks.update", &json!({"id":"T-2","dependencies":["T-1"]}))
            .unwrap();
    })
    .unwrap();
    click(visual, "rail-board");
    click(visual, "work-ticket-T-2");
    for action in ["work-start", "work-done"] {
        let bounds = visual.debug_bounds(action).unwrap();
        let center = visual.update(|w, _| w.logical_to_platform_bounds(bounds).center());
        visual.simulate_mouse_move(center, None, Default::default());
        visual.run_until_parked();
        visual
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("control-tooltip").is_some(), "{action}");
        click(visual, action);
    }
    win.update(visual, |shell, _, _| {
        let ticket = locked(&shell.store).unwrap().ticket("T-2").unwrap();
        assert_eq!(ticket.status, Status::Todo);
        assert!(ticket.sessions.is_empty());
        assert!(!shell.pages.board.saving);
        assert!(shell.pages.board.error.is_none());
    })
    .unwrap();
}

#[test]
fn marking_a_task_done_saves_it_and_removes_the_button() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = populated(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1320.), px(1140.)));
    click(visual, "rail-board");
    click(visual, "work-ticket-T-4");
    click(visual, "work-done");
    win.update(visual, |shell, _, _| {
        let ticket = locked(&shell.store).unwrap().ticket("T-4").unwrap();
        assert_eq!(ticket.status, Status::Done);
    })
    .unwrap();
    assert!(visual.debug_bounds("work-done").is_none());
}

#[test]
fn a_late_mark_done_does_not_reopen_the_ticket_after_going_back() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = populated(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    click(visual, "work-ticket-T-4");
    win.update(visual, |shell, _, cx| {
        shell.save_work("tasks.update", json!({"id":"T-4", "status":"done"}), cx);
        assert!(shell.pages.board.saving);
        shell.pages.board.back();
    })
    .unwrap();
    visual.run_until_parked();
    win.update(visual, |shell, _, _| {
        assert!(shell.pages.board.trail.is_empty());
        assert!(!shell.pages.board.saving);
        let ticket = locked(&shell.store).unwrap().ticket("T-4").unwrap();
        assert_eq!(ticket.status, Status::Done);
    })
    .unwrap();
    assert!(visual.debug_bounds("work-ticket-T-4").is_some());
}

#[test]
fn a_task_artifact_opens_the_file_viewer_and_keeps_the_explorer_closed() {
    let cx = &mut TestAppContext::new();
    let (win, _) = work_window(cx);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("test output.log");
    std::fs::write(&path, "passed\n").unwrap();
    win.update(cx, |shell, _, _| {
        let roots = [root.to_str().unwrap().to_owned()];
        let db = locked(&shell.store).unwrap();
        db.share_for_test(&roots).unwrap();
        db.edit_work("tasks.create", &json!({"title":"Verify build"}))
            .unwrap();
        for artifact in [
            "test output.log",
            "https://example.com/receipt",
            "missing.log",
        ] {
            db.edit_work(
                "tasks.log",
                &json!({"id":"T-1","note":"Report","artifact":artifact}),
            )
            .unwrap();
        }
        shell.workspace.apply_filesystem(&roots);
    })
    .unwrap();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    assert!(visual.debug_bounds("work-open-artifact-1").is_none());
    click(visual, "work-open-artifact-2");
    win.update(visual, |shell, _, cx| {
        assert!(shell.notification_state.file_error.read(cx).is_visible());
        assert!(shell.workspace.file_panes.is_empty());
    })
    .unwrap();
    click(visual, "work-open-artifact-0");
    win.update(visual, |shell, _, _| {
        let id = shell.workspace.active.unwrap();
        let viewer = &shell.workspace.file_panes[&id];
        assert_eq!(viewer.tabs.len(), 1);
        assert_eq!(std::path::Path::new(&viewer.tabs[0].file_path()), path);
        assert!(!shell.workspace.sidebar_visible);
        assert!(shell.sessions.is_empty());
    })
    .unwrap();
}

#[test]
fn a_long_history_opens_at_the_latest_entries_and_reads_older_ones_on_demand() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = populated(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1320.), px(1140.)));
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        for n in 0..300 {
            db.edit_work(
                "tasks.log",
                &json!({"id": "T-4", "note": format!("Note {n}")}),
            )
            .unwrap();
        }
    })
    .unwrap();
    click(visual, "rail-board");
    click(visual, "work-ticket-T-4");
    let loaded = |visual: &mut VisualTestContext| {
        win.update(visual, |shell, _, _| {
            let log = shell.pages.board.log.as_ref().unwrap();
            assert_eq!(log.from + log.log.len() as u64, log.entries);
            assert_eq!(log.log.last().unwrap().text, "Note 299");
            log.log.len()
        })
        .unwrap()
    };
    let first = loaded(visual);
    assert!(first < 300, "only the recent part is read, got {first}");
    let bottom = |visual: &mut VisualTestContext| {
        let bounds = visual.debug_bounds("work-board").unwrap();
        let position =
            visual.update(|window, _| window.logical_to_platform_bounds(bounds).center());
        visual.simulate_event(vorkui::ScrollWheelEvent {
            position,
            delta: vorkui::ScrollDelta::Pixels(vorkui::point(px(0.), px(-12_000.))),
            ..Default::default()
        });
        visual.run_until_parked();
        let older = visual.debug_bounds("work-older-log").unwrap();
        assert!(older.top() > bounds.top() && older.bottom() <= bounds.bottom());
    };
    for _ in 0..2 {
        bottom(visual);
        click(visual, "work-older-log");
    }
    assert!(loaded(visual) > first);
    let (tab, position) = win
        .update(visual, |shell, _, _| {
            let work = &shell.pages.board;
            assert_eq!(work.log_count, PAGE * 3);
            assert!(work.scroll.offset().y < px(-1_000.));
            (shell.workspace.active.unwrap(), work.scroll.offset())
        })
        .unwrap();
    for destination in ["rail-tasks", "rail-home"] {
        click(visual, destination);
        win.update(visual, |shell, _, _| {
            assert!(shell.pages.board.log.is_none());
            assert_eq!(
                shell.pages.board.data.is_some(),
                destination == "rail-tasks"
            );
        })
        .unwrap();
        click(visual, &format!("title-tab-{tab}"));
        win.update(visual, |shell, _, _| {
            assert_eq!(shell.pages.board.scroll.offset(), position);
            assert_eq!(shell.pages.board.log_count, PAGE * 3);
        })
        .unwrap();
        assert!(loaded(visual) > first);
    }
}

#[test]
fn the_full_report_toggle_and_copy_note_target_the_same_entry() {
    let cx = &mut TestAppContext::new();
    let (win, owner) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(900.)));
    let full = format!(
        "**Verified** startup.\n\n{}\nCheck recovery before shipping.",
        "More details. ".repeat(160)
    );
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        db.edit_work(
            "tasks.create",
            &json!({"title":"Review startup","owner":owner}),
        )
        .unwrap();
        let entry = vorkspace_core::work::Entry {
            at: 1,
            actor: owner.clone(),
            text: full.clone(),
            session: None,
            report_from: Some(42),
        };
        db.save_setting(
            "work-log/T-1/000000000000",
            &serde_json::to_string(&entry).unwrap(),
        )
        .unwrap();
    })
    .unwrap();
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    let expanded = |visual: &mut VisualTestContext| {
        win.update(visual, |shell, _, _| {
            let note = &shell.pages.board.log.as_ref().unwrap().notes[&0];
            assert_eq!(note.preview.as_deref(), Some("Verified startup."));
            assert!(note.formatted.is_some());
            note.expanded
        })
        .unwrap()
    };
    assert!(!expanded(visual));
    click(visual, "work-copy-note-0");
    assert_eq!(
        visual.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
        Some(full)
    );
    click(visual, "work-report-0");
    assert!(expanded(visual));
    click(visual, "work-report-0");
    assert!(!expanded(visual));
}

#[test]
fn a_failed_log_can_be_retried_or_left_and_appended_rows_do_not_reread_history() {
    let cx = &mut TestAppContext::new();
    let (win, _) = work_window(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(900.)));
    const FIRST: &str = "work-log/T-1/000000000000";
    let saved = win
        .update(visual, |shell, _, _| {
            let db = locked(&shell.store).unwrap();
            db.edit_work("tasks.create", &json!({"title":"Verify recovery"}))
                .unwrap();
            db.edit_work("tasks.create", &json!({"title":"Check result"}))
                .unwrap();
            let saved = db.setting(FIRST).unwrap().unwrap();
            db.save_setting(FIRST, "broken").unwrap();
            saved
        })
        .unwrap();
    click(visual, "rail-board");
    click(visual, "work-ticket-T-1");
    assert!(visual.debug_bounds("work-retry-log").is_some());
    click(visual, "work-back");
    click(visual, "work-ticket-T-2");
    assert!(visual.debug_bounds("work-retry-log").is_none());
    click(visual, "work-back");
    click(visual, "work-ticket-T-1");
    win.update(visual, |shell, _, cx| {
        locked(&shell.store)
            .unwrap()
            .save_setting(FIRST, &saved)
            .unwrap();
        cx.notify();
    })
    .unwrap();
    visual.run_until_parked();
    // A repaint alone must not start an endless read loop.
    click(visual, "work-retry-log");
    assert!(visual.debug_bounds("work-retry-log").is_none());
    win.update(visual, |shell, _, cx| {
        {
            let db = locked(&shell.store).unwrap();
            // A deliberately unreadable older row would break a full reread.
            db.save_setting(FIRST, "broken").unwrap();
            db.edit_work(
                "tasks.log",
                &json!({"id":"T-1","note":"**Verified** startup."}),
            )
            .unwrap();
        }
        shell.refresh_board(cx);
    })
    .unwrap();
    visual.run_until_parked();
    win.update(visual, |shell, _, _| {
        let log = shell.pages.board.log.as_ref().unwrap();
        assert!(log.error.is_none());
        assert_eq!(log.log.len(), 2);
        assert_eq!(serde_json::to_string(&log.log[0]).unwrap(), saved);
        assert_eq!(log.log[1].text, "**Verified** startup.");
        assert!(log.notes.contains_key(&1));
        locked(&shell.store)
            .unwrap()
            .save_setting(FIRST, &saved)
            .unwrap();
    })
    .unwrap();
    click(visual, "work-copy-note-1");
    assert_eq!(
        visual
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .as_deref(),
        Some("**Verified** startup.")
    );
}
