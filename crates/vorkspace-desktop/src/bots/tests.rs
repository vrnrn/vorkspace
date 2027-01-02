use super::*;
use crate::shell::Shell;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex, mpsc},
};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, WindowHandle};
#[path = "delegation_tests.rs"]
mod delegation_tests;
#[path = "habit_change_tests.rs"]
mod habit_change_tests;
#[path = "memory_tests.rs"]
mod memory_tests;
#[path = "task_tests.rs"]
mod task_tests;
#[path = "team_tests.rs"]
mod team_tests;
impl Bots {
    pub(crate) fn call_during_test_turn(
        &mut self,
        call: bot::bridge::Call,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        let actor = self
            .calling_view(call.session, cx)
            .filter(|view| !view.read(cx).turn_in_flight());
        if let Some(actor) = &actor {
            actor.update(cx, |view, _| view.set_running_for_test(true));
        }
        self.app_call(call, window, cx);
        actor
    }

    pub(crate) fn bind_test_chat(
        &mut self,
        session: i64,
        view: Entity<Conversation>,
        cx: &mut Context<Self>,
    ) {
        let id = self.roster.of_session(session).unwrap().id.clone();
        self.attach_chat(id, view, cx);
    }
}
struct Setup {
    window: WindowHandle<Shell>,
    manager: Entity<Bots>,
    id: String,
    project: String,
    session: i64,
    root: PathBuf,
    store: Database,
}

#[test]
fn a_report_reaches_a_bot_when_its_tab_is_closed() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    close_bot_pane(&s, cx);
    s.manager.read_with(cx, |bots, cx| {
        assert!(bots.active.is_none());
        assert!(bots.chats[&s.id].read(cx).bot_history_writable(cx));
    });
    let db = locked(&s.store).unwrap();
    db.append_habit_report(&s.id, "habit:41:100:worker", 100, "Worker report", &[])
        .unwrap();
    drop(db);
    s.manager
        .update(cx, |bots, cx| bots.refresh_report_chat(&s.id, cx));
    cx.run_until_parked();
    s.manager.read_with(cx, |bots, cx| {
        assert!(bots.chats[&s.id].read(cx).summary.has_messages);
        assert!(
            bots.chats[&s.id]
                .read(cx)
                .bot_rows(cx)
                .iter()
                .any(|row| row.text == "**Habit report**\n\nWorker report")
        );
        assert!(
            !bots
                .shared_roster
                .read(cx)
                .catalog
                .pending_cards
                .contains(&s.session)
        );
    });
    let reopened = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(s.store.clone(), Vec::new(), s.project.clone(), None, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    reopened
        .update(cx, |shell, _, cx| {
            let bots = shell.bot_manager().read(cx);
            assert!(bots.active.is_none());
            let chat = bots.chats[&s.id].read(cx);
            assert!(chat.summary.has_messages);
            assert!(
                chat.bot_rows(cx)
                    .iter()
                    .any(|row| row.text == "**Habit report**\n\nWorker report")
            );
            assert!(bots.roster.get(&s.id).unwrap().seen_rows < chat.bot_row_count(cx));
        })
        .unwrap();
}

#[test]
fn detaching_a_chat_drops_its_subscriptions_even_if_a_pane_still_holds_it() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    close_bot_pane(&s, cx);
    let old = s.manager.read_with(cx, |bots, _| bots.chats[&s.id].clone());
    let weak = old.downgrade();
    s.manager.update(cx, |bots, cx| {
        bots.stop_chat(&s.id, cx);
        bots.ensure_chat(&s.id, cx);
    });
    cx.run_until_parked();
    let new = s.manager.read_with(cx, |bots, _| bots.chats[&s.id].clone());
    assert_ne!(old.entity_id(), new.entity_id());

    let transcript = old.read_with(cx, |chat, _| chat.transcript.clone());
    transcript.update(cx, |_, cx| {
        cx.emit(crate::transcript::QuoteBotResponse {
            text: "Stale quote".into(),
            window: s.window.into(),
        });
    });
    cx.run_until_parked();
    for chat in [&old, &new] {
        chat.read_with(cx, |chat, cx| {
            assert!(chat.input.read(cx).content.is_empty())
        });
    }
    drop(old);
    cx.run_until_parked();
    assert!(weak.upgrade().is_none());
}

#[test]
fn bot_document_requests_leave_the_island_as_a_browser() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    s.manager.update(cx, |manager, cx| {
        let events = opened.clone();
        let subscription = cx.subscribe(&cx.entity(), move |_, _, event: &OpenWorkspacePane, _| {
            events.borrow_mut().push(event.clone());
        });
        manager.observations.push(subscription);
        manager.shared_roster.update(cx, |shared, _| {
            shared
                .catalog
                .documents
                .entry(s.id.clone())
                .or_default()
                .push(bot::Document {
                    id: "document-one".into(),
                    kind: "document".into(),
                    title: "Plan".into(),
                    summary: String::new(),
                    created_at: 0,
                    updated_at: 0,
                });
        });
        assert!(
            manager
                .document_for_pane(&s.id, "document-one", cx)
                .is_some()
        );
        assert!(
            manager
                .document_for_pane("another-bot", "document-one", cx)
                .is_none()
        );
        manager.open_document_workspace_pane("document-one", cx);
        assert!(manager.route.is_none());
    });
    cx.run_until_parked();
    let events = opened.borrow();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].bot, s.id);
    assert_eq!(events[0].document, "document-one");
}

#[test]
fn workspace_context_tracks_a_bot_without_opening_a_tab() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let before = s
        .manager
        .read_with(cx, |m, cx| m.shared_roster.read(cx).revision);
    let opened = std::rc::Rc::new(std::cell::Cell::new(0));
    s.manager.update(cx, |manager, cx| {
        let events = opened.clone();
        let subscription = cx.subscribe(&cx.entity(), move |_, _, _: &TabOpened, _| {
            events.set(events.get() + 1);
        });
        manager.observations.push(subscription);
        manager.set_workspace_context(None, cx);
        assert!(manager.active.is_none());
        manager.set_workspace_context(Some(&s.id), cx);
        assert_eq!(manager.active.as_deref(), Some(s.id.as_str()));
    });
    cx.run_until_parked();
    assert_eq!(opened.get(), 0);
    s.manager.read_with(cx, |m, cx| {
        assert_eq!(m.shared_roster.read(cx).revision, before)
    });
}

// Install a real indexed, partially loaded Bot conversation into the manager.
fn paged_chat(s: &Setup, cx: &mut TestAppContext) {
    let blocks = (0..50)
        .map(|i| {
            let role = if i % 2 == 0 { "user" } else { "assistant" };
            let mut block =
                json!({"id":format!("block-{i}"),"role":role,"text":format!("message {i}")});
            if i == 49 {
                block["botCard"] = json!({"type":"habit","started":true});
            }
            block
        })
        .collect::<Vec<_>>();
    let summary = {
        let store = locked(&s.store).unwrap();
        store.seed_blocks(s.session, &blocks).unwrap();
        store.session(s.session).unwrap().unwrap()
    };
    let bot = s
        .manager
        .read_with(cx, |m, _| m.roster.get(&s.id).unwrap().clone());
    let chat = cx.new_entity(|cx| Conversation::new(summary, s.store.clone(), cx));
    chat.update(cx, |v, cx| {
        v.allow_storage_paging = true;
        v.configure_bot(&bot, s.root.clone(), cx);
        v.load(cx);
    });
    cx.run_until_parked();
    assert!(chat.read_with(cx, |v, cx| v.bot_row_origin(cx) > 0));
    s.manager.update(cx, |m, cx| {
        m.attach_chat(s.id.clone(), chat, cx);
    });
}

#[test]
fn habit_labels_follow_the_bot_without_loading_or_rewriting_older_messages() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    paged_chat(&s, cx);
    let revision = || {
        locked(&s.store)
            .unwrap()
            .session_history_revision(s.session)
            .unwrap()
    };
    let initial = revision();
    let started = |cx: &mut TestAppContext| {
        s.manager.read_with(cx, |m, cx| {
            let chat = m.chats[&s.id].read(cx);
            assert!(chat.bot_row_origin(cx) > 0);
            let row = chat
                .bot_rows(cx)
                .iter()
                .find(|row| row.role == "bot-card")
                .unwrap();
            let card: Value = serde_json::from_str(&row.text).unwrap();
            assert_eq!(card["started"], true);
            chat.transcript.read(cx).card_labels.started(&card)
        })
    };
    assert!(!started(cx));
    s.manager.update(cx, |m, cx| {
        let mut habit = Habit::new(
            "Review".into(),
            "Check release status".into(),
            habits::Schedule::default(),
            0,
        )
        .unwrap();
        habit.id = "card-block-49".into();
        // The schedule is authoritative even while another Bot has focus.
        m.set_workspace_context(None, cx);
        habit.enabled = false;
        habits::update(&s.root, &s.id, |all| {
            all.push(habit.clone());
            Ok(())
        })
        .unwrap();
        m.recheck_habits(cx);
    });
    cx.run_until_parked();
    assert!(started(cx));
    s.manager
        .update(cx, |m, cx| m.set_workspace_context(Some(&s.id), cx));
    cx.run_until_parked();
    s.manager.update(cx, |m, cx| {
        assert!(m.habits.iter().any(|h| h.id == "card-block-49"));
        habits::update(&s.root, &s.id, |all| {
            all.retain(|h| h.id != "card-block-49");
            Ok(())
        })
        .unwrap();
        m.recheck_habits(cx);
    });
    cx.run_until_parked();
    assert!(!started(cx));
    s.manager.read_with(cx, |m, _| {
        assert!(!m.habits.iter().any(|h| h.id == "card-block-49"));
    });
    assert_eq!(revision(), initial);
}

#[test]
fn bot_errors_use_cards_without_moving_content() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    let body = visual.debug_bounds("main-pane-frame").unwrap();
    s.manager.update(visual, |m, cx| {
        m.failed_reports.insert("failed-report".into());
        m.error = Some("Could not complete the report.".into());
        cx.notify();
    });
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert_eq!(
        s.manager
            .read_with(visual, |m, _| m.error.clone())
            .as_deref(),
        Some("Could not complete the report.")
    );
    let error = visual.debug_bounds("bot-error").unwrap();
    let panel = visual.debug_bounds("task-panel-frame").unwrap();
    assert_eq!(error.top(), px(TITLE_BAR_HEIGHT + 12.));
    assert_eq!(error.right(), panel.left() - px(12.));
    assert_eq!(error.size.width, px(360.));
    assert_eq!(visual.debug_bounds("main-pane-frame").unwrap(), body);

    let close = visual.debug_bounds("bot-error-close").unwrap();
    visual.simulate_click(close.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-error").is_none());
    s.manager.read_with(visual, |m, _| {
        assert!(m.error.is_none());
        assert!(m.failed_reports.is_empty());
        assert!(
            m.settings.is_some(),
            "dismissing an error keeps settings open"
        );
        assert_eq!(m.active.as_deref(), Some(s.id.as_str()));
    });
}

