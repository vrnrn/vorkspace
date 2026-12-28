use super::*;

pub(super) struct Editor {
    project: String,
    picker: bool,
    lead: Option<String>,
    lead_edited: bool,
    collect_questions: bool,
    workers: Vec<String>,
    goal: Entity<input::Input>,
    done_when: Entity<input::Input>,
    _observe: Vec<Subscription>,
}

impl Editor {
    fn new(project: String, lead: Option<String>, cx: &mut Context<Shell>) -> Self {
        let goal = cx.new_entity(|cx| {
            let mut field =
                input::Input::multiline_field("Goal", "What should the team check?", cx);
            field.set_max_chars(1500);
            field
        });
        let done_when = cx.new_entity(|cx| {
            let mut field =
                input::Input::multiline_field("Done when", "What evidence would settle it?", cx);
            field.set_max_chars(500);
            field
        });
        let observe = [&goal, &done_when]
            .into_iter()
            .map(|field| cx.observe(field, |_, _, cx| cx.notify()))
            .collect();
        Self {
            project,
            goal,
            done_when,
            lead,
            lead_edited: false,
            collect_questions: false,
            workers: Vec::new(),
            picker: false,
            _observe: observe,
        }
    }

    fn eligible(&self, bot: &Bot) -> bool {
        crate::shell::home::main_bot::eligible_for_project(bot, &self.project)
    }

    fn switch_project(
        &mut self,
        project: String,
        preferred: Option<String>,
        eligible: &std::collections::HashSet<String>,
    ) {
        self.project = project;
        self.workers.retain(|id| eligible.contains(id));
        let preferred_is_worker = preferred
            .as_ref()
            .is_some_and(|id| self.workers.contains(id));
        if self.lead_edited || preferred_is_worker {
            self.lead = self.lead.take().filter(|id| eligible.contains(id));
        } else {
            self.lead = preferred.filter(|id| eligible.contains(id));
        }
        self.workers.retain(|id| self.lead.as_ref() != Some(id));
    }

    fn role(&mut self, id: String, lead: bool) {
        if lead || self.lead.as_ref() == Some(&id) {
            self.lead_edited = true;
        }
        let already = self.workers.contains(&id);
        if lead {
            self.workers.retain(|member| *member != id);
            self.lead = (self.lead.as_ref() != Some(&id)).then_some(id);
        } else if already {
            self.workers.retain(|member| *member != id);
        } else if self.workers.len() < 3 {
            if self.lead.as_ref() == Some(&id) {
                self.lead = None
            }
            self.workers.push(id);
        }
    }

    fn draft(&self, shell: &Shell, cx: &App) -> Option<BotGoalDraft> {
        let goal = self.goal.read(cx);
        let done_when = self.done_when.read(cx);
        let lead = self.lead.as_ref()?;
        if goal.content.trim().is_empty()
            || done_when.content.trim().is_empty()
            || goal.is_composing()
            || done_when.is_composing()
            || self.workers.is_empty()
            || std::iter::once(lead).chain(&self.workers).any(|id| {
                shell
                    .home_bot(id, cx)
                    .is_none_or(|bot| !self.eligible(bot) || bot.session_id.is_none())
            })
        {
            return None;
        }
        Some(BotGoalDraft {
            project: self.project.clone(),
            lead_bot_id: lead.clone(),
            worker_bot_ids: self.workers.clone(),
            collect_questions: self.collect_questions,
            goal: goal.content.to_string(),
            done_when: done_when.content.to_string(),
        })
    }

    pub(super) fn set_busy(&self, busy: bool, cx: &mut App) {
        for field in [&self.goal, &self.done_when] {
            field.update(cx, |field, cx| {
                field.set_read_only(busy);
                cx.notify();
            });
        }
    }
}

