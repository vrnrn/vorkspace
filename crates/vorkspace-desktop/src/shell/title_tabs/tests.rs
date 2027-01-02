use super::*;
use crate::shell::tests::window;

#[test]
fn finished_bot_tabs_only_close_read_standalone_sessions_and_recheck_the_menu() {
    let cx = &mut vorkui::TestAppContext::new();
    let (win, _, active) = crate::shell::home::tests::work_window(cx, 6);
    win.update(cx, |shell, w, cx| {
        let shared = shell.app_core.read(cx).bot_roster.read(cx);
        let tasks = &shared.committed().unwrap().bots[0].tasks;
        let ids: Vec<_> = tasks.iter().map(|task| task.session).collect();
        let [done, pinned, draft, unread, continued, focus] = ids[..] else {
            panic!("expected six tasks")
        };
        assert_eq!(active, focus);
        for &id in &ids {
            shell.workspace.open(id);
        }
        shell.directory.edit(pinned, |row| row.summary.pinned = true);
        shell.directory.edit(draft, |row| row.draft = true);
        shell.directory.edit(continued, |row| row.summary.updated_at = u64::MAX);
        shell.workspace.unseen_finished.insert(unread, Completion::Done);
        assert_eq!(shell.finished_bot_tabs(&ids, cx), [done]);
        let (_, items, _, _) = shell.menu_items(&MenuTarget::Tab(focus), &mut Vec::new(), w, cx);
        let offers_cleanup = |item: &MenuItem| {
            matches!(item, MenuItem::Action(action) if action.id == "finished-bots" && !action.danger)
        };
        assert!(items.iter().any(offers_cleanup));
        shell.directory.edit(done, |row| row.draft = true);
        shell.run_menu(MenuTarget::Tab(focus), "finished-bots", None, w, cx);
        assert!(shell.workspace.tabs.contains(&done));
        shell.directory.edit(done, |row| row.draft = false);
        shell.run_menu(MenuTarget::Tab(focus), "finished-bots", None, w, cx);
        assert!(!shell.workspace.tabs.contains(&done));
        assert!(shell.has_session(done, cx));
        assert_eq!(shell.workspace.active_tab(), Some(active));
        assert!(ids[1..].iter().all(|id| shell.workspace.tabs.contains(id)));
        let (_, items, _, _) = shell.menu_items(&MenuTarget::Tab(focus), &mut Vec::new(), w, cx);
        assert!(!items.iter().any(offers_cleanup));
    }).unwrap();
}

#[test]
fn command_w_closes_search_and_restores_conversation() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        bind_keys(cx);
        crate::input::bind(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let (window, _, session) = window(cx);
    let chat = window
        .update(cx, |shell, w, cx| {
            shell.open(session, w, cx);
            let chat = shell.sessions[&session].clone();
            chat.update(cx, |chat, cx| {
                chat.set_running_for_test(true);
                chat.input.update(cx, |input, cx| {
                    input.set_text("unsent conversation draft".into(), cx)
                });
            });
            shell.focus_active(w, cx);
            chat
        })
        .unwrap();
    let strip = window
        .update(cx, |shell, w, cx| {
            let strip = shell.workspace.tabs.clone();
            shell.focus_search(w, cx);
            if let Some(search) = &shell.pages.search {
                search
                    .view
                    .read(cx)
                    .input
                    .clone()
                    .update(cx, |input, cx| input.set_text("saved search".into(), cx));
            }
            strip
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert!(shell.workspace.active_tab().is_none());
            assert!(shell.pages.search.is_some());
            assert_eq!(shell.workspace.tabs, strip);
            assert!(shell.visible_tabs(cx).contains(&session));
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-w");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.workspace.active_tab(), Some(session));
            assert_eq!(shell.workspace.tabs, strip);
            assert_eq!(shell.sessions[&session], chat);
            let chat = chat.read(cx);
            assert!(chat.responding(), "page close must not cancel parked work");
            assert_eq!(chat.input.read(cx).content, "unsent conversation draft");
            assert!(chat.input.focus_handle(cx).is_focused(w));
            assert_eq!(shell.pages.saved_search.as_ref().unwrap().0, "saved search");
        })
        .unwrap();
}

#[test]
fn command_w_parks_bot_work_and_draft_and_restores_conversation() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        bind_keys(cx);
        crate::input::bind(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let (window, other, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell
                .bot_manager()
                .update(cx, |bots, cx| bots.create_named(w, cx));
        })
        .unwrap();
    cx.run_until_parked();
    let (bot_tab, chat) = window
        .update(cx, |shell, _, cx| {
            let manager = shell.bot_manager();
            let bots = manager.read(cx);
            let bot_tab = shell.workspace.active_tab().unwrap();
            let chat = bots.chat().unwrap();
            assert_eq!(shell.visible_tabs(cx), [other, session, bot_tab]);
            chat.update(cx, |chat, cx| {
                chat.set_running_for_test(true);
                chat.input.update(cx, |input, cx| {
                    input.set_text("unsent bot draft".into(), cx)
                });
            });
            (bot_tab, chat)
        })
        .unwrap();
    cx.simulate_keystrokes(window.into(), "cmd-w");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert!(!shell.bot_active());
            assert!(!shell.workspace.tabs.contains(&bot_tab));
            assert_eq!(shell.workspace.active_tab(), Some(session));
            assert!(
                shell.sessions[&session]
                    .read(cx)
                    .input
                    .focus_handle(cx)
                    .is_focused(w)
            );
            assert!(chat.read(cx).responding());
            assert_eq!(chat.read(cx).input.read(cx).content, "unsent bot draft");
            shell.open_title_tab(&bot_tab, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.bot_manager().read(cx).chat(), Some(chat.clone()));
            assert_eq!(shell.workspace.active_tab(), Some(bot_tab));
            assert_eq!(
                shell.visible_tabs(cx).len(),
                3,
                "reopening creates one Bot tab"
            );
            assert!(chat.read(cx).responding());
            assert_eq!(chat.read(cx).input.read(cx).content, "unsent bot draft");
        })
        .unwrap();
}

