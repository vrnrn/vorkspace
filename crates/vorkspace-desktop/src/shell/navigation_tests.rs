//! What each way of opening something leaves behind. Chats, Bots, documents,
//! files, Search and Settings differ on purpose: only chats and files join
//! Back and Forward, and only app panes close Settings.
use super::*;
use crate::{file_tools::file_pane::FileTab, shell::tests::window as fixture, workspace::AppPane};
use vorkui::{TestAppContext, WindowHandle};

struct Walk<'a> {
    cx: &'a mut TestAppContext,
    window: WindowHandle<Shell>,
    names: Vec<(i64, &'static str)>,
    log: Vec<String>,
}

impl Walk<'_> {
    fn name(names: &[(i64, &'static str)], id: i64) -> String {
        names
            .iter()
            .find(|(known, _)| *known == id)
            .map_or_else(|| "?".into(), |(_, name)| (*name).to_owned())
    }

    fn step(
        &mut self,
        label: &str,
        act: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>),
    ) {
        self.window.update(self.cx, act).unwrap();
        self.cx.run_until_parked();
        let names = self.names.clone();
        let line = self
            .window
            .update(self.cx, |shell, window, cx| {
                let name = |id: i64| Self::name(&names, id);
                let list = |ids: &[i64]| ids.iter().map(|id| name(*id)).collect::<Vec<_>>().join(" ");
                let active = shell.workspace.active.map_or("-".into(), name);
                let scope = shell.workspace.scope_focus.get(&shell.tab_scope());
                let saved: serde_json::Value =
                    serde_json::from_str(&shell.latest_window_layout(cx)).unwrap();
                let current = serde_json::to_value(&shell.workspace).unwrap();
                format!(
                    "{label}: {active} in {} | tabs {} | scope {} | back {} | forward {} | focus {}{}{}{}",
                    project_name(&shell.workspace.project),
                    list(&shell.workspace.tabs),
                    scope.map_or("-".into(), |id| name(*id)),
                    list(&shell.history.back),
                    list(&shell.history.forward),
                    Self::focus(shell, &names, window, cx),
                    if shell.files.focused { " | file" } else { "" },
                    if shell.pages.settings.is_some() { " | settings" } else { "" },
                    if saved == current { "" } else { " | UNSAVED" },
                )
            })
            .unwrap();
        self.log.push(line);
    }

    fn focus(
        shell: &Shell,
        names: &[(i64, &'static str)],
        window: &Window,
        cx: &mut Context<Shell>,
    ) -> String {
        for (id, view) in &shell.sessions {
            if view.read(cx).input.focus_handle(cx).is_focused(window) {
                return Self::name(names, *id);
            }
        }
        for (id, view) in &shell.pages.bot_document_tabs {
            if view.focus_handle(cx).is_focused(window) {
                return Self::name(names, *id);
            }
        }
        if let Some(search) = &shell.pages.search
            && search.view.focus_handle(cx).is_focused(window)
        {
            return "search".into();
        }
        if let Some(chat) = shell.bot_manager().read(cx).chat()
            && chat.read(cx).input.focus_handle(cx).is_focused(window)
        {
            return "bot".into();
        }
        for (id, view) in &shell.files.mounted {
            let editor = view.read(cx).active_editor();
            if editor.is_some_and(|editor| {
                editor.focus_handle(cx).contains_focused(window, cx)
                    || editor.read(cx).input.focus_handle(cx).is_focused(window)
            }) {
                return format!("file in {}", Self::name(names, *id));
            }
        }
        if shell
            .pages
            .settings
            .as_ref()
            .is_some_and(|view| view.focus_handle(cx).is_focused(window))
        {
            return "settings".into();
        }
        if shell.focus.is_focused(window) {
            return "workspace".into();
        }
        "elsewhere".into()
    }

    fn add(&mut self, name: &'static str) -> i64 {
        let id = self
            .window
            .update(self.cx, |shell, _, _| shell.workspace.active.unwrap())
            .unwrap();
        self.names.push((id, name));
        id
    }
}

#[test]
fn every_kind_of_navigation_leaves_the_same_state() {
    let cx = &mut TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, a, b) = fixture(cx);
    let folder = tempfile::tempdir().unwrap();
    let file = |name: &str| {
        let path = folder.path().join(name);
        std::fs::write(&path, name).unwrap();
        FileTab {
            cwd: "/work/vorkspace".into(),
            path: path.to_string_lossy().into_owned(),
        }
    };
    let (beside, alone) = (file("beside.txt"), file("alone.txt"));
    let mut walk = Walk {
        cx,
        window,
        names: vec![(a, "a"), (b, "b")],
        log: Vec::new(),
    };
    walk.step("start", |_, _, _| {});
    walk.step("chat in another project", |s, w, cx| s.open(a, w, cx));
    walk.step("chat", |s, w, cx| s.open(b, w, cx));
    walk.step("same chat", |s, w, cx| s.open(b, w, cx));

    walk.window
        .update(walk.cx, |shell, w, cx| {
            shell.bot_manager().update(cx, |m, cx| {
                m.create_named(vec!["/work/vorkspace".into()], w, cx);
            });
        })
        .unwrap();
    walk.cx.run_until_parked();
    let bot = walk.add("bot");
    walk.step("new Bot", |s, w, cx| {
        s.bot_manager()
            .update(cx, |m, cx| m.dismiss_settings(w, cx));
    });
    walk.step("chat from Bot", |s, w, cx| s.open(b, w, cx));
    walk.step("Bot", |s, w, cx| s.open(bot, w, cx));
    walk.window
        .update(walk.cx, |shell, w, cx| {
            let bot = shell.workspace_bot_context().unwrap();
            let document = "report".to_owned();
            let content = AppPane::BotDocument { bot, document };
            let id = shell.workspace.app_pane(content).unwrap();
            shell.open(id, w, cx);
        })
        .unwrap();
    let document = walk.add("doc");
    walk.step("document", |_, _, _| {});
    walk.step("search", |s, w, cx| s.open_app_search(w, cx));
    let search = walk.add("find");
    walk.step("chat from search", |s, w, cx| s.open(a, w, cx));
    walk.step("search again", |s, w, cx| s.open(search, w, cx));
    walk.step("document again", |s, w, cx| s.open(document, w, cx));

    walk.step("file beside chat", |s, w, cx| {
        s.open(b, w, cx);
        s.open_file(beside, w, cx);
    });
    walk.step("away from file", |s, w, cx| s.open(a, w, cx));
    walk.step("tab with focused file", |s, w, cx| {
        s.open_title_tab(&b, w, cx)
    });
    walk.step("detached file", |s, w, cx| {
        let pane = s.independent_file_pane(b, cx).unwrap();
        s.open(pane, w, cx);
    });
    let detached = walk.add("detached");
    walk.step("chat from file", |s, w, cx| s.open(b, w, cx));
    walk.step("detached file again", |s, w, cx| s.open(detached, w, cx));
    walk.step("file from Bot", |s, w, cx| {
        s.open(bot, w, cx);
        s.open_file(alone, w, cx);
    });
    let alone = walk.add("alone");
    walk.step("chat from standalone file", |s, w, cx| s.open(a, w, cx));
    walk.step("standalone file again", |s, w, cx| s.open(alone, w, cx));

    for label in ["back", "back twice", "back three times"] {
        walk.step(label, |s, w, cx| s.visit(-1, w, cx));
    }
    walk.step("forward", |s, w, cx| s.visit(1, w, cx));

    let settings = |s: &mut Shell, w: &mut Window, cx: &mut Context<Shell>| {
        s.open_settings(crate::settings::Section::General, w, cx)
    };
    walk.step("settings", settings);
    walk.step("Bot closes settings", |s, w, cx| s.open(bot, w, cx));
    walk.step("settings over Bot", settings);
    walk.step("chat under settings", |s, w, cx| s.open(b, w, cx));
    walk.step("close settings", |s, w, cx| s.close_settings(w, cx));

    walk.step("settings over chat", settings);
    walk.step("back leaves settings", |s, w, cx| s.visit(-1, w, cx));
    walk.step("settings over file", settings);
    walk.step("forward leaves settings", |s, w, cx| s.visit(1, w, cx));
    walk.step("settings before tabs", settings);
    walk.step("nothing further forward", |s, w, cx| s.visit(1, w, cx));
    walk.step("first tab leaves settings", |s, w, cx| {
        s.activate_tab(0, w, cx)
    });
    walk.step("settings before next tab", settings);
    walk.step("next tab leaves settings", |s, w, cx| s.cycle(1, w, cx));
    walk.step("settings before next chat", settings);
    walk.step("next chat leaves settings", |s, w, cx| {
        s.step_session(1, false, w, cx)
    });

    walk.step("project", |s, w, cx| {
        s.open_project_from_user("/work/another-project".into(), w, cx)
    });
    walk.step("project with Bot last", |s, w, cx| {
        s.open(bot, w, cx);
        s.open_project_from_user("/work/vorkspace".into(), w, cx);
    });
    walk.step("cycle", |s, w, cx| s.cycle(1, w, cx));
    walk.step("Bots turned off", |s, _, cx| {
        s.edit_preferences(None, cx, |prefs| prefs.bots = false)
    });
    walk.step("unavailable Bot", |s, w, cx| s.open(bot, w, cx));
    walk.step("close tab", |s, w, cx| s.close(bot, w, cx));
    walk.step("settings before closing", settings);
    walk.step("closing the shown tab keeps settings", |s, w, cx| {
        let shown = s.workspace.active.unwrap();
        s.close(shown, w, cx);
    });
    walk.step("close others", |s, w, cx| s.close_other_tabs(w, cx));

    let log = walk.log.join("\n");
    assert_eq!(
        log,
        include_str!("navigation_tests.txt").trim_end(),
        "\n{log}"
    );
}

#[test]
fn opening_a_project_leaves_settings() {
    let cx = &mut TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |s, w, cx| {
            s.open(a, w, cx);
            let project = s.workspace.project.clone();
            s.open(b, w, cx);
            assert_ne!(project, s.workspace.project);
            s.open_settings(crate::settings::Section::General, w, cx);
            // What the Open Project picker runs with the chosen folder.
            s.workspace.restore_project(&project);
            s.open_project_from_user(project.clone(), w, cx);
            assert_eq!(s.workspace.project, project);
            assert!(
                s.pages.settings.is_none(),
                "project changed behind Settings"
            );
        })
        .unwrap();
}

#[test]
fn closing_a_chat_from_settings_stays_there_when_a_page_is_next() {
    let cx = &mut TestAppContext::new();
    vorkspace_ui::clock::use_test_clock(cx);
    let (window, a, b) = fixture(cx);
    window
        .update(cx, |s, w, cx| {
            s.open(b, w, cx);
            s.open_app_search(w, cx);
            let search = s.workspace.active.unwrap();
            s.close(a, w, cx);
            s.open(b, w, cx);
            s.open_settings(crate::settings::Section::General, w, cx);
            s.close_pane(b, w, cx);
            assert_eq!(s.workspace.active, Some(search));
            let settings = s.pages.settings.as_ref().expect("Settings stays open");
            assert!(settings.focus_handle(cx).contains_focused(w, cx));
        })
        .unwrap();
}