#[test]
fn saved_bot_opens_in_actual_manager_without_replacing_its_conversation() {
    let cx = &mut vorkui::TestAppContext::new();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let session = db.create("codex", "/saved-project").unwrap();
    let settings = Settings {
        model: Some("gpt-6.1-sol".into()),
        access: AccessMode::Auto,
        ..Default::default()
    };
    db.configure_agent(session.id, "codex", &settings).unwrap();
    let mut roster = Roster::default();
    roster.bots.push(Bot {
        id: "desktop-original-bot".into(),
        session_id: Some(session.id),
        name: "Big Boss".into(),
        shape: "circle".into(),
        color: 0xe25a9e,
        projects: vec!["/saved-project".into()],
        ..Default::default()
    });
    roster.save(&db).unwrap();
    let summaries = db.sessions().unwrap();
    let store = Arc::new(Mutex::new(db));
    let database = store.clone();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(database, summaries, "/saved-project".into(), None, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    let manager = window
        .update(cx, |shell, _, _| shell.bot_manager())
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            manager.update(cx, |m, cx| m.open("desktop-original-bot", window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        manager.update(cx, |m, cx| {
            m.ensure_chat("desktop-original-bot", cx);
            let bot = m.current().unwrap();
            assert_eq!(bot.id, "desktop-original-bot");
            assert_eq!(bot.session_id, Some(session.id));
            assert_eq!(bot.name, "Big Boss");
            assert_eq!(bot.shape, "circle");
            let chat = m.chats[&bot.id].read(cx);
            assert_eq!(chat.summary.id, session.id);
            assert_eq!(chat.summary.provider, "codex");
            assert_eq!(chat.settings.model.as_deref(), Some("gpt-6.1-sol"));
            assert_eq!(m.chats.len(), 1);
        });
    });
    let db = locked(&store).unwrap();
    assert_eq!(db.sessions().unwrap().len(), 1);
    assert_eq!(db.sessions().unwrap()[0].id, session.id);
}

#[test]
fn live_habit_page_slides_inside_settings_and_back_without_recreating_fields() {
    let cx = &mut vorkui::TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    cx.update(|cx| {
        input::bind(cx);
        crate::popover::bind(cx);
    });
    let s = setup(cx);
    s.manager.update(cx, |m, cx| {
        m.settings = Some(SettingsSection::Habits);
        m.route = Some(Route::NewHabit);
        cx.notify();
    });
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    let advance = |visual: &mut vorkui::VisualTestContext, ms| {
        let details = s.manager.read_with(visual, |m, _| m.habit_panel.clone());
        details.update(visual, |d, cx| {
            d.elapsed(std::time::Duration::from_millis(ms), cx)
        });
        visual
            .update_window(s.window.into(), |_, w, cx| {
                w.simulate_next_frame(cx);
                w.draw(cx);
            })
            .unwrap();
    };
    let page = "bot-detail-page-new-habit";
    advance(visual, 70);
    let stack = visual.debug_bounds("bot-detail-stack").unwrap();
    let incoming = visual.debug_bounds(page).unwrap();
    assert!(incoming.left() > stack.left() && incoming.left() < stack.right());
    assert_eq!(incoming.size, stack.size);
    assert!(visual.debug_bounds("bot-detail-base").unwrap().left() < stack.left());
    advance(visual, 1000);
    assert_eq!(visual.debug_bounds(page).unwrap().left(), stack.left());
    let field = s
        .manager
        .read_with(visual, |m, _| m.fields["habit-name"].entity_id());
    let back = visual.debug_bounds("bot-page-back").unwrap().center();
    visual.simulate_click(back, Default::default());
    visual.run_until_parked();
    advance(visual, 70);
    let outgoing = visual.debug_bounds(page).unwrap();
    assert!(outgoing.left() > stack.left() && outgoing.left() < stack.right());
    advance(visual, 1000);
    assert!(visual.debug_bounds(page).is_none());

    s.manager.update(visual, |m, cx| {
        m.route = Some(Route::NewHabit);
        cx.notify();
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert_eq!(visual.debug_bounds(page).unwrap().left(), stack.left());
    assert_eq!(
        s.manager
            .read_with(visual, |m, _| m.fields["habit-name"].entity_id()),
        field
    );
}
#[test]
fn bot_named_home_survives_reopening_without_replacing_its_session() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let (home, pointer) = {
        let store = locked(&s.store).unwrap();
        let session = store.session(s.session).unwrap().unwrap();
        let home = PathBuf::from(&session.cwd);
        assert_eq!(
            home.parent(),
            Some(s.root.parent().unwrap().join("bot-workspaces").as_path())
        );
        assert!(home.join("AGENTS.md").is_file());
        let pointer = std::fs::read_to_string(home.join("SESSION.md")).unwrap();
        store
            .provider_id(s.session, "existing-bot-provider-thread")
            .unwrap();
        (home, pointer)
    };
    s.manager.update(cx, |manager, cx| {
        manager.chats.remove(&s.id);
        manager.ensure_chat(&s.id, cx);
    });
    cx.run_until_parked();
    s.manager.read_with(cx, |manager, cx| {
        assert!(manager.error.is_none(), "{:?}", manager.error);
        let session = &manager.chats[&s.id].read(cx).summary;
        assert_eq!(session.id, s.session);
        assert_eq!(
            session.provider_id.as_deref(),
            Some("existing-bot-provider-thread")
        );
        assert_eq!(Path::new(&session.cwd), home);
        assert_eq!(
            manager.roster.get(&s.id).unwrap().session_id,
            Some(s.session)
        );
    });
    assert_eq!(
        std::fs::read_to_string(home.join("SESSION.md")).unwrap(),
        pointer
    );
}

#[test]
fn a_missing_backing_session_does_not_reload_on_every_redraw() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    close_bot_pane(&s, cx);
    locked(&s.store).unwrap().delete(s.session).unwrap();
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |bots, cx| {
                bots.stop_chat(&s.id, cx);
                bots.open(&s.id, window, cx);
            })
        })
        .unwrap();
    // The window must settle even while the failed Bot stays visible.
    cx.run_until_parked();
    s.manager.read_with(cx, |bots, _| {
        assert!(
            bots.error
                .as_deref()
                .is_some_and(|e| e.contains("unavailable"))
        );
        assert!(!bots.loading_chats.contains(&s.id));
    });
}

fn setup(cx: &mut TestAppContext) -> Setup {
    let db = Store::test(Path::new(":memory:")).unwrap();
    let project = db.data_dir().unwrap().canonicalize().unwrap();
    let project = project.to_string_lossy().into_owned();
    let store = Arc::new(Mutex::new(db));
    let db = store.clone();
    let cwd = project.clone();
    let saved: Option<String> = None;
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(db, Vec::new(), cwd, saved, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    let manager = window
        .update(cx, |shell, _, cx| {
            cx.notify();
            shell.bot_manager()
        })
        .unwrap();
    let handle: vorkui::AnyWindowHandle = window.into();
    handle
        .update(cx, |_, w, cx| {
            manager.update(cx, |m, cx| m.create_named(w, cx))
        })
        .unwrap();
    cx.run_until_parked();
    let (id, session, root) = cx.update(|cx| {
        let m = manager.read(cx);
        let bot = m.current().unwrap();
        (bot.id.clone(), bot.session_id.unwrap(), m.root.clone())
    });
    Setup {
        window,
        manager,
        id,
        project,
        session,
        root,
        store,
    }
}

fn close_bot_pane(s: &Setup, cx: &mut TestAppContext) {
    s.window
        .update(cx, |shell, w, cx| {
            let pane = shell.workspace.active.unwrap();
            assert_eq!(
                shell.workspace.app_panes[&pane],
                crate::workspace::AppPane::Bot(s.id.clone())
            );
            shell.close(pane, w, cx);
            assert!(shell.workspace.tab_of(pane).is_none());
        })
        .unwrap();
    cx.run_until_parked();
}

#[test]
fn image_draft_owner_lookup_covers_bot_views() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let chat = s
        .manager
        .read_with(cx, |manager, _| manager.chats[&s.id].clone());
    s.manager.read_with(cx, |manager, cx| {
        assert_eq!(
            manager.conversation_for_session(s.session, cx),
            Some(chat.clone())
        );
        assert!(manager.conversation_for_session(-1, cx).is_none());
    });
}

fn call(
    s: &Setup,
    request: &str,
    action: &str,
    input: Value,
    cx: &mut TestAppContext,
) -> mpsc::Receiver<Result<Value, String>> {
    call_for(s, request, action, input, None, cx)
}

fn call_for(
    s: &Setup,
    request: &str,
    action: &str,
    input: Value,
    request_origin: Option<bot::RequestOrigin>,
    cx: &mut TestAppContext,
) -> mpsc::Receiver<Result<Value, String>> {
    let (reply, rx) = mpsc::channel();
    let call = bot::bridge::Call {
        request_origin,
        session: s.session,
        run_id: None,
        peer_hop: 0,
        peer_request: None,
        request_id: request.into(),
        action: action.into(),
        input,
        reply,
    };
    let handle: vorkui::AnyWindowHandle = s.window.into();
    let actor = handle
        .update(cx, |_, w, cx| {
            s.manager
                .update(cx, |m, cx| m.call_during_test_turn(call, w, cx))
        })
        .unwrap();
    cx.run_until_parked();
    if let Some(actor) = actor {
        actor.update(cx, |view, _| view.set_running_for_test(false));
    }
    rx
}
#[test]
fn settings_match_react_dialog_and_left_navigation_geometry() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    let dialog = visual.debug_bounds("bot-settings-dialog").unwrap();
    let nav = visual.debug_bounds("bot-settings-navigation").unwrap();
    let viewport = s
        .window
        .update(visual, |_, w, _| w.viewport_size())
        .unwrap();
    assert_eq!(
        dialog.size.width + px(2.),
        px(880.).min(viewport.width - px(24.))
    );
    assert!((dialog.center().x - viewport.width / 2.).abs() <= px(1.));
    assert_eq!(nav.size.width, px(192.));
    for section in ["General", "Soul", "Memory"] {
        let row = visual
            .debug_bounds(Box::leak(
                format!("bot-settings-{section}").into_boxed_str(),
            ))
            .unwrap();
        let icon = visual
            .debug_bounds(Box::leak(
                format!("bot-settings-icon-{section}").into_boxed_str(),
            ))
            .unwrap();
        let label = visual
            .debug_bounds(Box::leak(
                format!("bot-settings-label-{section}").into_boxed_str(),
            ))
            .unwrap();
        assert_eq!(row.size.height, px(32.));
        assert_eq!(icon.left() - row.left(), px(10.));
        assert_eq!(label.left() - icon.right(), px(10.));
    }
    assert_eq!(
        visual.debug_bounds("bot-look").unwrap().size,
        vorkui::size(px(144.), px(144.))
    );
    assert_eq!(
        visual.debug_bounds("bot-name-field").unwrap().size,
        vorkui::size(px(160.), px(32.))
    );
    // Real input runs outside the drawing context. The preview must repaint
    // without asking for the current rendering view from this event handler.
    for pointer in [
        visual.debug_bounds("bot-look").unwrap().center(),
        visual.debug_bounds("bot-delete").unwrap().center(),
        nav.center(),
    ] {
        visual.simulate_mouse_move(pointer, None, Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
    }
}

