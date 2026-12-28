//! The selected main Bot coordinates from its ordinary chat. The selection
//! alone never sends a message or grants access to a folder.
use super::*;
use vorkspace_core::bot::{AskState, Bot, Roster};

fn selected<'a>(id: Option<&str>, roster: Option<&'a Roster>) -> Option<&'a Bot> {
    roster?.get(id?).filter(|bot| !bot.name.trim().is_empty())
}

fn selection_removed(id: &str, roster: Option<&Roster>) -> bool {
    roster.is_some_and(|roster| roster.get(id).is_none())
}

pub(in crate::shell::home) fn eligible_for_project(bot: &Bot, project: &str) -> bool {
    !project.is_empty() && !bot.name.trim().is_empty() && bot.works_on(project)
}

fn lead_for_project<'a>(
    id: Option<&str>,
    roster: Option<&'a Roster>,
    project: &str,
) -> Option<&'a Bot> {
    selected(id, roster)
        .filter(|bot| eligible_for_project(bot, project) && bot.session_id.is_some())
}

/// Use the same saved assignments that drive delivery. A quiet chat can
/// still have teammates working or a completed report waiting to be read.
fn main_detail(main: &Bot, roster: &Roster, activity: &str) -> String {
    if activity == "needs-you" {
        return "Waiting for your reply".into();
    }
    let project = match main.projects.as_slice() {
        [] => {
            return format!("Add a folder to let {} work with your files.", main.label());
        }
        [path] => crate::workspace::project_name(path),
        paths => format!("{} folders", paths.len()),
    };
    let mut working = 0;
    let mut ready = 0;
    let mut names = Vec::new();
    for teammate in &roster.bots {
        let mut waiting = false;
        for ask in teammate
            .asks
            .iter()
            .filter(|ask| ask.main_assignment && ask.from == main.id)
        {
            if ask.state != AskState::Finished {
                waiting = true;
            } else if ask.pending_answer().is_some() {
                ready += 1;
            }
        }
        if waiting {
            working += 1;
            if working <= 2 {
                names.push(teammate.label());
            }
        }
    }
    let mut sessions = 0;
    let mut queued = 0;
    for session in &main.tasks {
        if let Some(report) = &session.result {
            if !report.delivered {
                ready += 1;
            }
        } else if session.queued_prompt.is_some() {
            queued += 1;
        } else {
            sessions += 1;
        }
    }
    let status = match (working, ready) {
        (1 | 2, _) => format!("Waiting for {}", names.join(" and ")),
        (n, _) if n > 2 => format!("Waiting for {n} teammates"),
        (_, 1) => "1 reply ready".into(),
        (_, n) if n > 1 => format!("{n} replies ready"),
        _ if sessions + queued > 0 => String::new(),
        _ if activity == "working" => "Working".into(),
        _ => "Can bring in teammates when needed".into(),
    };
    let mut parts = vec![project];
    if !status.is_empty() {
        parts.push(status);
    }
    if sessions > 0 {
        parts.push(if sessions == 1 {
            "1 session running".into()
        } else {
            format!("{sessions} sessions running")
        });
    }
    if queued > 0 {
        parts.push(format!("{queued} queued"));
    }
    parts.join(" · ")
}

impl Shell {
    pub(in crate::shell) fn reconcile_main_bot(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.workspace.main_bot.as_deref() else {
            return;
        };
        // A failed roster read is unknown, never proof that the choice was removed.
        let removed = selection_removed(id, self.app_core.read(cx).bot_roster.read(cx).committed());
        if removed {
            self.set_main_bot(None, cx);
            self.pages.home.main_bot_picker = false;
            self.save_layout(cx);
            cx.notify();
        }
    }

    pub(in crate::shell::home) fn preferred_goal_lead(
        &self,
        project: &str,
        cx: &App,
    ) -> Option<String> {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        lead_for_project(self.workspace.main_bot.as_deref(), roster, project)
            .map(|bot| bot.id.clone())
    }

    fn choose_main_bot(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let choice = if let Some(id) = id {
            let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
            let Some(bot) = selected(Some(id), roster) else {
                return;
            };
            Some(bot.id.clone())
        } else {
            None
        };
        self.pages.home.main_bot_picker = false;
        if self.workspace.main_bot != choice {
            self.set_main_bot(choice, cx);
            self.save_layout(cx);
        }
        cx.notify();
    }