impl Shell {
    pub(in crate::shell::home) fn new_goal_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let disabled = self.pages.home.goals.busy || self.pages.home.goals.editor.is_some();
        secondary_button("home-new-goal", "New team goal", false, disabled)
            .debug_selector(|| "home-new-goal".into())
            .child(icon("bot", 14.))
            .child(if compact { "Goal" } else { "Team goal" })
            .on_click(cx.listener(|this, _, window, cx| this.new_goal(window, cx)))
    }

    pub(in crate::shell) fn new_goal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pages.home.goals.busy || self.pages.home.goals.editor.is_some() {
            return;
        }
        let project = if self.workspace.project.is_empty() {
            self.workspace.projects.first().cloned().unwrap_or_default()
        } else {
            self.workspace.project.clone()
        };
        let lead = self.preferred_goal_lead(&project, cx);
        let editor = Editor::new(project, lead, cx);
        self.edit_team_goal(editor, window, cx);
    }

    /// Start with the same brief and participants. The old turn IDs,
    /// answers and report choices belong only to the finished goal.
    pub(super) fn review_again(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = &self.pages.home.goals;
        let Some(view) = state.selected() else { return };
        let goal = &view.goal;
        if state.busy
            || state.editor.is_some()
            || !view.available
            || goal.id != id
            || goal.state == BotGoalState::Open
        {
            return;
        }
        let Some(project) = view.draft_project.clone() else {
            self.pages.home.goals.error = Some("Check access to the original folder.".into());
            cx.notify();
            return;
        };
        let mut editor = Editor::new(project, Some(goal.lead.bot_id.clone()), cx);
        editor.collect_questions = goal.collect_questions;
        if members(goal).any(|m| {
            self.home_bot(&m.bot_id, cx)
                .is_none_or(|bot| bot.session_id != Some(m.session) || !editor.eligible(bot))
                || turn_driver::goal_run(&self.store, m, cx).is_some()
        }) {
            self.pages.home.goals.error =
                Some("Check the original team and folder before starting another review.".into());
            cx.notify();
            return;
        }
        editor.lead_edited = true;
        editor.workers = goal
            .workers
            .iter()
            .map(|worker| worker.bot_id.clone())
            .collect();
        editor
            .goal
            .update(cx, |input, cx| input.set_text(goal.goal.clone(), cx));
        editor
            .done_when
            .update(cx, |input, cx| input.set_text(goal.done_when.clone(), cx));
        self.edit_team_goal(editor, window, cx);
    }

    fn edit_team_goal(&mut self, editor: Editor, window: &mut Window, cx: &mut Context<Self>) {
        self.set_home_activity(true, cx);
        window.focus(&editor.goal.focus_handle(cx), cx);
        let state = &mut self.pages.home.goals;
        state.select(None);
        state.editor = Some(editor);
        cx.notify();
    }

    fn pick_goal_project(&mut self, project: String, cx: &mut Context<Self>) {
        let preferred = self.preferred_goal_lead(&project, cx);
        let eligible = self
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| crate::shell::home::main_bot::eligible_for_project(bot, &project))
            .map(|bot| bot.id.clone())
            .collect();
        let state = &mut self.pages.home.goals;
        if state.busy {
            return;
        }
        let Some(editor) = &mut state.editor else {
            return;
        };
        editor.picker = false;
        if editor.project != project {
            editor.switch_project(project, preferred, &eligible);
            state.error = None;
        }
        cx.notify();
    }

    fn pick_goal_role(&mut self, id: &str, lead: bool, cx: &mut Context<Self>) {
        let state = &self.pages.home.goals;
        let Some(editor) = state.editor.as_ref() else {
            return;
        };
        let Some(bot) = self.home_bot(id, cx) else {
            return;
        };
        if state.busy || !editor.eligible(bot) {
            return;
        }
        let needs_chat = bot.session_id.is_none();
        let state = &mut self.pages.home.goals;
        let Some(editor) = &mut state.editor else {
            return;
        };
        editor.role(id.to_owned(), lead);
        state.error = None;
        if needs_chat
            && (editor.lead.as_deref() == Some(id) || editor.workers.iter().any(|s| s == id))
            && let Some(manager) = self.bots.clone()
        {
            manager.update(cx, |m, cx| m.chat_for_action(id, cx));
        }
        cx.notify();
    }

    pub(super) fn goal_editor(&self, cx: &mut Context<Self>) -> Option<Div> {
        let state = &self.pages.home.goals;
        let editor = state.editor.as_ref()?;
        let busy = state.busy;
        let mut panel = div().w_full().flex().flex_col().gap_3();
        let project = editor.project.clone();
        if project.is_empty() {
            panel = panel
                .child(quiet("Choose a folder for the team to review."))
                .child(
                    div().flex().child(
                        secondary_button("goal-folder", "Choose a folder", false, busy)
                            .child("Manage folders…")
                            .on_click(cx.listener(|this, _, _, cx| this.open_project(cx))),
                    ),
                );
        } else {
            panel = panel.child(
                button("goal-project", format!("Change folder. {project}"), !busy)
                    .debug_selector(|| "goal-project".into())
                    .flex()
                    .gap_2()
                    .items_center()
                    .min_w_0()
                    .child(icon("folder", 15.))
                    .child(
                        div()
                            .truncate()
                            .flex_shrink_0()
                            .max_w(vorkui::relative(0.5))
                            .child(self.project_label(&project)),
                    )
                    .child(quiet(project.clone()).min_w_0().truncate())
                    .child(icon(
                        if editor.picker {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        12.,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = &mut this.pages.home.goals;
                        if !state.busy
                            && let Some(editor) = &mut state.editor
                        {
                            editor.picker = !editor.picker;
                            cx.notify();
                        }
                    })),
            );
            if editor.picker {
                let choices = self
                    .workspace
                    .projects
                    .iter()
                    .enumerate()
                    .map(|(index, path)| {
                        let path = path.clone();
                        button(("goal-select-project", index), path.clone(), true)
                            .map(list_row)
                            .child(div().truncate().child(path.clone()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_goal_project(path.clone(), cx)
                            }))
                    });
                panel = panel.child(
                    div()
                        .p_1()
                        .rounded(px(radius::CONTROL))
                        .bg(content(0.04))
                        .children(choices),
                );
            }
        }
        panel = panel
            .child(field("Goal", editor.goal.clone()))
            .child(field("Done when", editor.done_when.clone()));
        if !project.is_empty() {
            let bots = self
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .into_iter()
                .flat_map(|r| r.bots.iter())
                .filter(|b| editor.eligible(b))
                .collect::<Vec<_>>();
            let missing = std::iter::once(editor.lead.as_ref())
                .flatten()
                .chain(&editor.workers)
                .any(|id| self.home_bot(id, cx).is_none_or(|b| !editor.eligible(b)));
            let preparing = bots.iter().any(|b| {
                b.session_id.is_none()
                    && (editor.lead.as_ref() == Some(&b.id) || editor.workers.contains(&b.id))
            });
            let roster = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(quiet("Choose a lead and one to three teammates."))
                .children(
                    bots.iter()
                        .map(|bot| self.goal_participant(bot, editor, cx)),
                )
                .when(preparing, |d| {
                    d.child(quiet("Opening the selected Bot’s chat…"))
                })
                .when(missing, |d| {
                    let message =
                        "A selected Bot is unavailable. Check your team and shared folders.";
                    d.child(quiet(message).text_color(warning()))
                });
            panel = panel.child(roster.when(bots.len() < 2, |d| {
                let create = secondary_button("goal-new-bot", "New Bot", false, busy)
                    .debug_selector(|| "goal-new-bot".into())
                    .child("New Bot")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.pages.home.goals.busy
                            && let Some(manager) = this.bots.clone()
                        {
                            manager.update(cx, |bots, cx| {
                                bots.create(vec![project.clone()], window, cx)
                            });
                        }
                    }));
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(quiet("A review needs at least two named Bots."))
                        .child(create),
                )
            }));
        }
        let name = editor
            .lead
            .as_deref()
            .and_then(|id| self.home_bot(id, cx))
            .map(Bot::label)
            .unwrap_or_else(|| "the lead".into());
        let label = format!("Ask through {name}");
        let questions = div().flex().items_center().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::MEDIUM).truncate().child(label.clone()))
                .child(quiet(if editor.collect_questions {
                    "Workers outline the choices. After you share their reports, the lead groups the questions for you."
                } else {
                    "Workers can ask you directly while they review."
                })))
            .child(crate::controls::switch("goal-collect",label,editor.collect_questions,!busy)
                .debug_selector(|| "goal-collect".into())
                .on_click(cx.listener(|this,_,_,cx| {
                    let state = &mut this.pages.home.goals;
                    if !state.busy && let Some(editor) = &mut state.editor {
                        editor.collect_questions = !editor.collect_questions;
                        cx.notify();
                    }
                })));
        let valid = editor.draft(self, cx).is_some() && !busy;
        let save = primary_button("goal-save", "Save goal", !valid)
            .debug_selector(|| "goal-save".into())
            .child(if busy { "Saving…" } else { "Save goal" })
            .on_click(cx.listener(|this, _, _, cx| this.save_goal(cx)));
        let discard = secondary_button("goal-discard", "Discard goal draft", false, busy)
            .debug_selector(|| "goal-discard".into())
            .child("Discard")
            .on_click(cx.listener(|this, _, _, cx| {
                let state = &mut this.pages.home.goals;
                if !state.busy {
                    state.editor = None;
                    state.error = None;
                    cx.notify();
                }
            }));
        Some(
            panel
                .child(questions)
                .child(quiet(
                    "One read-only turn per Bot. Save first, then preview and send.",
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(save)
                        .child(discard),
                ),
        )
    }

    fn goal_participant(&self, bot: &Bot, editor: &Editor, cx: &Context<Self>) -> Div {
        let role = |lead: bool| {
            let id = bot.id.clone();
            let label = if lead { "Lead" } else { "Worker" };
            let selected = if lead {
                editor.lead.as_ref() == Some(&id)
            } else {
                editor.workers.contains(&id)
            };
            let disabled =
                self.pages.home.goals.busy || (!lead && !selected && editor.workers.len() >= 3);
            let key = format!("goal-{label}-{id}");
            secondary_button(
                SharedString::from(key.clone()),
                format!("{} · {label}", bot.label()),
                false,
                disabled,
            )
            .debug_selector(move || key.clone())
            .aria_selected(selected)
            .when(selected, |d| {
                d.bg(content(0.09))
                    .text_color(content(1.))
                    .child(icon("check", 12.))
            })
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.pick_goal_role(&id, lead, cx)))
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .py_1()
            .child(crate::avatar::bot_avatar(bot, "idle", 22.))
            .child(div().flex_1().min_w_0().truncate().child(bot.label()))
            .child(role(true))
            .child(role(false))
    }

    fn save_goal(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.pages.home.goals.editor.as_ref() else {
            return;
        };
        let Some(draft) = editor.draft(self, cx) else {
            return;
        };
        self.goal_action(
            move |store| store.create_bot_goal(draft),
            |shell, goal, _, _, _| {
                let state = &mut shell.pages.home.goals;
                state.editor = None;
                state.before.clear();
                state.select(Some(goal.id));
                Ok(())
            },
            cx,
        );
    }
}