#[test]
fn settings_picker_model_overflow_preserves_bot_setup() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1400.), px(1000.)));
    for creating in [false, true] {
        s.window
            .update(visual, |_, window, cx| {
                cx.update_global::<vorkspace_ui::preferences::Preferences, _>(|prefs, _| {
                    prefs.model_picker_tab = Some("codex".into());
                    prefs.recent_models = vec![vorkspace_ui::preferences::ModelChoice {
                        provider: "codex".into(),
                        model: Some("overflow-test-model".into()),
                    }];
                });
                s.manager.update(cx, |manager, cx| {
                    if creating {
                        manager.create(window, cx);
                        manager.creation.as_mut().unwrap().provider = Kind::Codex;
                        manager.creation.as_mut().unwrap().soul = "Keep this draft".into();
                    }
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        let anchor = s
            .manager
            .read_with(visual, |m, _| m.model_anchor.get().unwrap());
        visual.simulate_click(anchor.center(), Default::default());
        visual.run_until_parked();
        let dialog = visual.debug_bounds("bot-settings-dialog").unwrap();
        let row = visual.debug_bounds("model-option-1").unwrap();
        // The same row works over the dialog; its right-hand overflow must work too.
        let click = vorkui::point(row.right() - px(12.), row.center().y);
        assert!(click.x > dialog.right());
        assert!(row.contains(&click));
        visual.simulate_click(click, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("bot-settings-dialog").is_some());
        s.manager.read_with(visual, |manager, cx| {
            assert!(manager.picker.is_none());
            if creating {
                let draft = manager.creation.as_ref().expect("the draft must survive");
                assert_eq!(draft.settings.model.as_deref(), Some("overflow-test-model"));
                assert_eq!(draft.soul, "Keep this draft");
            } else {
                assert_eq!(
                    manager.chat().unwrap().read(cx).bot_model().as_deref(),
                    Some("overflow-test-model")
                );
            }
        });
        // A closed picker must not leave an invisible exclusion behind.
        visual.simulate_click(click, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("bot-settings-dialog").is_none());
        s.manager.read_with(visual, |manager, _| {
            assert!(manager.creation.is_none());
            assert!(manager.settings.is_none());
        });
    }
}

#[test]
fn settings_picker_submenu_overflow_preserves_bot_setup() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(vorkui::size(px(2200.), px(1100.)));
    s.window
        .update(visual, |_, window, cx| {
            s.manager
                .update(cx, |manager, cx| manager.create(window, cx));
        })
        .unwrap();
    visual.run_until_parked();
    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                let menu = cx.new_entity(|cx| {
                    Menu::new(
                        "Model options",
                        vec![
                            crate::popover::MenuAction::new("reasoning", "Reasoning")
                                .submenu(vec![crate::popover::MenuAction::new(
                                    "effort:high",
                                    "High",
                                )])
                                .into(),
                        ],
                        window,
                        cx,
                    )
                });
                let picked = cx.subscribe(&menu, |manager, _, event: &MenuEvent, cx| {
                    if let MenuEvent::Picked(id, _) = event {
                        manager.choose_creation_option(id, cx);
                    }
                    manager.picker = None;
                    cx.notify();
                });
                manager.picker = Some(OpenPicker {
                    menu,
                    anchor: Anchor::Slot(manager.model_anchor.clone()),
                    width: 228.,
                    align: crate::popover::Align::Start,
                    _events: vec![picked],
                });
                cx.notify();
            });
        })
        .unwrap();
    visual.run_until_parked();
    let row = visual.debug_bounds("menu-action-reasoning").unwrap();
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    let dialog = visual.debug_bounds("bot-settings-dialog").unwrap();
    let choice = visual.debug_bounds("menu-action-effort:high").unwrap();
    assert!(!dialog.contains(&choice.center()));
    visual.simulate_click(choice.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-dialog").is_some());
    s.manager.read_with(visual, |manager, _| {
        assert!(manager.picker.is_none());
        assert_eq!(
            manager
                .creation
                .as_ref()
                .unwrap()
                .settings
                .effort
                .as_deref(),
            Some("high")
        );
    });

    // Clicking the dialog outside its picker dismisses only the picker.
    let anchor = s
        .manager
        .read_with(visual, |m, _| m.model_anchor.get().unwrap());
    visual.simulate_click(anchor.center(), Default::default());
    visual.run_until_parked();
    let navigation = visual.debug_bounds("bot-settings-navigation").unwrap();
    visual.simulate_click(navigation.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-dialog").is_some());
    s.manager.read_with(visual, |manager, _| {
        assert!(manager.picker.is_none());
        assert!(manager.creation.is_some());
    });
}

#[test]
fn global_folder_edits_preserve_bot_conversations_and_update_all_launch_contexts() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().canonicalize().unwrap();
    let path_text = path.to_string_lossy().to_string();
    locked(&s.store)
        .unwrap()
        .provider_id(s.session, "folder-edit-thread")
        .unwrap();
    let chat = s.manager.read_with(cx, |m, _| m.chats[&s.id].clone());
    s.window
        .update(cx, |shell, _, cx| {
            let folder = s.project.clone();
            shell.change_folders(vec![], Some(folder), cx)
        })
        .unwrap();
    cx.run_until_parked();
    for add in [true, false] {
        let result = s.manager.update(cx, |m, cx| {
            m.shared_roster.update(cx, |roster, cx| {
                if add {
                    roster.update_filesystem(None, vec![path.clone()], None, cx)
                } else {
                    roster.update_filesystem(None, vec![], Some(path_text.clone()), cx)
                }
            })
        });
        cx.run_until_parked();
        result.try_recv().unwrap().unwrap();
        let expected: Vec<_> = add.then(|| path_text.clone()).into_iter().collect();
        s.manager.read_with(cx, |m, cx| {
            assert_eq!(m.chats[&s.id], chat);
            assert_eq!(m.roster.filesystem, expected);
            assert_eq!(chat.read(cx).summary.id, s.session);
            assert_eq!(
                chat.read(cx).settings.bot.as_ref().unwrap().projects,
                expected
            );
        });
        let saved = Roster::load(&locked(&s.store).unwrap()).unwrap();
        assert_eq!(saved.get(&s.id).unwrap().projects, expected);
        let pointer = std::fs::read_to_string(s.root.join(&s.id).join("SESSION.md")).unwrap();
        let command = pointer
            .lines()
            .find(|s| s.contains("folder-edit-thread"))
            .unwrap();
        assert_eq!(command.contains(&path_text), add);
        assert_eq!(command.matches("--add-dir").count(), usize::from(add));
        s.window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.projects, expected);
                assert!(!shell.workspace.has_project(&s.project));
            })
            .unwrap();
    }
}

#[test]
fn bot_setup_no_longer_exposes_independent_folder_controls() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    for creating in [false, true] {
        if creating {
            s.window
                .update(visual, |_, window, cx| {
                    s.manager
                        .update(cx, |manager, cx| manager.create(window, cx));
                })
                .unwrap();
        }
        visual.run_until_parked();
        assert!(visual.debug_bounds("bot-settings-dialog").is_some());
        assert!(visual.debug_bounds("bot-specialty-field").is_some());
        assert!(visual.debug_bounds("bot-project-0").is_none());
        assert!(visual.debug_bounds("bot-add-project").is_none());
    }
}

#[test]
fn resetting_the_chat_updates_the_pending_team_catalog_without_reopening_home() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |shell, _, cx| {
            shell.workspace.main_bot = Some(s.id.clone());
            let db = locked(&s.store).unwrap();
            db.save_ui_state(&serde_json::to_string(&shell.workspace).unwrap())
                .unwrap();
            let proposal = vorkspace_core::store::HireProposal {
                id: "candidate".into(),
                candidate: Bot {
                    name: "Patch".into(),
                    created_by: Some(s.id.clone()),
                    ..Default::default()
                },
                source: bot::RequestOrigin {
                    session: s.session,
                    message_id: "first".into(),
                },
                reason: "Repeated work on CLI regression tests".into(),
                evidence: None,
                created_at: 1,
            };
            db.save_setting(
                "team-hire/candidate",
                &serde_json::to_string(&proposal).unwrap(),
            )
            .unwrap();
            drop(db);
            let shared = s.manager.read(cx).shared_roster.clone();
            shared.update(cx, |shared, cx| shared.refresh_team(cx));
        })
        .unwrap();
    visual.run_until_parked();
    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                assert_eq!(manager.shared_roster.read(cx).pending_decisions(), 1);
                manager.reset_conversation(&s.id, window, cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    visual.simulate_prompt_answer("Reset");
    visual.run_until_parked();
    s.manager.read_with(visual, |manager, cx| {
        let shared = manager.shared_roster.read(cx);
        assert_eq!(shared.pending_decisions(), 0);
        assert_eq!(shared.team().history[0].action, "expired");
        let next = shared
            .committed()
            .unwrap()
            .get(&s.id)
            .unwrap()
            .session_id
            .unwrap();
        assert_ne!(next, s.session);
    });
}

