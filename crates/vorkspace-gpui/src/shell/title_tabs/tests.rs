use super::*;
use crate::{shell::tests::window, workspace::AppView};
use gpui::TestAppContext;

#[gpui::test]
fn command_w_closes_workspace_pages_and_restores_conversation(cx: &mut TestAppContext) {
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
    for page in [
        TitleTab::Search,
        TitleTab::App(AppView::Notes),
        TitleTab::App(AppView::Automations),
    ] {
        let strip = window
            .update(cx, |shell, w, cx| {
                let strip = shell.workspace.title_order.clone();
                shell.open_title_tab(&page, w, cx);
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
                let opened = shell.active_title_tab(cx).unwrap();
                assert!(matches!(opened, TitleTab::Workspace(id) if id != session));
                assert!(shell.workspace.title_order.contains(&opened));
                assert!(shell.visible_tabs(cx).contains(&opened));
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "cmd-w");
        cx.run_until_parked();
        window
            .update(cx, |shell, w, cx| {
                assert_eq!(
                    shell.active_title_tab(cx),
                    Some(TitleTab::Workspace(session))
                );
                assert_eq!(shell.workspace.title_order, strip);
                assert_eq!(shell.sessions[&session], chat);
                let chat = chat.read(cx);
                assert!(chat.responding(), "page close must not cancel parked work");
                assert_eq!(chat.input.read(cx).content, "unsent conversation draft");
                assert!(chat.input.focus_handle(cx).is_focused(w), "{page:?}");
                if page == TitleTab::Search {
                    assert_eq!(shell.pages.saved_search.as_ref().unwrap().0, "saved search");
                }
            })
            .unwrap();
    }
}

#[gpui::test]
fn search_opened_from_notes_returns_to_notes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        bind_keys(cx);
        crate::input::bind(cx);
    });
    let (window, _, _) = window(cx);
    let notes_tab = window
        .update(cx, |shell, w, cx| {
            shell.open_notes(w, cx);
            shell.active_title_tab(cx).unwrap()
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| shell.open_app_search(w, cx))
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "cmd-w");
    cx.run_until_parked();
    window
        .update(cx, |shell, w, cx| {
            assert_eq!(shell.active_title_tab(cx), Some(notes_tab.clone()));
            assert_eq!(shell.workspace.active, notes_tab.session());
            assert!(
                shell
                    .page_tabs
                    .notes
                    .as_ref()
                    .unwrap()
                    .focus_handle(cx)
                    .is_focused(w)
            );
        })
        .unwrap();
}