    fn set_main_bot(&mut self, choice: Option<String>, cx: &mut Context<Self>) {
        self.workspace.main_bot = choice.clone();
        if let Some(bots) = &self.bots {
            bots.update(cx, |bots, cx| bots.set_main_bot(choice, cx));
        }
    }

    fn ask_main_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let Some(id) =
            selected(self.workspace.main_bot.as_deref(), roster).map(|bot| bot.id.clone())
        else {
            return;
        };
        if let Some(manager) = self.bots.clone() {
            manager.update(cx, |bots, cx| bots.open(&id, window, cx));
        }
    }

    pub(super) fn main_bot_controls(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        self.reconcile_main_bot(cx);
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let current = selected(self.workspace.main_bot.as_deref(), roster);
        // Keep roster entries borrowed. Even a collapsed picker can have Bots
        // with a long task history behind it.
        let mut bots = roster?
            .bots
            .iter()
            .filter(|bot| !bot.name.trim().is_empty())
            .peekable();
        if current.is_none() && bots.peek().is_none() {
            return None;
        }
        let picker = self.pages.home.main_bot_picker;
        let choose = button(
            "home-main-bot-choose",
            if current.is_some() {
                "Change main Bot"
            } else {
                "Choose main Bot"
            },
            true,
        )
        .debug_selector(|| "home-main-bot-choose".into())
        .aria_expanded(picker)
        .flex_shrink_0()
        .text_size(px(12.))
        .text_color(content(0.65))
        .cursor_pointer()
        .hover(|s| s.text_color(content(1.)))
        .when(current.is_some(), |d| {
            d.px_1().py_1().child(icon("more-horizontal", 16.))
        })
        .when(current.is_none(), |d| d.child("Choose main Bot…"))
        .on_click(cx.listener(|this, _, _, cx| {
            this.pages.home.main_bot_picker = !this.pages.home.main_bot_picker;
            cx.notify();
        }));
        let mut row = div().flex().flex_wrap().items_center().gap_3().min_w_0();
        if let Some(bot) = current {
            let label = format!("Ask {}", bot.label());
            let activity = self
                .bots
                .as_ref()
                .map_or("idle", |manager| manager.read(cx).activity(&bot.id, cx));
            let detail = main_detail(bot, roster?, activity);
            row = row
                .mt_2()
                .p_3()
                .rounded(px(radius::CONTROL))
                .bg(content(0.04))
                .child(
                    div().flex_1().min_w(px(155.)).flex().items_center().gap_3()
                    .child(crate::avatar::bot_avatar(bot, activity, 34.))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap_0p5()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(bot.label()))
                            .child(quiet(detail))
                    ),
                )
                .child(div().flex().flex_wrap().items_center().gap_2()
                .when(bot.projects.is_empty(), |row| {
                    row.child(secondary_button("home-main-folders", "Choose shared folders", false, false)
                        .debug_selector(|| "home-main-folders".into())
                        .child(icon("folder", 13.))
                        .child("Add folder…")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(crate::settings::Section::Filesystem, window, cx);
                        })))
                })
                .child(
                    primary_button("home-main-bot-open", label.clone(), false)
                        .debug_selector(|| "home-main-bot-open".into())
                        .aria_description("Describe what you need. Your main Bot can bring in help and check the results.")
                        .min_w_0()
                        .cursor_pointer()
                        .child(div().min_w_0().max_w(px(164.)).truncate().child(label))
                        .on_click(cx.listener(|this, _, window, cx| this.ask_main_bot(window, cx))),
                )
                .child(choose));
        } else {
            row = row.child(choose);
        }
        let mut panel = div().flex().flex_col().gap_2().child(row);
        if picker {
            let choices = bots
                .map(|bot| {
                    let id = bot.id.clone();
                    let selector = format!("home-main-bot-select-{id}");
                    button(
                        SharedString::from(selector.clone()),
                        format!("Use {} as main Bot", bot.label()),
                        true,
                    )
                    .debug_selector(move || selector.clone())
                    .aria_selected(self.workspace.main_bot.as_deref() == Some(&id))
                    .map(list_row)
                    .py_1()
                    .child(crate::avatar::bot_avatar(bot, "idle", 20.))
                    .child(div().flex_1().min_w_0().truncate().child(bot.label()))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.choose_main_bot(Some(&id), cx)),
                    )
                })
                .collect::<Vec<_>>();
            panel = panel.child(
                div()
                    .debug_selector(|| "home-main-bot-picker".into())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_2()
                    .rounded(px(radius::CONTROL))
                    .bg(content(0.04))
                    .child(quiet("Main Bot"))
                    .children(choices)
                    .when(current.is_some(), |d| {
                        d.child(
                            button("home-main-bot-clear", "Clear main Bot", true)
                                .debug_selector(|| "home-main-bot-clear".into())
                                .map(list_row)
                                .py_1()
                                .text_size(px(12.))
                                .text_color(content(0.7))
                                .child("Clear main Bot")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.choose_main_bot(None, cx)),
                                ),
                        )
                    })
                    .child(
                        button("home-main-bot-cancel", "Cancel main Bot selection", true)
                            .debug_selector(|| "home-main-bot-cancel".into())
                            .text_size(px(12.))
                            .text_color(content(0.6))
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pages.home.main_bot_picker = false;
                                cx.notify();
                            })),
                    ),
            );
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::home::tests::{click, work_window};
    use vorkui::{TestAppContext, VisualTestContext};

    #[test]
    fn main_bot_on_home_distinguishes_pending_work_from_an_actual_question() {
        let main = Bot {
            id: "chief".into(),
            name: "Chief".into(),
            projects: vec!["/projects/Branchline".into()],
            ..Bot::default()
        };
        let mut roster = Roster::default();
        for name in ["River", "Aster", "Quinn"] {
            let mut worker = Bot {
                name: name.into(),
                ..Bot::default()
            };
            worker.owe_answer("job".into(), &main.id, 1);
            worker.asks[0].main_assignment = true;
            roster.bots.push(worker);
        }
        assert_eq!(
            main_detail(&main, &roster, "idle"),
            "Branchline · Waiting for 3 teammates"
        );
        assert_eq!(
            main_detail(&main, &roster, "needs-you"),
            "Waiting for your reply"
        );
        roster.bots[2].asks[0].from = "someone-else".into();
        assert_eq!(
            main_detail(&main, &roster, "idle"),
            "Branchline · Waiting for River and Aster"
        );
        roster.bots[0].asks[0].main_assignment = false;
        assert_eq!(
            main_detail(&main, &roster, "idle"),
            "Branchline · Waiting for Aster"
        );
        roster.bots[1].answer_ask("job", None, "Done");
        assert_eq!(
            main_detail(&main, &roster, "idle"),
            "Branchline · 1 reply ready"
        );
        roster.bots[1].answer_received("job", AskState::Finished);
        assert_eq!(
            main_detail(&main, &roster, "working"),
            "Branchline · Working"
        );
    }

    #[test]
    fn main_bot_uses_identity_across_rename_and_distinguishes_unknown_from_removed() {
        let mut roster = Roster::default();
        roster.bots.push(Bot {
            id: "stable".into(),
            name: "Chief".into(),
            projects: vec!["/work/team".into()],
            ..Bot::default()
        });
        assert_eq!(
            selected(Some("stable"), Some(&roster)).unwrap().name,
            "Chief"
        );
        roster.bots[0].name = "Piper".into();
        assert_eq!(
            selected(Some("stable"), Some(&roster)).unwrap().name,
            "Piper"
        );
        assert!(!selection_removed("stable", None));
        assert!(!selection_removed("stable", Some(&roster)));
        assert!(eligible_for_project(&roster.bots[0], "/work/team"));
        assert!(lead_for_project(Some("stable"), Some(&roster), "/work/team").is_none());
        roster.bots[0].session_id = Some(1);
        assert!(lead_for_project(Some("stable"), Some(&roster), "/work/team").is_some());
        assert!(lead_for_project(Some("stable"), Some(&roster), "/work/other").is_none());
        assert!(!eligible_for_project(&roster.bots[0], "/work/other"));
        roster.bots[0].name = " ".into();
        assert!(selected(Some("stable"), Some(&roster)).is_none());
        assert!(!eligible_for_project(&roster.bots[0], "/work/team"));
        roster.bots.clear();
        assert!(selection_removed("stable", Some(&roster)));
        assert!(selected(Some("stable"), Some(&roster)).is_none());
    }

    #[test]
    fn main_bot_choice_round_trips_and_old_workspaces_remain_optional() {
        let legacy = Workspace::restore(Some("{}"), &[], "/work/team");
        assert!(legacy.main_bot.is_none());
        let mut workspace = legacy;
        workspace.main_bot = Some("stable-bot-id".into());
        let saved = serde_json::to_string(&workspace).unwrap();
        let reopened = Workspace::restore(Some(&saved), &[], "/work/team");
        assert_eq!(reopened.main_bot.as_deref(), Some("stable-bot-id"));
    }

    #[test]
    fn first_shared_folder_also_opens_in_explorer_without_starting_a_session() {
        let cx = &mut TestAppContext::new();
        let folder = tempfile::tempdir().unwrap();
        let project = folder
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
        store.save_ui_state(r#"{"preferences":{"default_access":"read-only","provider_efforts":{"codex":"high"}}}"#).unwrap();
        store.initialize_main_bot(None).unwrap();
        let saved = store.ui_state().unwrap();
        let win = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| {
                    Shell::new(
                        Arc::new(Mutex::new(store)),
                        vec![],
                        String::new(),
                        saved,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        assert!(visual.debug_bounds("home-main-folders").is_some());
        assert!(visual.debug_bounds("home-start").is_some());
        win.update(visual, |shell, _, cx| {
            assert!(shell.workspace.projects.is_empty());
            shell.change_folders(vec![project.clone().into()], None, cx);
        })
        .unwrap();
        visual.run_until_parked();
        win.update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.project, project);
            assert!(shell.workspace.has_project(&project));
            assert!(shell.workspace.active.is_none());
        })
        .unwrap();
        win.update(visual, |shell, _, _| {
            let db = locked(&shell.store).unwrap();
            assert!(db.sessions().unwrap().is_empty());
            assert_eq!(Roster::load(&db).unwrap().bots[0].projects, [project]);
        })
        .unwrap();
        click(visual, "home-main-bot-open");
        win.update(visual, |shell, _, cx| {
            let chat = shell.bots.as_ref().unwrap().read(cx).chat().unwrap();
            let settings = &chat.read(cx).settings;
            assert_eq!(settings.effort.as_deref(), Some("high"));
            assert_eq!(settings.access, vorkspace_core::agent::AccessMode::ReadOnly);
            assert!(!settings.plan);
        })
        .unwrap();
    }

    #[test]
    fn home_folder_button_opens_global_settings_without_silently_granting_the_active_directory() {
        let cx = &mut TestAppContext::new();
        let folder = tempfile::tempdir().unwrap();
        let project = folder
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let store = vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap();
        store.initialize_main_bot(None).unwrap();
        let saved = store.ui_state().unwrap();
        let win = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| {
                    Shell::new(
                        Arc::new(Mutex::new(store)),
                        vec![],
                        project.clone(),
                        saved,
                        cx,
                    )
                })
            })
            .unwrap()
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        assert!(visual.debug_bounds("home-new-goal").is_none());
        click(visual, "home-main-folders");
        assert!(visual.debug_bounds("settings-add-folders").is_some());
        win.update(visual, |shell, _, cx| {
            assert!(shell.workspace.projects.is_empty());
            assert!(
                locked(&shell.store)
                    .unwrap()
                    .filesystem_roots()
                    .unwrap()
                    .is_empty()
            );
            shell.change_folders(vec![project.clone().into()], None, cx);
        })
        .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("settings-remove-folder-0").is_some());
        win.update(visual, |shell, window, cx| shell.close_settings(window, cx))
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("home-main-folders").is_none());
        win.update(visual, |shell, _, _| {
            let store = locked(&shell.store).unwrap();
            let roster = Roster::load(&store).unwrap();
            assert_eq!(roster.bots.len(), 1);
            let main = roster
                .get(shell.workspace.main_bot.as_ref().unwrap())
                .unwrap();
            assert_eq!(main.projects, std::slice::from_ref(&project));
            assert!(main.session_id.is_none());
            assert!(store.sessions().unwrap().is_empty());
        })
        .unwrap();
        click(visual, "home-main-bot-open");
        win.update(visual, |shell, _, cx| {
            let chat = shell.bots.as_ref().unwrap().read(cx).chat().unwrap();
            let launch = chat.read(cx).settings.bot.as_ref().unwrap();
            assert!(launch.main_bot);
            assert_eq!(launch.projects, [project]);
            assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), 1);
        })
        .unwrap();
    }

    #[test]
    fn home_main_bot_choice_persists_without_grants_and_ask_reuses_the_existing_chat() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        let (ids, roster_before, sessions_before) = win
            .update(visual, |shell, _, cx| {
                let roster = shell
                    .app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .committed()
                    .unwrap();
                (
                    roster
                        .bots
                        .iter()
                        .map(|bot| bot.id.clone())
                        .collect::<Vec<_>>(),
                    serde_json::to_string(roster).unwrap(),
                    locked(&shell.store).unwrap().sessions().unwrap().len(),
                )
            })
            .unwrap();
        click(visual, "home-main-bot-choose");
        click(visual, &format!("home-main-bot-select-{}", ids[0]));
        win.update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.main_bot.as_deref(), Some(ids[0].as_str()));
            assert!(shell.workspace.tabs.is_empty());
            let roster = shell
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap();
            assert_eq!(serde_json::to_string(roster).unwrap(), roster_before);
            let db = locked(&shell.store).unwrap();
            assert_eq!(db.sessions().unwrap().len(), sessions_before);
            let saved = db.ui_state().unwrap().unwrap();
            let reopened = Workspace::restore_sessions(
                Some(&saved),
                &db.sessions().unwrap(),
                &shell.workspace.project,
            )
            .unwrap();
            assert_eq!(reopened.main_bot.as_deref(), Some(ids[0].as_str()));
        })
        .unwrap();
        click(visual, "home-main-bot-open");
        for _ in 0..2 {
            win.update(visual, |shell, window, cx| {
                assert!(matches!(shell.workspace.active.and_then(|pane| shell.workspace.app_panes.get(&pane)), Some(crate::workspace::AppPane::Bot(id)) if id == &ids[0]));
                assert_eq!(shell.workspace.tabs.len(), 1);
                assert_eq!(locked(&shell.store).unwrap().sessions().unwrap().len(), sessions_before);
                shell.show_home(window, cx);
            }).unwrap();
            visual.run_until_parked();
            click(visual, "home-main-bot-open");
        }
        win.update(visual, |shell, window, cx| shell.show_home(window, cx))
            .unwrap();
        visual.run_until_parked();
        click(visual, "home-main-bot-choose");
        click(visual, "home-main-bot-cancel");
        win.update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.main_bot.as_deref(), Some(ids[0].as_str()))
        })
        .unwrap();
        click(visual, "home-main-bot-choose");
        click(visual, &format!("home-main-bot-select-{}", ids[1]));
        assert!(visual.debug_bounds("home-main-bot-clear").is_none());
        click(visual, "home-main-bot-choose");
        click(visual, "home-main-bot-clear");
        win.update(visual, |shell, _, _| {
            assert!(shell.workspace.main_bot.is_none());
            let saved = locked(&shell.store).unwrap().ui_state().unwrap().unwrap();
            let saved: Workspace = serde_json::from_str(&saved).unwrap();
            assert!(saved.main_bot.is_none());
        })
        .unwrap();
        assert!(visual.debug_bounds("home-main-bot-open").is_none());
        assert!(visual.debug_bounds("home-main-bot-choose").is_some());
    }

    #[test]
    fn conclusively_missing_saved_main_bot_clears_through_the_workspace_writer() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |shell, _, cx| {
            shell.workspace.main_bot = Some("removed-bot".into());
            shell.reconcile_main_bot(cx);
            assert!(shell.workspace.main_bot.is_none());
            let saved: Workspace = serde_json::from_str(&shell.latest_window_layout(cx)).unwrap();
            assert!(saved.main_bot.is_none());
        })
        .unwrap();
    }
}