#[test]
fn settings_sidebar_archive_confirms_and_preserves_sessions() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let sessions = locked(&s.store)
        .unwrap()
        .sessions()
        .unwrap()
        .into_iter()
        .map(|session| session.id)
        .collect::<Vec<_>>();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    for (width, height) in [(1400., 900.), (640., 540.)] {
        visual.simulate_resize(vorkui::size(px(width), px(height)));
        visual.run_until_parked();
        for section in ["General", "Soul", "Memory"] {
            let selector = Box::leak(format!("bot-settings-{section}").into_boxed_str());
            let tab = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(tab.center(), Default::default());
            visual.run_until_parked();
            let nav = visual.debug_bounds("bot-settings-navigation").unwrap();
            let delete = visual.debug_bounds("bot-delete").unwrap();
            assert!(delete.left() >= nav.left() && delete.right() <= nav.right());
            assert!(delete.bottom() <= nav.bottom());
            assert!(delete.top() > nav.bottom() - px(48.));
        }
    }
    let delete = visual.debug_bounds("bot-delete").unwrap();
    visual.simulate_click(delete.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.has_pending_prompt());
    assert_eq!(visual.pending_prompt().unwrap().0, "Archive this Bot?");
    visual.simulate_prompt_answer("Cancel");
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-dialog").is_some());
    s.manager.read_with(visual, |manager, _| {
        assert!(manager.roster.get(&s.id).is_some());
        assert_eq!(manager.active.as_deref(), Some(s.id.as_str()));
    });
    assert!(
        Roster::load(&locked(&s.store).unwrap())
            .unwrap()
            .get(&s.id)
            .is_some()
    );

    let delete = visual.debug_bounds("bot-delete").unwrap();
    visual.simulate_click(delete.center(), Default::default());
    visual.run_until_parked();
    visual.simulate_prompt_answer("Archive");
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-dialog").is_none());
    s.manager.read_with(visual, |manager, _| {
        assert!(manager.roster.get(&s.id).is_none());
        assert!(manager.active.is_none());
        assert!(manager.settings.is_none());
        assert!(!manager.chats.contains_key(&s.id));
    });
    let db = locked(&s.store).unwrap();
    assert!(Roster::load(&db).unwrap().get(&s.id).is_none());
    assert!(db.team().unwrap().archived.iter().any(|b| b.id == s.id));
    assert_eq!(
        db.sessions()
            .unwrap()
            .into_iter()
            .map(|session| session.id)
            .collect::<Vec<_>>(),
        sessions
    );
    drop(db);
    visual.simulate_resize(vorkui::size(px(1200.), px(1100.)));
    s.window
        .update(visual, |shell, window, cx| shell.show_home(window, cx))
        .unwrap();
    visual.run_until_parked();
    let selector = format!("team-restore-{}", s.id);
    for (selector, answer) in [
        ("home-main-bot-choose", None),
        (selector.as_str(), Some("Cancel")),
        (selector.as_str(), Some("Restore")),
    ] {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        let point = visual.update(|w, _| w.logical_to_platform_bounds(bounds).center());
        visual.simulate_click(point, Default::default());
        visual.run_until_parked();
        if let Some(answer) = answer {
            assert!(visual.has_pending_prompt());
            assert!(
                Roster::load(&locked(&s.store).unwrap())
                    .unwrap()
                    .get(&s.id)
                    .is_none()
            );
            visual.simulate_prompt_answer(answer);
            visual.run_until_parked();
        }
    }
    let db = locked(&s.store).unwrap();
    assert!(db.team().unwrap().archived.is_empty());
    assert_eq!(
        Roster::load(&db).unwrap().get(&s.id).unwrap().session_id,
        Some(s.session)
    );
    s.manager.read_with(visual, |manager, _| {
        assert_eq!(
            manager.roster.get(&s.id).unwrap().session_id,
            Some(s.session)
        );
        assert!(
            manager.active.is_none(),
            "restore must not open or run a chat"
        );
    });
}

#[test]
fn settings_color_popover_follows_its_mascot_when_the_window_resizes() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(|cx| {
        crate::shell::bind_keys(cx);
        crate::popover::bind(cx);
    });
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    let face = visual.debug_bounds("bot-look").unwrap();
    visual.simulate_click(face.center(), Default::default());
    visual.run_until_parked();
    for size in [
        vorkui::size(px(1300.), px(900.)),
        vorkui::size(px(1050.), px(760.)),
    ] {
        visual.simulate_resize(size);
        visual.run_until_parked();
        let face = visual.debug_bounds("bot-look").unwrap();
        let picker = visual.debug_bounds("bot-settings-look-picker").unwrap();
        assert!((picker.center().x - face.center().x).abs() <= px(1.));
        assert!(picker.top() >= face.bottom());
    }
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|_, cx| {
        let m = s.manager.read(cx);
        assert!(m.picker.is_none());
        assert!(m.settings.is_some());
    });
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    visual.update(|_, cx| assert!(s.manager.read(cx).settings.is_none()));
}

#[test]
fn memory_editor_saves_with_enter_and_stays_open_for_the_next_fact() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(input::bind);
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |m, cx| {
                m.settings = Some(SettingsSection::Memory);
                m.begin_memory_editor(
                    memory_ui::MemoryTarget {
                        bot: s.id.clone(),
                        topic: None,
                        original: None,
                    },
                    window,
                    cx,
                );
                cx.notify();
            })
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    s.window
        .update(visual, |_, w, cx| {
            let m = s.manager.read(cx);
            let field = m.fields[&m.memory.editor.as_ref().unwrap().key].clone();
            w.focus(&field.focus_handle(cx), cx);
        })
        .unwrap();
    visual.simulate_input("Keep UI aligned with React.");
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert!(
        bot::files::read(&s.root, &s.id, "MEMORY.md")
            .unwrap()
            .text
            .unwrap()
            .contains("Keep UI aligned with React.")
    );
    visual.update(|_, cx| {
        let m = s.manager.read(cx);
        let editor = m.memory.editor.as_ref().unwrap();
        assert!(editor.target.original.is_none());
        assert!(m.fields[&editor.key].read(cx).content.is_empty());
    });
}

#[test]
fn bot_work_disclosure_stays_in_chat_and_leaves_details_on_their_page() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                manager.settings = None;
                manager.focus_active(window, cx);
                let transcript = manager.chats[&s.id].update(cx, |chat, cx| {
                    chat.summary.has_messages = true;
                    cx.notify();
                    chat.transcript.clone()
                });
                transcript.update(cx, |view, cx| {
                    let tool = vorkspace_core::tool::ToolCall::new("read", "Read");
                    let row = |role: &str, text: &str| vorkspace_core::transcript::Row {
                        role: role.into(),
                        text: text.into(),
                        first: true,
                        sent_at: None,
                    };
                    view.install_rows(
                        vec![
                            row("user", "Check the files"),
                            row("assistant", "Checking now."),
                            row("tool", &serde_json::to_string(&tool).unwrap()),
                            row("assistant", "All checked."),
                        ],
                        cx,
                    );
                });
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("tool-2").is_none(),
        "completed work starts folded"
    );
    for open in [true, false, true] {
        let receipt = visual
            .debug_bounds("work-fold-1")
            .expect("inline work receipt");
        visual.simulate_click(receipt.center(), Default::default());
        visual.run_until_parked();
        vorkspace_ui::clock::settle_animations(s.window, visual);
        assert_eq!(visual.debug_bounds("tool-2").is_some(), open);
        assert!(visual.debug_bounds("bot-activity").is_none());
        s.window
            .update(visual, |_, _, cx| {
                let manager = s.manager.read(cx);
                assert!(manager.route.is_none());
            })
            .unwrap();
    }
}

#[test]
fn identity_and_context_editors_survive_switches_and_save_to_their_own_files() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(|cx| {
        s.manager.update(cx, |m, cx| {
            m.settings = Some(SettingsSection::Soul);
            let _ = m.soul_page(cx);
            let key = format!("file:{}:SOUL.md", s.id);
            m.fields[&key].update(cx, |f, cx| {
                f.set_text("# Soul\nKeep replies concise.\n".into(), cx)
            });
            m.save_open_file(cx);
        })
    });
    cx.run_until_parked();
    assert_eq!(
        bot::files::read(&s.root, &s.id, "SOUL.md")
            .unwrap()
            .text
            .as_deref(),
        Some("# Soul\nKeep replies concise.\n")
    );
    let saved = Roster::load(&locked(&s.store).unwrap()).unwrap();
    assert_eq!(saved.bots.len(), 1);
    assert_eq!(saved.bots[0].session_id, Some(s.session));
    assert!(saved.hidden_sessions.contains(&s.session));
    let handle: vorkui::AnyWindowHandle = s.window.into();
    handle
        .update(cx, |_, w, cx| {
            s.manager.update(cx, |m, cx| m.create_named(w, cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        s.manager.update(cx, |m, cx| {
            let bot = m.current().unwrap().clone();
            assert_ne!(bot.id, s.id);
            assert_ne!(bot.shape, m.roster.get(&s.id).unwrap().shape);
            m.settings = Some(SettingsSection::Soul);
            let _ = m.soul_page(cx);
            let key = format!("file:{}:SOUL.md", bot.id);
            assert!(
                !m.fields[&key]
                    .read(cx)
                    .content
                    .contains("Keep replies concise")
            );
        })
    });
}
#[test]
fn replay_returns_the_original_document_while_reads_see_the_latest_and_cards_post_once() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let chat = s
        .manager
        .read_with(cx, |manager, _| manager.chats[&s.id].clone());
    chat.update(cx, |view, _| view.set_running_for_test(true));
    let report = |title: &str| json!({"id":"plan","title":title,"body":format!("Body {title}")});
    let mut run = |request: &str, action: &str, input: Value| {
        call(&s, request, action, input, cx)
            .try_recv()
            .unwrap()
            .unwrap()
    };
    let first = run("v1", "artifacts.write", report("First"));
    let revised = run("v2", "artifacts.write", report("Revised"));
    assert_eq!(run("v1", "artifacts.write", report("First")), first);
    assert_eq!(first["body"], "Body First");
    assert_eq!(run("read", "artifacts.read", json!({"id":"plan"})), revised);
    let list = run("list", "artifacts.list", json!({}));
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["title"], "Revised");
    assert!(list[0].get("body").is_none());
    assert!(
        locked(&s.store)
            .unwrap()
            .has_pending_cards(s.session)
            .unwrap()
    );
    chat.update(cx, |view, cx| {
        view.set_running_for_test(false);
        cx.notify();
    });
    cx.run_until_parked();
    let db = locked(&s.store).unwrap();
    assert!(!db.has_pending_cards(s.session).unwrap());
    assert!(db.session(s.session).unwrap().unwrap().has_messages);
    let history = db.load(s.session).unwrap();
    let cards = history
        .rows
        .iter()
        .filter(|row| row.role == "bot-card")
        .map(|row| serde_json::from_str::<Value>(&row.text).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0]["title"], "First");
    assert_eq!(cards[1]["title"], "Revised");
    chat.read_with(cx, |chat, cx| {
        assert_eq!(
            chat.bot_rows(cx)
                .iter()
                .filter(|row| row.role == "bot-card")
                .count(),
            2
        );
        let labels = &chat.transcript.read(cx).card_labels;
        assert_eq!(labels.document(&cards[0], cx).unwrap().title, "Revised");
    });

    // A second writer already consumed its pending card before this window
    // returned. The revision, not the receipt, must refresh the open chat.
    let other = Store::open_existing(db.database_path()).unwrap();
    drop(db);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.deactivate_window();
    visual.simulate_window_visibility(false);
    let input = report("External");
    other
        .admit_app_command(s.session, "v3", "artifacts.write", &input)
        .unwrap();
    other
        .publish_bot_output(&s.id, s.session, "v3", "artifacts.write", &input)
        .unwrap();
    other.append_pending_cards(&s.id, s.session).unwrap();
    assert!(!other.has_pending_cards(s.session).unwrap());
    let revision = other.session_history_revision(s.session).unwrap();
    // An unhidden window can become readable before it gets keyboard focus.
    visual.simulate_window_visibility(true);
    chat.read_with(cx, |chat, cx| {
        let labels = &chat.transcript.read(cx).card_labels;
        assert_eq!(labels.document(&cards[0], cx).unwrap().title, "External");
        assert_eq!(chat.bot_rows(cx).len(), 3);
    });
    assert_eq!(other.session_history_revision(s.session).unwrap(), revision);
}