fn field(label: &'static str, input: Entity<input::Input>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(quiet(label))
        .child(
            div()
                .w_full()
                .p_2()
                .bg(content(0.045))
                .rounded(px(radius::CONTROL))
                .child(input),
        )
}

#[cfg(test)]
impl Shell {
    pub(crate) fn fill_goal_for_test(
        &mut self,
        names: &[String],
        goal: &str,
        cx: &mut Context<Self>,
    ) {
        let editor = self.pages.home.goals.editor.as_ref().unwrap();
        editor.goal.update(cx, |f, cx| f.set_text(goal.into(), cx));
        editor.done_when.update(cx, |f, cx| {
            f.set_text("Each finding links to a test or an exact file.".into(), cx)
        });
        for (i, id) in names.iter().enumerate() {
            self.pick_goal_role(id, i == 0, cx);
        }
    }
}

#[cfg(test)]
mod main_bot_tests {
    use super::*;
    use crate::shell::home::tests::work_window;
    use vorkui::TestAppContext;

    #[test]
    fn eligible_main_bot_seeds_a_new_draft_without_opening_or_sending() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |shell, window, cx| {
            let id = shell
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots[0]
                .id
                .clone();
            let sessions = locked(&shell.store).unwrap().sessions().unwrap().len();
            shell.workspace.main_bot = Some(id.clone());
            shell.new_goal(window, cx);
            let editor = shell.pages.home.goals.editor.as_ref().unwrap();
            assert_eq!(editor.lead.as_deref(), Some(id.as_str()));
            assert!(!editor.lead_edited);
            assert!(editor.workers.is_empty());
            assert!(shell.workspace.tabs.is_empty());
            assert_eq!(
                locked(&shell.store).unwrap().sessions().unwrap().len(),
                sessions
            );
            assert!(
                locked(&shell.store)
                    .unwrap()
                    .bot_goals(20)
                    .unwrap()
                    .is_empty()
            );
        })
        .unwrap();
    }

    #[test]
    fn project_switches_seed_only_untouched_leads_and_preserve_manual_roles_and_text() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |shell, window, cx| {
            let ids = shell
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots
                .iter()
                .map(|bot| bot.id.clone())
                .collect::<Vec<_>>();
            shell.workspace.main_bot = Some(ids[0].clone());
            shell.new_goal(window, cx);
            let editor = shell.pages.home.goals.editor.as_mut().unwrap();
            let eligible = ids.iter().cloned().collect();
            editor.switch_project("/work/second".into(), Some(ids[1].clone()), &eligible);
            assert_eq!(editor.lead.as_deref(), Some(ids[1].as_str()));
            editor.role(ids[0].clone(), true);
            editor.role(ids[2].clone(), false);
            editor
                .goal
                .update(cx, |input, cx| input.set_text("Keep my draft".into(), cx));
            editor.done_when.update(cx, |input, cx| {
                input.set_text("Keep my evidence target".into(), cx)
            });
            editor.switch_project("/work/third".into(), Some(ids[1].clone()), &eligible);
            assert_eq!(editor.lead.as_deref(), Some(ids[0].as_str()));
            assert_eq!(editor.workers, vec![ids[2].clone()]);
            assert_eq!(editor.goal.read(cx).content, "Keep my draft");
            assert_eq!(editor.done_when.read(cx).content, "Keep my evidence target");
            let restricted = [ids[1].clone()].into_iter().collect();
            editor.switch_project("/work/restricted".into(), Some(ids[1].clone()), &restricted);
            assert!(editor.lead.is_none());
            assert!(editor.workers.is_empty());
            assert_eq!(editor.goal.read(cx).content, "Keep my draft");
        })
        .unwrap();
    }

    #[test]
    fn changing_main_bot_or_switching_project_does_not_restore_a_lead_the_user_cleared() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |shell, window, cx| {
            let id = shell
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots[0]
                .id
                .clone();
            shell.workspace.main_bot = Some(id.clone());
            shell.new_goal(window, cx);
            let editor = shell.pages.home.goals.editor.as_mut().unwrap();
            editor.role(id.clone(), true);
            assert!(editor.lead.is_none());
            assert!(editor.lead_edited);
            let eligible = [id.clone()].into_iter().collect();
            editor.switch_project("/work/second".into(), Some(id), &eligible);
            assert!(editor.lead.is_none());
            shell.workspace.main_bot = None;
            shell.new_goal(window, cx);
            assert!(
                shell
                    .pages
                    .home
                    .goals
                    .editor
                    .as_ref()
                    .unwrap()
                    .lead
                    .is_none()
            );
        })
        .unwrap();
    }

    #[test]
    fn a_preferred_main_bot_never_replaces_its_explicit_worker_role() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |shell, window, cx| {
            let ids = shell
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots
                .iter()
                .map(|bot| bot.id.clone())
                .collect::<Vec<_>>();
            shell.workspace.main_bot = Some(ids[0].clone());
            shell.new_goal(window, cx);
            let editor = shell.pages.home.goals.editor.as_mut().unwrap();
            editor.role(ids[1].clone(), false);
            let eligible = ids.iter().cloned().collect();
            editor.switch_project("/work/second".into(), Some(ids[1].clone()), &eligible);
            assert_eq!(editor.lead.as_deref(), Some(ids[0].as_str()));
            assert_eq!(editor.workers, vec![ids[1].clone()]);
        })
        .unwrap();
    }
}