#[test]
fn one_bot_tab_keeps_its_chat_and_order_across_projects_and_restart() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, other, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |m, cx| {
                m.create_named(w, cx);
                m.dismiss_settings(w, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let bot = window
        .update(cx, |shell, _, cx| {
            let bot = shell.workspace.active_tab().unwrap();
            shell.reorder_title_tab(&bot, 0, cx);
            shell.publish_layout(cx);
            bot
        })
        .unwrap();
    cx.run_until_parked();
    let (store, summaries, saved) = window
        .update(cx, |shell, _, _| {
            let db = locked(&shell.store).unwrap();
            (
                shell.store.clone(),
                db.sessions().unwrap(),
                db.ui_state().unwrap(),
            )
        })
        .unwrap();
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    let reopened = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| Shell::new(store, summaries, "/work/vorkspace".into(), saved, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    reopened
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.visible_tabs(cx), [bot, other, session]);
            assert_eq!(shell.workspace.active_tab(), Some(bot));
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            assert!(chat.read(cx).input.focus_handle(cx).is_focused(w));
            shell.select_project("/work/another-project".into(), w, cx);
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert!(shell.visible_tabs(cx).contains(&bot));
            assert!(shell.visible_tabs(cx).contains(&session));
            shell.open_title_tab(&bot, w, cx);
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.bot_manager().read(cx).chat(), Some(chat));
            shell.select_project("/work/vorkspace".into(), w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    reopened
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.workspace.active_tab(), Some(bot));
            assert_eq!(shell.visible_tabs(cx), [bot, other, session]);
        })
        .unwrap();
}

#[test]
fn rapid_new_tabs_follow_request_order() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, other, first) = window(cx);
    let providers = [Kind::Claude, Kind::Codex, Kind::Claude, Kind::Codex];
    window
        .update(cx, |shell, _, cx| {
            for provider in providers {
                shell.create(provider, cx);
            }
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let tabs = shell.visible_tabs(cx);
            assert_eq!(tabs.len(), 6);
            assert_eq!(tabs[..2], [other, first]);
            for (tab, provider) in tabs[2..].iter().zip(providers) {
                assert_eq!(shell.sessions[tab].read(cx).summary.provider, provider.id());
            }
            assert_eq!(shell.workspace.active_tab().as_ref(), tabs.last());
        })
        .unwrap();
}

#[test]
fn archiving_a_bot_prunes_its_saved_tabs() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let selected = window
        .update(cx, |shell, _, _cx| {
            let selected = shell.workspace.active_tab().unwrap();
            assert!(matches!(
                shell.workspace.app_panes[&selected],
                crate::workspace::AppPane::Bot(_)
            ));
            selected
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    let delete = visual.debug_bounds("bot-delete").unwrap();
    visual.simulate_click(delete.center(), Default::default());
    visual.run_until_parked();
    visual.simulate_prompt_answer("Archive");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.visible_tabs(cx).contains(&selected));
            assert!(!shell.workspace.tabs.contains(&selected));
            assert!(
                !shell
                    .workspace
                    .scope_focus
                    .values()
                    .any(|tab| tab == &selected)
            );
            let raw = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let saved: Workspace = serde_json::from_str(&raw).unwrap();
            assert!(!saved.tabs.contains(&selected));
            assert!(!saved.scope_focus.values().any(|tab| tab == &selected));
        })
        .unwrap();
}

#[test]
fn bot_tab_reconciliation_preserves_unavailable_rosters() {
    let cx = &mut vorkui::TestAppContext::new();
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(window, cx);
                bots.dismiss_settings(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let selected = shell.workspace.active_tab().unwrap();
            assert!(!shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.tabs.contains(&selected));
            let pane = shell
                .workspace
                .app_pane(crate::workspace::AppPane::Bot("deleted-bot".into()))
                .unwrap();
            shell.workspace.open(pane);
            let stale = pane;
            shell.remember_active_title_tab();
            shell
                .bot_manager()
                .update(cx, |bots, _| bots.roster_loaded = false);
            assert!(!shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.tabs.contains(&stale));
            shell
                .bot_manager()
                .update(cx, |bots, _| bots.roster_loaded = true);
            assert!(shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.tabs.contains(&selected));
            assert!(!shell.workspace.tabs.contains(&stale));
            assert!(
                !shell
                    .workspace
                    .scope_focus
                    .values()
                    .any(|tab| tab == &stale)
            );
        })
        .unwrap();
}