#[test]
fn app_actions_are_project_scoped_and_mutation_retries_are_idempotent() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    assert!(
        call(
            &s,
            "outside",
            "folders.list",
            json!({"project":"/not-assigned"}),
            cx
        )
        .try_recv()
        .unwrap()
        .is_err()
    );
    let input = json!({"name":"Morning digest","instructions":"Summarize changes without editing","schedule":{"kind":"daily","time":"09:00"}});
    let first = call(&s, "habit", "habits.add", input.clone(), cx)
        .try_recv()
        .unwrap()
        .unwrap();
    let retry = call(&s, "habit", "habits.add", input, cx)
        .try_recv()
        .unwrap()
        .unwrap();
    assert_eq!(first, retry);
    assert_eq!(habits::load(&s.root, &s.id).unwrap().len(), 1);
    assert!(
        call(&s, "habit", "habits.add", json!({"name":"different"}), cx)
            .try_recv()
            .unwrap()
            .is_err()
    );
}

fn selected_working_session(s: &Setup, cx: &mut TestAppContext) -> i64 {
    let summary = locked(&s.store)
        .unwrap()
        .create("codex", &s.project)
        .unwrap();
    let id = summary.id;
    s.window
        .update(cx, |shell, _, cx| {
            shell.register_test_session(summary, cx);
            shell.workspace.open(id);
            shell
                .bot_session_entity(id)
                .unwrap()
                .update(cx, |view, cx| {
                    // Exercise activity projection without starting a provider.
                    view.set_running_for_test(true);
                    cx.emit(SessionChanged::Loaded);
                    cx.notify();
                });
        })
        .unwrap();
    cx.run_until_parked();
    id
}

#[test]
fn app_group_publication_during_folder_move_keeps_selected_work() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let working = selected_working_session(&s, cx);
    let moved = call(
        &s,
        "group-move",
        "folders.move",
        json!({"project":s.project,"sessionId":working,"newFolderName":"Manual"}),
        cx,
    )
    .try_recv()
    .unwrap()
    .unwrap();
    assert_eq!(moved["moved"], true);
    let groups = locked(&s.store).unwrap().groups(&s.project).unwrap();
    assert_eq!(groups.folder_of(working).unwrap().name, "Manual");
    s.window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.bot_groups(&s.project), groups);
            assert_eq!(shell.workspace.active, Some(working));
            assert!(
                shell
                    .bot_session_entity(working)
                    .unwrap()
                    .read(cx)
                    .responding()
            );
        })
        .unwrap();
}