#[gpui::test]
fn command_w_parks_bot_work_and_draft_and_restores_conversation(cx: &mut TestAppContext) {
    cx.update(|cx| {
        bind_keys(cx);
        crate::input::bind(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let (window, other, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(vec!["/work/vorkspace".into()], w, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    let (bot_tab, chat) = window
        .update(cx, |shell, _, cx| {
            let manager = shell.bot_manager();
            let bots = manager.read(cx);
            let bot_tab = shell.active_title_tab(cx).unwrap();
            let chat = bots.chat().unwrap();
            assert_eq!(
                shell.visible_tabs(cx),
                [
                    TitleTab::Workspace(other),
                    TitleTab::Workspace(session),
                    bot_tab.clone()
                ]
            );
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
            assert!(!shell.bot_active(cx));
            assert!(!shell.workspace.title_order.contains(&bot_tab));
            assert_eq!(
                shell.active_title_tab(cx),
                Some(TitleTab::Workspace(session))
            );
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
            assert_eq!(shell.active_title_tab(cx), Some(bot_tab));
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

#[gpui::test]
fn one_bot_tab_keeps_its_chat_and_order_across_projects_and_restart(cx: &mut TestAppContext) {
    let (window, other, session) = window(cx);
    window
        .update(cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |m, cx| {
                m.create_named(vec!["/work/vorkspace".into()], w, cx);
                m.dismiss_settings(w, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let bot = window
        .update(cx, |shell, _, cx| {
            let bot = shell.active_title_tab(cx).unwrap();
            shell.reorder_title_tab(&bot, 0, cx);
            shell.persist(cx);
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
            cx.new(|cx| Shell::new(store, summaries, "/work/vorkspace".into(), saved, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    reopened
        .update(cx, |shell, w, cx| {
            assert_eq!(
                shell.visible_tabs(cx),
                [
                    bot.clone(),
                    TitleTab::Workspace(other),
                    TitleTab::Workspace(session)
                ]
            );
            assert_eq!(shell.active_title_tab(cx), Some(bot.clone()));
            let chat = shell.bot_manager().read(cx).chat().unwrap();
            assert!(chat.read(cx).input.focus_handle(cx).is_focused(w));
            shell.open(session, w, cx);
            shell.select_project("/work/another-project".into(), w, cx);
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert!(shell.visible_tabs(cx).contains(&bot));
            assert!(
                shell
                    .visible_tabs(cx)
                    .contains(&TitleTab::Workspace(session))
            );
            shell.open_title_tab(&bot, w, cx);
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.bot_manager().read(cx).chat(), Some(chat));
            shell.select_project("/work/vorkspace".into(), w, cx);
            assert_eq!(
                shell.visible_tabs(cx),
                [
                    bot.clone(),
                    TitleTab::Workspace(other),
                    TitleTab::Workspace(session)
                ]
            );
            shell.open_title_tab(&bot, w, cx);
        })
        .unwrap();
    cx.run_until_parked();
    reopened
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.active_title_tab(cx), Some(bot.clone()));
            let tabs = shell.visible_tabs(cx);
            assert_eq!(tabs[0], bot);
            assert_eq!(tabs[1], TitleTab::Workspace(other));
            assert_eq!(tabs[2], TitleTab::Workspace(session));
            assert_eq!(tabs.iter().filter(|tab| **tab == bot).count(), 1);
        })
        .unwrap();
}

#[gpui::test]
fn rapid_new_tabs_follow_request_order(cx: &mut TestAppContext) {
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
            assert_eq!(
                tabs[..2],
                [TitleTab::Workspace(other), TitleTab::Workspace(first)]
            );
            for (tab, provider) in tabs[2..].iter().zip(providers) {
                assert_eq!(
                    shell.sessions[&tab.session().unwrap()]
                        .read(cx)
                        .summary
                        .provider,
                    provider.id()
                );
            }
            assert_eq!(shell.active_title_tab(cx).as_ref(), tabs.last());
        })
        .unwrap();
}

#[gpui::test]
fn project_round_trip_restores_the_selected_bot(cx: &mut TestAppContext) {
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(vec!["/work/vorkspace".into()], window, cx);
                bots.dismiss_settings(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let selected = window
        .update(cx, |shell, window, cx| {
            let selected = shell.active_title_tab(cx).unwrap();
            assert!(matches!(selected, TitleTab::Workspace(_)));
            shell.select_project("/work/another-project".into(), window, cx);
            selected
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, window, cx| {
            shell.select_project("/work/vorkspace".into(), window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            assert_eq!(shell.active_title_tab(cx), Some(selected.clone()));
            assert_eq!(
                shell.workspace.scope_focus.get(&shell.tab_scope()),
                Some(&selected)
            );
        })
        .unwrap();
}

#[gpui::test]
fn deleting_a_bot_prunes_its_saved_tabs(cx: &mut TestAppContext) {
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(vec!["/work/vorkspace".into()], window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    let selected = window
        .update(cx, |shell, _, cx| {
            let selected = shell.active_title_tab(cx).unwrap();
            assert!(matches!(selected, TitleTab::Workspace(_)));
            selected
        })
        .unwrap();
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    let delete = visual.debug_bounds("bot-delete").unwrap();
    visual.simulate_click(delete.center(), Default::default());
    visual.run_until_parked();
    visual.simulate_prompt_answer("Delete");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.visible_tabs(cx).contains(&selected));
            assert!(!shell.workspace.title_order.contains(&selected));
            assert!(
                !shell
                    .workspace
                    .scope_focus
                    .values()
                    .any(|tab| tab == &selected)
            );
            let raw = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let saved: Workspace = serde_json::from_str(&raw).unwrap();
            assert!(!saved.title_order.contains(&selected));
            assert!(!saved.scope_focus.values().any(|tab| tab == &selected));
        })
        .unwrap();
}

#[gpui::test]
fn bot_tab_reconciliation_preserves_hidden_and_unavailable_rosters(cx: &mut TestAppContext) {
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, window, cx| {
            shell.bot_manager().update(cx, |bots, cx| {
                bots.create_named(vec!["/work/vorkspace".into()], window, cx);
                bots.dismiss_settings(window, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let selected = shell.active_title_tab(cx).unwrap();
            shell.workspace.preferences.bots = false;
            assert!(!shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.title_order.contains(&selected));
            let pane = shell
                .workspace
                .app_pane(
                    crate::workspace::AppPane::Bot("deleted-bot".into()),
                    shell.workspace.project.clone(),
                    shell.working_copy().into(),
                )
                .unwrap();
            shell.workspace.open(pane);
            let stale = TitleTab::Workspace(pane);
            shell.remember_title_tab(stale.clone());
            shell
                .bot_manager()
                .update(cx, |bots, _| bots.roster_loaded = false);
            assert!(!shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.title_order.contains(&stale));
            shell
                .bot_manager()
                .update(cx, |bots, _| bots.roster_loaded = true);
            assert!(shell.prune_deleted_bot_tabs(cx));
            assert!(shell.workspace.title_order.contains(&selected));
            assert!(!shell.workspace.title_order.contains(&stale));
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