#[test]
fn app_command_unknown_admission_does_not_repeat_a_mutation() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let input = json!({"name":"Only once","instructions":"Read status","schedule":{"kind":"daily","time":"09:00"}});
    locked(&s.store)
        .unwrap()
        .admit_app_command(s.session, "unknown", "habits.add", &input)
        .unwrap();
    assert!(
        call(&s, "unknown", "habits.add", input, cx)
            .try_recv()
            .unwrap()
            .unwrap_err()
            .contains("unconfirmed")
    );
    assert!(habits::load(&s.root, &s.id).unwrap().is_empty());
}
#[test]
fn chat_composer_keeps_add_under_the_box_and_opens_the_model_list() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let handle: vorkui::AnyWindowHandle = s.window.into();
    handle
        .update(cx, |_, w, cx| {
            s.manager.update(cx, |m, cx| m.dismiss_settings(w, cx));
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    let field = visual.debug_bounds("composer-box").unwrap();
    let send = visual.debug_bounds("composer-send").unwrap();
    let attach = visual.debug_bounds("composer-add").unwrap();
    let model = visual.debug_bounds("composer-model").unwrap();
    // BotComposer with controls: send inside the box, `+` and the model
    // on the row beneath it, the model at its right end.
    assert!(field.contains(&send.center()));
    assert!(attach.top() >= field.bottom());
    assert!(model.top() >= field.bottom());
    assert!(model.left() > attach.right());
    assert_eq!(send.size, vorkui::size(px(26.), px(26.)));
    assert_eq!(attach.size, vorkui::size(px(26.), px(26.)));
    let chat = visual.update(|_, cx| s.manager.read(cx).chat().unwrap());
    handle
        .update(visual, |_, w, cx| {
            chat.update(cx, |c, cx| c.toggle_model_menu(w, cx))
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("menu-action-model").is_some());
}

#[test]
fn long_habit_draft_keeps_fields_and_schedule_inside_the_scrolling_page() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(|cx| {
        vorkspace_ui::clock::use_test_clock(cx);
        input::bind(cx);
        crate::popover::bind(cx);
    });
    s.window
        .update(cx, |_, window, cx| {
            window.resize(vorkui::size(px(740.), px(800.)));
            s.manager.update(cx, |m, cx| {
                m.settings = Some(SettingsSection::Habits);
                m.route = Some(Route::NewHabit);
                cx.notify();
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    let draft_name = "A long but valid habit name that fills the narrow panel";
    s.manager.update(visual, |m, cx| {
        m.fields["habit-name"].update(cx, |f, cx| f.set_text(draft_name.into(), cx));
        m.fields["habit-instructions"].update(cx, |f, cx| {
            f.set_text(
                "Report useful updates on the current project.\n".repeat(65),
                cx,
            )
        });
        m.fields["habit-kind"].update(cx, |f, cx| f.set_text("weekly".into(), cx));
        cx.notify();
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    s.window
        .update(visual, |shell, window, cx| {
            shell.select_project(s.project.clone(), window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(
        s.manager
            .read_with(visual, |m, cx| (m.route.clone(), m.value("habit-name", cx))),
        (Some(Route::NewHabit), draft_name.into()),
        "reselecting the current project preserves the open Habit draft"
    );
    let body = visual.debug_bounds("bot-habit-editor").unwrap();
    let name = visual.debug_bounds("bot-habit-name-field").unwrap();
    let schedule = visual.debug_bounds("bot-habit-schedule").unwrap();
    let prompt = visual.debug_bounds("bot-habit-prompt-field").unwrap();
    let create = visual.debug_bounds("bot-habit-save").unwrap();
    assert!(name.size.height >= px(36.));
    assert!(schedule.top() >= name.bottom());
    assert!(prompt.top() > schedule.bottom());
    assert!(prompt.size.height >= px(300.));
    assert!(prompt.size.height <= px(328.));
    for bounds in [name, schedule, prompt] {
        assert!(bounds.left() >= body.left());
        assert!(bounds.right() <= body.right() + px(1.));
    }
    assert!(create.bottom() <= body.top());
    let day = visual.debug_bounds("bot-habit-weekday-picker").unwrap();
    assert!(day.left() >= schedule.left());
    assert!(day.right() <= schedule.right() + px(1.));
    visual.simulate_click(day.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    // Escape returns focus to the trigger; arrow keys reopen the list with
    // the current weekday highlighted, and Enter retains that selection.
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(s.manager.read_with(visual, |m, _| m.picker.is_none()));
    visual.simulate_keystrokes("down");
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(s.manager.read_with(visual, |m, _| m.picker.is_some()));
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert_eq!(
        s.manager
            .read_with(visual, |m, cx| m.value("habit-weekday", cx)),
        "1"
    );
    assert!(s.manager.read_with(visual, |m, _| m.picker.is_none()));
    visual.simulate_click(day.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    let saturday = visual.debug_bounds("menu-action-6").unwrap();
    visual.simulate_click(saturday.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert_eq!(
        s.manager
            .read_with(visual, |m, cx| m.value("habit-weekday", cx)),
        "6"
    );
    // Invalid schedules keep the full draft in place instead of navigating away.
    s.manager.update(visual, |m, cx| {
        m.fields["habit-time"].update(cx, |f, cx| f.set_text("25:00".into(), cx));
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    visual.simulate_click(create.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(
        s.manager
            .read_with(visual, |m, _| m.route == Some(Route::NewHabit))
    );
    assert!(s.manager.read_with(visual, |m, cx| {
        m.fields["habit-instructions"].read(cx).content.len() > 2000
    }));
    assert!(habits::load(&s.root, &s.id).unwrap().is_empty());
    s.manager.update(visual, |m, cx| {
        m.fields["habit-time"].update(cx, |f, cx| f.set_text("09:00".into(), cx));
    });
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    visual.simulate_click(create.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    let saved = habits::load(&s.root, &s.id).unwrap();
    assert_eq!(saved.len(), 1);
    assert!(saved[0].instructions.len() > 2000);
    assert_eq!(saved[0].schedule.schedule_kind, "weekly");
    assert_eq!(saved[0].schedule.day_of_week, 6);
    assert!(s.manager.read_with(visual, |m, _| m.route.is_none()));
}

#[test]
fn habit_detail_preserves_long_content_history_and_actions_without_edit_fields() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    let mut h = Habit::new(
        "A long habit title that should truncate before the action buttons".into(),
        "Review changes and report anything that needs attention.".into(),
        habits::Schedule::default(),
        vorkspace_core::time::now_ms(),
    )
    .unwrap();
    h.id = "layout-history".into();
    h.runs.push(habits::Run {
        at: vorkspace_core::time::now_ms() - 60_000,
        duration_ms: 72_000,
        outcome: "posted".into(),
        report: Some("**Result**\n\nThe project is ready to review.".into()),
        error: None,
    });
    habits::update(&s.root, &s.id, |all| {
        all.push(h.clone());
        Ok(())
    })
    .unwrap();
    s.window
        .update(cx, |shell, _, cx| {
            shell.workspace.right_panel_width = 280.;
            s.manager.update(cx, |m, cx| {
                m.settings = None;
                m.settings = Some(SettingsSection::Habits);
                m.habits = vec![h.clone()];
                m.route = Some(Route::Habit(h.id.clone()));
                cx.notify();
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(
        s.manager
            .read_with(visual, |m, _| !m.fields.contains_key("habit-name"))
    );
    let body = visual.debug_bounds("bot-habit-editor").unwrap();
    let description = visual.debug_bounds("bot-habit-instructions").unwrap();
    let row_id = format!("bot-habit-history-{}-{}", h.id, h.runs[0].at);
    let row = visual
        .debug_bounds(Box::leak(row_id.into_boxed_str()))
        .unwrap();
    assert!(row.top() > description.bottom());
    assert!(description.right() <= body.right());
    for selector in ["bot-habit-run", "bot-habit-toggle", "bot-habit-delete"] {
        let action = visual.debug_bounds(selector).unwrap();
        assert!(action.bottom() <= body.top());
        assert!(action.right() <= body.right());
    }
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(
        visual
            .debug_bounds(Box::leak(
                format!("bot-habit-report-{}-{}", h.id, h.runs[0].at).into_boxed_str()
            ))
            .is_some()
    );
    let toggle = visual.debug_bounds("bot-habit-toggle").unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(!habits::load(&s.root, &s.id).unwrap()[0].enabled);
    assert!(
        s.manager
            .read_with(visual, |m, _| m.route == Some(Route::Habit(h.id.clone())))
    );
    let remove = visual.debug_bounds("bot-habit-delete").unwrap();
    visual.simulate_click(remove.center(), Default::default());
    visual.run_until_parked();
    vorkspace_ui::clock::settle_animations(s.window, visual);
    assert!(habits::load(&s.root, &s.id).unwrap().is_empty());
    assert!(s.manager.read_with(visual, |m, _| m.route.is_none()));
}

#[test]
fn new_habit_click_transfers_settings_focus_after_the_animated_page_mounts() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |m, cx| {
                m.settings = Some(SettingsSection::Habits);
                m.route = None;
                m.focus_active(window, cx);
                cx.notify();
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    s.window
        .update(visual, |_, window, cx| {
            s.manager.read_with(cx, |m, _| {
                assert!(m.settings_focus.is_focused(window));
            });
        })
        .unwrap();
    let advance_focus_frame = |visual: &mut vorkui::VisualTestContext| {
        visual
            .update_window(s.window.into(), |_, window, cx| {
                // Use the untyped window context: callbacks and drawing may
                // update the root Shell, so it must not already be borrowed.
                // Parking executor tasks does not deliver platform frame callbacks.
                // Flush the requested next frame before drawing its focused field.
                assert!(window.simulate_next_frame(cx) > 0);
                window.draw(cx);
            })
            .unwrap();
        visual.run_until_parked();
    };
    // Follow the settings action and focus its field after the page mounts.
    let add = visual.debug_bounds("bot-new-habit").unwrap();
    visual.simulate_click(add.center(), Default::default());
    visual.run_until_parked();
    advance_focus_frame(visual);
    s.window
        .update(visual, |_, window, cx| {
            s.manager.read_with(cx, |m, cx| {
                assert_eq!(m.route, Some(Route::NewHabit));
                assert!(m.fields["habit-name"].focus_handle(cx).is_focused(window));
                assert!(
                    !m.chat()
                        .unwrap()
                        .read(cx)
                        .input
                        .focus_handle(cx)
                        .is_focused(window)
                );
            });
        })
        .unwrap();
    let page = "bot-detail-page-new-habit";
    assert!(visual.debug_bounds(page).is_some());
    // Complete the real page transition, then leave/reopen through its controls.
    for reopen in [false, true] {
        visual
            .update_window(s.window.into(), |_, window, cx| {
                let details = s.manager.read(cx).habit_panel.clone();
                details.update(cx, |v, cx| v.elapsed(std::time::Duration::from_secs(1), cx));
                window.draw(cx);
            })
            .unwrap();
        let back = visual.debug_bounds("bot-page-back").unwrap();
        visual.simulate_click(back.center(), Default::default());
        visual.run_until_parked();
        assert!(s.manager.read_with(visual, |m, _| m.route.is_none()));
        if !reopen {
            vorkspace_ui::clock::settle_animations(s.window, visual);
            let add = visual.debug_bounds("bot-new-habit").unwrap();
            visual.simulate_click(add.center(), Default::default());
            visual.run_until_parked();
            advance_focus_frame(visual);
            s.window
                .update(visual, |_, window, cx| {
                    s.manager.read_with(cx, |m, cx| {
                        assert!(m.fields["habit-name"].focus_handle(cx).is_focused(window))
                    });
                })
                .unwrap();
        }
    }
}

#[test]
fn sidebar_keeps_team_updates_with_chief_and_preserves_personal_replies() {
    let message = bot::peers::request_for_main(
        &Bot {
            id: "main".into(),
            name: "Chief".into(),
            ..Bot::default()
        },
        "Can you check the CLI?",
        None,
        0,
        "cli".into(),
        None,
    )
    .unwrap()
    .0;
    let row = |role: &str, text: &str| vorkspace_core::transcript::Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    };
    let rows = [
        row("assistant", "Here's your answer."),
        row("bot-system", &message),
        row("assistant", "Checking the CLI."),
        row("assistant", "All clear."),
        row("assistant", "**Habit report**\n\nDaily report"),
        row("user", &message),
        row("assistant", "Here's my reply to you."),
    ];
    assert_eq!(rail::unread_replies(&rows[..4], 1), 0);
    assert_eq!(rail::unread_replies(&rows[..4], 2), 0);
    assert_eq!(rail::unread_replies(&rows, 0), 3);
    assert_eq!(rail::unread_replies(&rows, 3), 2);
    assert_eq!(rail::unread_replies(&rows, 6), 1);
    assert_eq!(rail::unread_replies(&rows, rows.len()), 0);
}

#[test]
fn sidebar_bot_only_marks_unread_replies_and_swaps_the_mark_for_options_on_hover() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    s.window
        .update(cx, |_, _, cx| {
            s.manager.update(cx, |m, cx| {
                m.settings = None;
                m.close(cx);
            });
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    let unread_selector: &'static str =
        Box::leak(format!("bot-rail-unread-{}", s.id).into_boxed_str());
    let options_selector: &'static str =
        Box::leak(format!("bot-rail-options-{}", s.id).into_boxed_str());
    let row_selector: &'static str = Box::leak(format!("bot-rail-{}", s.id).into_boxed_str());
    let away = vorkui::point(px(5.), px(5.));
    visual.simulate_mouse_move(away, None, Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    let row = visual.debug_bounds(row_selector).unwrap();
    assert!(visual.debug_bounds(unread_selector).is_none());
    assert!(visual.debug_bounds(options_selector).is_none());
    // Check the painted output too: an idle Bot used to paint a gray
    // status dot here, even with no unread reply and no pointer over it.
    s.window
        .update(visual, |_, window, _| {
            let scale = window.scale_factor();
            assert!(!window.painted_quads().iter().any(|quad| {
                let bounds = quad.bounds;
                bounds.left().0 >= f32::from(row.right() - px(28.)) * scale
                    && bounds.right().0 <= f32::from(row.right() - px(4.)) * scale
                    && bounds.top().0 >= f32::from(row.top()) * scale
                    && bounds.bottom().0 <= f32::from(row.bottom()) * scale
                    && (3. * scale..=8. * scale).contains(&bounds.size.width.0)
                    && (3. * scale..=8. * scale).contains(&bounds.size.height.0)
            }));
        })
        .unwrap();

    let post = |role, text: &str, visual: &mut vorkui::VisualTestContext| {
        s.window
            .update(visual, |_, _, cx| {
                let chat = s.manager.read(cx).chats[&s.id].clone();
                chat.update(cx, |v, cx| v.bot_post_reports(&[(role, text)], cx))
                    .unwrap();
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
    };
    post("user", "My question", visual);
    assert!(visual.debug_bounds(unread_selector).is_none());
    post("assistant", "A new reply", visual);
    let unread = visual
        .debug_bounds(unread_selector)
        .expect("an unseen assistant reply has an accent circle");
    assert_eq!(unread.size, vorkui::size(px(6.), px(6.)));
    assert!(visual.debug_bounds(options_selector).is_none());
    let before_hover = visual.debug_bounds(row_selector).unwrap();
    visual.simulate_mouse_move(before_hover.center(), None, Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        visual.debug_bounds(unread_selector).is_none(),
        "options replace the unread circle on hover"
    );
    let options = visual.debug_bounds(options_selector).unwrap();
    assert_eq!(options.size, vorkui::size(px(24.), px(24.)));
    assert_eq!(options.center(), unread.center());
    assert_eq!(visual.debug_bounds(row_selector).unwrap(), before_hover);
    visual.simulate_click(options.center(), Default::default());
    visual.run_until_parked();
    s.manager.read_with(visual, |m, _| {
        assert!(m.menu.is_some(), "the hover action opens Bot options");
        assert!(m.active.is_none(), "options must not open the Bot");
    });

    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |m, cx| {
                m.menu = None;
                m.open(&s.id, window, cx);
            });
        })
        .unwrap();
    visual.simulate_mouse_move(away, None, Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds(unread_selector).is_none());
    s.window
        .update(visual, |_, _, cx| {
            s.manager.update(cx, |m, cx| {
                assert_eq!(
                    m.roster.get(&s.id).unwrap().seen_rows,
                    m.chats[&s.id].read(cx).bot_rows(cx).len()
                );
                m.close(cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        visual.debug_bounds(unread_selector).is_none(),
        "a reply stays read when the Bot closes"
    );
}

#[test]
fn bot_context_menu_opens_appearance_settings() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(input::bind);
    let s = setup(cx);
    vorkspace_ui::clock::use_test_clock(cx);
    // Leave the Bot, as when a session is open: only the rail remains.
    s.window
        .update(cx, |_, _, cx| {
            s.manager.update(cx, |m, cx| {
                m.settings = None;
                m.active = None;
                cx.notify();
            })
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.run_until_parked();
    let row = s
        .manager
        .read_with(visual, |m, _| m.rail.bounds[&s.id].get())
        .expect("the sidebar lists the Bot");
    let at = row.center();
    visual.simulate_event(vorkui::MouseDownEvent {
        position: at,
        button: MouseButton::Right,
        modifiers: Default::default(),
        click_count: 1,
    });
    visual.simulate_event(vorkui::MouseUpEvent {
        position: at,
        button: MouseButton::Right,
        modifiers: Default::default(),
        click_count: 1,
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-look-picker").is_none());
    assert!(visual.debug_bounds("menu-action-background").is_none());
    let settings = visual.debug_bounds("menu-action-settings").unwrap();
    visual.simulate_click(settings.center(), Default::default());
    visual.run_until_parked();
    let edit = visual.debug_bounds("bot-look-edit").unwrap();
    let preview = visual.debug_bounds("bot-look").unwrap();
    assert!(edit.left() > preview.center().x && edit.bottom() < preview.center().y);
    visual.simulate_click(edit.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-settings-look-picker").is_some());
    // Shapes are tiles, each the Bot wearing it; all sit on one row.
    let shapes = visual.debug_bounds("bot-shape-options").unwrap();
    assert_eq!(
        visual.debug_bounds("bot-shape-squircle").unwrap().top(),
        visual.debug_bounds("bot-shape-tv").unwrap().top()
    );
    assert!(shapes.size.height <= px(44.));
    let shape = visual.debug_bounds("bot-shape-hex").unwrap();
    visual.simulate_click(shape.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-custom-color").is_none());
    // Off-white closes the row: Chief's color is always one click away.
    let off_white = visual.debug_bounds("bot-color-9").unwrap();
    assert_eq!(
        visual.debug_bounds("bot-color-0").unwrap().top(),
        off_white.top()
    );
    let picker = visual.debug_bounds("bot-settings-look-picker").unwrap();
    assert!(off_white.right() <= picker.right());
    visual.simulate_click(off_white.center(), Default::default());
    visual.run_until_parked();
    s.manager.read_with(visual, |m, _| {
        assert_eq!(m.roster.get(&s.id).unwrap().color, bot::COLOR_CHIEF)
    });
    let pink = visual.debug_bounds("bot-color-4").unwrap().center();
    visual.simulate_click(pink, Default::default());
    visual.run_until_parked();
    let custom = visual.debug_bounds("settings-bot-color-button").unwrap();
    assert!(visual.debug_bounds("menu-action-delete").is_none());
    visual.simulate_click(custom.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-custom-color-picker").is_some());
    let (color, badge_shape) = s.manager.read_with(visual, |m, _| {
        let bot = m.roster.get(&s.id).unwrap();
        (bot.color, bot.shape.clone())
    });
    assert_eq!(color, bot::COLORS_BOT[4]);
    assert_eq!(badge_shape, "hex");
    assert!(visual.debug_bounds("menu-action-background").is_none());
}

#[test]
fn reopening_bot_setup_keeps_the_draft_and_cancel_leaves_storage_unchanged() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(input::bind);
    let before = locked(&s.store).unwrap().setting("bot-roster").unwrap();
    let sessions = locked(&s.store).unwrap().sessions().unwrap().len();
    let original_files = bot::files::load(&s.root, &s.id).unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                manager.settings = None;
                manager.create(window, cx);
                assert_eq!(manager.active.as_deref(), Some(s.id.as_str()));
                assert_eq!(manager.roster.bots.len(), 1);
                assert!(
                    manager.fields["bot-name"]
                        .focus_handle(cx)
                        .is_focused(window)
                );
                manager.confirm_creation(window, cx);
                assert!(manager.creating());
            })
        })
        .unwrap();
    visual.run_until_parked();
    s.window
        .update(visual, |shell, window, cx| {
            shell.focus_active(window, cx);
            assert!(
                s.manager.read(cx).fields["bot-name"]
                    .focus_handle(cx)
                    .is_focused(window)
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("bot-create").is_some());
    assert!(visual.debug_bounds("bot-reset").is_none());
    assert!(visual.debug_bounds("bot-delete").is_none());
    visual.simulate_input("   ");
    visual.run_until_parked();
    let create = visual.debug_bounds("bot-create").unwrap();
    visual.simulate_click(create.center(), Default::default());
    visual.run_until_parked();
    let draft_id = s.manager.read_with(visual, |manager, _| {
        assert_eq!(manager.roster.bots.len(), 1);
        manager.creation.as_ref().unwrap().bot.id.clone()
    });
    let soul = visual.debug_bounds("bot-settings-Soul").unwrap();
    visual.simulate_click(soul.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-soul-page").is_some());
    assert!(visual.debug_bounds("bot-create").is_some());
    s.manager.update(visual, |manager, cx| {
        manager.fields[&format!("file:{draft_id}:SOUL.md")].update(cx, |field, cx| {
            field.set_text("Unsaved setup soul".into(), cx)
        });
    });
    assert!(visual.debug_bounds("bot-settings-Memory").is_none());
    let general = visual.debug_bounds("bot-settings-General").unwrap();
    visual.simulate_click(general.center(), Default::default());
    visual.run_until_parked();
    s.manager.read_with(visual, |manager, _| {
        assert_eq!(
            manager.creation.as_ref().unwrap().soul,
            "Unsaved setup soul"
        );
    });
    assert_eq!(
        before,
        locked(&s.store).unwrap().setting("bot-roster").unwrap()
    );
    assert_eq!(
        sessions,
        locked(&s.store).unwrap().sessions().unwrap().len()
    );
    assert!(!s.root.join(&draft_id).exists());
    s.manager.update(visual, |manager, cx| {
        manager.fields["bot-name"]
            .update(cx, |field, cx| field.set_text("Recovered bot".into(), cx));
    });
    visual.run_until_parked();
    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                manager.create(window, cx);
                let draft = manager.creation.as_ref().unwrap();
                assert_eq!(draft.bot.id, draft_id);
                assert_eq!(draft.bot.name, "Recovered bot");
                assert_eq!(draft.bot.projects, vec![s.project.clone()]);
                assert_eq!(draft.soul, "Unsaved setup soul");
                assert_eq!(manager.roster.bots.len(), 1);
                assert!(
                    manager.fields["bot-name"]
                        .focus_handle(cx)
                        .is_focused(window)
                );
            });
        })
        .unwrap();
    visual.run_until_parked();
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    s.manager.read_with(visual, |manager, _| {
        assert!(!manager.creating());
        assert_eq!(manager.active.as_deref(), Some(s.id.as_str()));
        assert_eq!(manager.roster.bots.len(), 1);
    });
    assert_eq!(
        before,
        locked(&s.store).unwrap().setting("bot-roster").unwrap()
    );
    assert_eq!(
        sessions,
        locked(&s.store).unwrap().sessions().unwrap().len()
    );
    let files = bot::files::load(&s.root, &s.id).unwrap();
    assert_eq!(files.soul, original_files.soul);
    assert_eq!(files.memory, original_files.memory);
    assert!(!s.root.join(&draft_id).exists());
}

#[test]
fn create_named_bot_commits_once_with_draft_choices_and_existing_settings_show_reset() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    cx.update(input::bind);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, window, cx| {
            s.manager
                .update(cx, |manager, cx| manager.create(window, cx))
        })
        .unwrap();
    visual.run_until_parked();
    visual.simulate_input("  Ada 🧭  ");
    visual.run_until_parked();
    let draft_id = s.manager.read_with(visual, |manager, _| {
        let bot = &manager.creation.as_ref().unwrap().bot;
        bot.id.clone()
    });
    let soul = visual.debug_bounds("bot-settings-Soul").unwrap();
    visual.simulate_click(soul.center(), Default::default());
    visual.run_until_parked();
    s.manager.update(visual, |manager, cx| {
        manager.fields[&format!("file:{draft_id}:SOUL.md")].update(cx, |field, cx| {
            field.set_text("# Soul\nKeep replies concise.\n".into(), cx)
        });
    });
    assert!(visual.debug_bounds("bot-create").is_some());
    assert!(!s.root.join(&draft_id).exists());
    s.manager.update(visual, |manager, cx| {
        let id = manager.creation.as_ref().unwrap().bot.id.clone();
        manager.edit_settings_bot(
            &id,
            |bot| {
                bot.shape = "hex".into();
                bot.projects.push(s.project.clone());
            },
            cx,
        );
        let draft = manager.creation.as_mut().unwrap();
        draft.provider = Kind::Claude;
        draft.settings.model = Some("chosen-model".into());
        draft.settings.effort = Some("high".into());
        draft.settings.access = AccessMode::ReadOnly;
        draft.settings.fast = true;
        assert_eq!(draft.bot.name, "Ada 🧭");
    });
    visual.run_until_parked();
    let create = visual.debug_bounds("bot-create").unwrap();
    visual.simulate_click(create.center(), Default::default());
    visual.run_until_parked();
    let (id, session) = s.manager.read_with(visual, |manager, cx| {
        assert!(!manager.creating());
        assert_eq!(manager.roster.bots.len(), 2);
        let bot = manager.current().unwrap();
        assert_eq!(bot.id, draft_id);
        assert_eq!(bot.name, "Ada 🧭");
        assert_eq!(bot.shape, "hex");
        assert_eq!(bot.projects, vec![s.project.clone()]);
        assert!(bot.initial_configuration.is_none());
        let view = manager.chat().unwrap();
        assert_eq!(view.read(cx).summary.provider, "claude");
        (bot.id.clone(), bot.session_id.unwrap())
    });
    let saved = Roster::load(&locked(&s.store).unwrap()).unwrap();
    assert_eq!(saved.get(&id).unwrap().name, "Ada 🧭");
    assert_eq!(saved.get(&id).unwrap().shape, "hex");
    let settings = locked(&s.store)
        .unwrap()
        .agent_preferences(session)
        .unwrap()
        .unwrap();
    assert_eq!(settings.model.as_deref(), Some("chosen-model"));
    assert_eq!(settings.effort.as_deref(), Some("high"));
    assert_eq!(settings.access, AccessMode::ReadOnly);
    assert!(settings.fast);
    let files = bot::files::load(&s.root, &id).unwrap();
    assert_eq!(
        files.soul.as_deref(),
        Some("# Soul\nKeep replies concise.\n")
    );
    s.window
        .update(visual, |_, window, cx| {
            s.manager.update(cx, |manager, cx| {
                manager.confirm_creation(window, cx);
                assert_eq!(manager.roster.bots.len(), 2);
                manager.settings = Some(SettingsSection::General);
                cx.notify();
            })
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-reset").is_some());
    assert!(visual.debug_bounds("bot-create").is_none());
    let soul = visual.debug_bounds("bot-settings-Soul").unwrap();
    visual.simulate_click(soul.center(), Default::default());
    visual.run_until_parked();
    s.manager.update(visual, |manager, cx| {
        manager.fields[&format!("file:{id}:SOUL.md")].update(cx, |field, cx| {
            field.set_text("Updated after creation".into(), cx)
        });
        manager.save_open_file(cx);
    });
    visual.run_until_parked();
    assert_eq!(
        bot::files::load(&s.root, &id).unwrap().soul.as_deref(),
        Some("Updated after creation")
    );
}

#[test]
fn new_bot_footer_remains_visible_at_narrow_window_sizes() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, window, cx| {
            s.manager
                .update(cx, |manager, cx| manager.create(window, cx))
        })
        .unwrap();
    for (scale, size) in [
        (60, vorkui::size(px(1100.), px(800.))),
        (100, vorkui::size(px(1100.), px(800.))),
        (160, vorkui::size(px(1100.), px(800.))),
        (60, vorkui::size(px(640.), px(500.))),
        (100, vorkui::size(px(640.), px(500.))),
        (160, vorkui::size(px(640.), px(500.))),
    ] {
        s.window
            .update(visual, |shell, window, cx| {
                shell.workspace.preferences.ui_scale = scale;
                cx.set_global(shell.workspace.preferences.clone());
                window.set_ui_scale(scale as f32 / 100., cx);
                cx.notify();
            })
            .unwrap();
        visual.simulate_resize(size);
        visual.run_until_parked();
        let dialog = visual.debug_bounds("bot-settings-dialog").unwrap();
        let viewport = visual.update(|window, _| window.viewport_size());
        // VorkUI snaps explicit heights and each 1px inset before layout. Compare
        // physical pixels so fractional zoom preserves the exact frame closure.
        let (expected_height, density) = visual.update(|window, _| {
            (
                window.pixel_snap(px(680.).min(viewport.height - px(32.)))
                    - window.pixel_snap(px(1.)) * 2.,
                window.scale_factor(),
            )
        });
        let device_pixel = |value: vorkui::Pixels| (value.as_f32() * density).round() as i32;
        assert_eq!(
            device_pixel(dialog.size.height),
            device_pixel(expected_height),
            "the dialog content must fill the fixed-height popover"
        );
        let footer = visual.debug_bounds("bot-settings-footer").unwrap();
        let navigation = visual.debug_bounds("bot-settings-navigation").unwrap();
        assert_eq!(
            device_pixel(navigation.bottom()),
            device_pixel(dialog.bottom())
        );
        assert_eq!(device_pixel(footer.bottom()), device_pixel(dialog.bottom()));
        assert_eq!(
            device_pixel(
                visual
                    .debug_bounds("bot-general-settings")
                    .unwrap()
                    .bottom()
            ),
            device_pixel(footer.top())
        );
        let create = visual.debug_bounds("bot-create").unwrap();
        assert!(create.bottom() <= dialog.bottom());
        assert!(create.top() >= footer.top());
        assert!(create.right() <= dialog.right());
        let look = visual.debug_bounds("bot-look").unwrap();
        let name = visual.debug_bounds("bot-name-field").unwrap();
        assert!(name.top() >= look.bottom());
        visual.simulate_mouse_move(look.center(), None, Default::default());
        visual.run_until_parked();
        if viewport.width >= px(780.) {
            let model = visual.debug_bounds("bot-model-settings").unwrap();
            assert!(model.left() > name.right());
            let identity_center = (look.top() + name.bottom()) / 2.;
            assert!((identity_center - model.center().y).abs() <= px(1.));
        }
    }
}

#[test]
fn a_chat_load_that_ends_without_a_chat_is_still_announced() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let heard = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = heard.clone();
    let _listening = cx.update(|cx| {
        cx.subscribe(&s.manager, move |bots, event: &Changed, cx| {
            if matches!(event, Changed::Display) && !bots.read(cx).loading_chat() {
                count.set(count.get() + 1);
            }
        })
    });
    s.manager.update(cx, |bots, cx| {
        bots.load_bot_chat(&s.id, None, cx);
        // The Bot leaves this list meanwhile, in an edit that is not saved yet,
        // so nothing but the load itself has news.
        bots.pending_roster_writes += 1;
        bots.roster.bots.clear();
        assert!(bots.loading_chat());
    });
    assert_eq!(heard.get(), 0);
    cx.run_until_parked();
    s.manager
        .read_with(cx, |bots, _| assert!(!bots.loading_chat()));
    assert_eq!(heard.get(), 1);
}

#[test]
fn an_empty_bot_chat_offers_starters_that_fill_the_composer() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, w, cx| {
            s.manager.update(cx, |m, cx| {
                m.dismiss_settings(w, cx);
            })
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let starter = visual
        .debug_bounds("bot-starter-0")
        .expect("an empty Bot chat offers a first message");
    visual.simulate_click(starter.center(), Default::default());
    visual.run_until_parked();
    let text = s.manager.read_with(visual, |m, cx| {
        m.chat()
            .map(|chat| chat.read(cx).input.read(cx).content.to_string())
            .unwrap_or_default()
    });
    assert!(text.starts_with("What changed in"), "{text}");
}

#[test]
fn opening_a_project_from_a_bot_leaves_the_bot_for_that_project() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, w, cx| {
            s.manager.update(cx, |m, cx| m.dismiss_settings(w, cx))
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        s.manager.read_with(visual, |m, _| m.active.is_some()),
        "the Bot is open"
    );
    // The header's project picker opens the Bot's own project explicitly.
    s.window
        .update(visual, |shell, w, cx| {
            shell.open_project_from_user(s.project.clone(), w, cx)
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let (bot_open, active) = s
        .window
        .update(visual, |shell, _, cx| {
            (s.manager.read(cx).active.is_some(), shell.workspace.active)
        })
        .unwrap();
    assert!(!bot_open, "clicking the project row left the Bot");
    assert!(active.is_some(), "the project's session is shown");
}

#[test]
fn new_session_from_a_visible_bot_shows_the_new_session() {
    let cx = &mut vorkui::TestAppContext::new();
    let s = setup(cx);
    let visual = &mut vorkui::VisualTestContext::from_window(s.window.into(), cx);
    s.window
        .update(visual, |_, w, cx| {
            s.manager.update(cx, |m, cx| m.dismiss_settings(w, cx))
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    // The app menu's New Session (⌘N) while the Bot fills the pane.
    visual.dispatch_action(crate::shell::NewCodex);
    visual.run_until_parked();
    visual.refresh().unwrap();
    let (on_bot, active) = s
        .window
        .update(visual, |shell, _, _| {
            (
                shell
                    .workspace
                    .active
                    .is_some_and(|id| shell.is_bot_pane(id)),
                shell.workspace.active,
            )
        })
        .unwrap();
    assert!(active.is_some());
    assert!(!on_bot, "the new session is shown, not the Bot");
}

#[test]
fn peer_discovery_checks_target_permissions_without_opening_cold_chats() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let target = s.manager.update(cx, |bots, cx| {
        bots.chats[&s.id].update(cx, |chat, _| chat.settings.access = AccessMode::Auto);
        let mut other = bots.roster.draft();
        other.name = "Peer".into();
        let session = locked(&s.store)
            .unwrap()
            .create_configured(
                "codex",
                &s.project,
                Some("Peer"),
                &Settings {
                    access: AccessMode::FullAccess,
                    ..Default::default()
                },
            )
            .unwrap();
        other.session_id = Some(session.id);
        bots.roster.create(other).unwrap();
        bots.save(cx);
        session.id
    });
    cx.run_until_parked();
    let discover = |cx: &mut TestAppContext, request: &str| {
        let reply = call(&s, request, "bots.list", json!({}), cx)
            .try_recv()
            .unwrap()
            .unwrap();
        assert_eq!(reply["bots"][0]["name"], "Peer");
        reply["bots"][0]["canDelegate"].as_bool().unwrap()
    };
    assert!(!discover(cx, "broader-access"));
    locked(&s.store)
        .unwrap()
        .save_agent_preferences(
            target,
            &Settings {
                access: AccessMode::Supervised,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(discover(cx, "allowed"));
    assert_eq!(s.manager.read_with(cx, |bots, _| bots.chats.len()), 1);
}

#[test]
fn direct_peers_wait_for_live_delivery_and_reuse_the_command_receipt() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |bots, cx| {
                bots.create_named(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();

    let (target, source, destination) = s.manager.read_with(cx, |bots, _| {
        let target = bots.active.clone().unwrap();
        assert_ne!(s.id, target);
        (
            target.clone(),
            bots.chats[&s.id].clone(),
            bots.chats[&target].clone(),
        )
    });
    source.update(cx, |chat, _| {
        chat.settings.access = AccessMode::Auto;
        chat.set_running_for_test(true);
    });
    let controls = destination.update(cx, |chat, cx| {
        chat.settings.access = AccessMode::Supervised;
        chat.input.update(cx, |input, cx| {
            input.set_text("Keep my unsent draft".into(), cx)
        });
        chat.test_live_controls()
    });

    let request = |cx: &mut TestAppContext, request_id: &str, run_id: Option<String>, peer_hop| {
        let (reply, result) = mpsc::channel();
        s.window
            .update(cx, |_, window, cx| {
                s.manager.update(cx, |bots, cx| {
                    bots.app_call(
                        bot::bridge::Call {
                            request_origin: None,
                            session: s.session,
                            run_id,
                            peer_hop,
                            peer_request: None,
                            request_id: request_id.into(),
                            action: "bots.send".into(),
                            input: json!({"to":target,"message":"Review the report"}),
                            reply,
                        },
                        window,
                        cx,
                    );
                });
            })
            .unwrap();
        cx.run_until_parked();
        result
    };

    let refused = request(cx, "live-peer", Some("retired-run".into()), 0)
        .try_recv()
        .unwrap();
    assert!(refused.unwrap_err().contains("no longer owns"));
    assert!(controls.try_recv().is_err());
    assert!(
        !locked(&s.store)
            .unwrap()
            .app_command_known(s.session, "live-peer")
            .unwrap()
    );

    let capped = request(cx, "runner-bound", None, bot::peers::MAX_HOPS)
        .try_recv()
        .unwrap();
    assert!(capped.unwrap_err().contains("too many Bots"));
    assert!(controls.try_recv().is_err());

    let result = request(cx, "live-peer", None, 0);
    let message = controls
        .try_recv()
        .expect("send reaches the active CLI controls");
    let vorkspace_core::agent::Decision::Send(input) = message.decision else {
        panic!("expected live input");
    };
    assert!(input.internal);
    assert_eq!(input.peer_hop, 1);
    let (origin, body) = bot::peers::presentation(&input.text).unwrap();
    assert_eq!(origin.id, s.id);
    assert_eq!(body, "Review the report");
    assert!(
        result.try_recv().is_err(),
        "control channel acceptance alone is not delivery"
    );
    assert!(controls.try_recv().is_err());

    destination.update(cx, |chat, cx| {
        chat.test_peer_result(
            input.id,
            Err("The recipient CLI is closing\n/private/provider-trace".into()),
        );
        assert_eq!(chat.input.read(cx).content, "Keep my unsent draft");
    });
    cx.run_until_parked();
    let error = result.try_recv().unwrap().unwrap_err();
    assert_eq!(error, "Check the recipient’s chat before trying again.");
    assert_eq!(
        request(cx, "live-peer", None, 0)
            .try_recv()
            .unwrap()
            .unwrap_err(),
        error
    );
    assert!(
        controls.try_recv().is_err(),
        "checking the same request cannot dispatch it again"
    );

    // The runner stamps each operator call at the point it is received.
    // The last permitted hop must reach the recipient with the cap intact.
    let result = request(cx, "last-hop", None, bot::peers::MAX_HOPS - 1);
    let control = controls.try_recv().unwrap();
    let vorkspace_core::agent::Decision::Send(input) = control.decision else {
        panic!("expected live input");
    };
    assert_eq!(input.peer_hop, bot::peers::MAX_HOPS);
    destination.update(cx, |chat, _| chat.test_peer_result(input.id, Ok(())));
    cx.run_until_parked();
    assert_eq!(result.try_recv().unwrap().unwrap()["accepted"], true);
}

#[test]
fn delayed_operator_effect_requires_its_original_turn_to_remain_active() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let (reply, result) = mpsc::channel();
    s.window
        .update(cx, |_, window, cx| {
            s.manager.update(cx, |bots, cx| {
                let actor = bots.calling_view(s.session, cx).unwrap();
                actor.update(cx, |view, _| view.set_running_for_test(true));
                bots.app_call(
                    bot::bridge::Call {
                        request_origin: None,
                        session: s.session,
                        run_id: None,
                        peer_hop: 0,
                        peer_request: None,
                        request_id: "late-memory".into(),
                        action: "memory.add".into(),
                        input: json!({"fact":"A note from an expired turn"}),
                        reply,
                    },
                    window,
                    cx,
                );
                actor.update(cx, |view, _| view.set_running_for_test(false));
            });
        })
        .unwrap();
    cx.run_until_parked();
    let error = result.try_recv().unwrap().unwrap_err();
    assert!(error.contains("requires an active Bot turn"), "{error}");
    let file = bot::memory::read(&s.root, &s.id, None).unwrap();
    assert!(
        !file
            .text
            .as_deref()
            .unwrap_or_default()
            .contains("expired turn")
    );
}
