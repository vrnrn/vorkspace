use super::*;

fn member_status(status: &BotGoalMemberStatus, lead: bool) -> &'static str {
    match status.outcome.as_deref() {
        Some("completed") if status.has_result => "Report ready",
        Some("completed") => "Finished · no saved report",
        Some("interrupted") => "Stopped",
        Some("failed") => "Failed",
        Some(_) => "Check chat",
        None => match status.delivery {
            BotWorkDelivery::Pending if lead => "Waiting for excerpts",
            BotWorkDelivery::Pending | BotWorkDelivery::NotNeeded => "Not sent",
            BotWorkDelivery::Accepted => "Received",
            BotWorkDelivery::Unconfirmed => "Delivery unconfirmed",
            BotWorkDelivery::Failed => "Delivery failed",
        },
    }
}

fn progress(view: &BotGoalView) -> String {
    match view.goal.state {
        BotGoalState::Closed => "Closed".into(),
        BotGoalState::Cancelled => "Ended".into(),
        BotGoalState::Open if !view.available => "Check folder access".into(),
        BotGoalState::Open if view.goal.lead.result.is_some() => "Final report ready".into(),
        BotGoalState::Open => {
            let ready = view
                .goal
                .workers
                .iter()
                .filter(|w| w.result.is_some())
                .count();
            format!("{ready} of {} reports", view.goal.workers.len())
        }
    }
}

impl Shell {
    pub(in crate::shell::home) fn goal_section(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let state = &self.pages.home.goals;
        if state.rows.is_empty()
            && state.before.is_empty()
            && state.editor.is_none()
            && state.selected.is_none()
            && state.read_error.is_none()
            && state.error.is_none()
        {
            return None;
        }
        let (title, count) = if state.editor.is_some() {
            ("New team goal", None)
        } else if state.selected.is_some() {
            ("Team goal", None)
        } else {
            ("Team goals", Some(state.open_count))
        };
        let mut panel = section(title, count)
            .debug_selector(|| "home-goals".into())
            .when_some(state.error.clone(), |d, msg| {
                d.child(quiet(msg).text_color(warning()))
            });
        if let Some(error) = &state.read_error {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        quiet(format!("Couldn’t open team goals. {error}")).text_color(warning()),
                    )
                    .child(
                        secondary_button("goals-retry", "Try again", false, false)
                            .child("Try again")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.refresh_home_goals(true, cx)),
                            ),
                    ),
            );
        }
        if let Some(editor) = self.goal_editor(cx) {
            return Some(panel.child(editor));
        }
        if let Some(view) = state.selected() {
            return Some(panel.child(self.goal_detail(view, compact, cx)));
        }
        if state.selected.is_some() && state.read.is_some() {
            return Some(panel.child(quiet("Opening the goal…")));
        }
        let panel = panel.children(state.rows.iter().take(PER_PAGE).map(|view| {
            let goal = &view.goal;
            let lead = self.home_bot(&goal.lead.bot_id, cx);
            let id = goal.id.clone();
            let key = format!("goal-open-{id}");
            let contact = match lead {
                Some(bot) if goal.collect_questions => format!("Ask through {}", bot.label()),
                Some(bot) => format!("Workers ask directly · {} leads", bot.label()),
                None => "Lead unavailable".into(),
            };
            let summary = format!(
                "{} · {} · {contact}",
                project_name(&goal.project),
                progress(view)
            );
            button(
                SharedString::from(key.clone()),
                format!("{}. {summary}", goal.goal),
                true,
            )
            .map(list_row)
            .debug_selector(move || key.clone())
            .child(
                lead.map(|b| crate::avatar::bot_avatar(b, "idle", 22.))
                    .unwrap_or_else(|| icon("bot", 22.).into_any_element()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(goal.goal.clone()),
                    )
                    .child(quiet(summary).truncate()),
            )
            .child(icon("chevron-right", 12.))
            .on_click(cx.listener(move |this, _, _, cx| this.select_goal(Some(id.clone()), cx)))
        }));
        Some(panel.children(history_controls(
            (!state.before.is_empty()).then_some(("goals-newer", "Newer")),
            state.older.is_some().then_some(("goals-older", "Older")),
            Self::step_goals,
            cx,
        )))
    }

    fn goal_detail(&self, view: &BotGoalView, compact: bool, cx: &Context<Self>) -> Div {
        let goal = &view.goal;
        let state = &self.pages.home.goals;
        let id = goal.id.clone();
        let close = id.clone();
        let repeat = id.clone();
        let active = members(goal).any(|m| turn_driver::goal_run(&self.store, m, cx).is_some());
        let can_close = !active && state.result(&goal.lead.bot_id).is_some();
        let pending: Vec<_> = goal
            .workers
            .iter()
            .filter(|worker| {
                view.members.iter().any(|member| {
                    member.bot_id == worker.bot_id && member.delivery == BotWorkDelivery::Pending
                }) && turn_driver::goal_run(&self.store, worker, cx).is_none()
            })
            .map(|worker| worker.bot_id.clone())
            .collect();
        let group = state.preview.as_deref().filter(|reviews| reviews.len() > 1);
        let offer_group = state.preview.is_none()
            && pending.len() > 1
            && view.available
            && !state.confirm_end
            && goal.approved.is_empty()
            && goal.state == BotGoalState::Open;
        let back = secondary_button("goals-back", "Back to goals", false, state.busy)
            .debug_selector(|| "goals-back".into())
            .child(icon("chevron-left", 12.))
            .child("Goals")
            .on_click(cx.listener(|this, _, _, cx| this.select_goal(None, cx)));
        let heading = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(back)
            .child(
                quiet(self.project_label(&goal.project))
                    .min_w_0()
                    .truncate(),
            )
            .child(quiet(progress(view)).flex_shrink_0())
            .when(
                view.available
                    && view.draft_project.is_some()
                    && !active
                    && goal.state != BotGoalState::Open,
                |d| {
                    d.child(div().flex_1()).child(
                        secondary_button(
                            "goal-again",
                            "Review again in a new draft",
                            false,
                            state.busy,
                        )
                        .debug_selector(|| "goal-again".into())
                        .child("Review again")
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.review_again(&repeat, window, cx),
                        )),
                    )
                },
            )
            .when(!active && state.can_preview_all(view), |d| {
                let goal_id = goal.id.clone();
                let lead = self
                    .home_bot(&goal.lead.bot_id, cx)
                    .map(Bot::label)
                    .unwrap_or_else(|| "lead".into());
                let label = format!("Preview all {} excerpts for {lead}", goal.workers.len());
                d.child(div().flex_1()).child(
                    secondary_button("goal-preview-all", label.clone(), false, state.busy)
                        .debug_selector(|| "goal-preview-all".into())
                        .max_w_full()
                        .child(div().min_w_0().truncate().child(label))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.preview_all_reports(&goal_id, window, cx);
                        })),
                )
            })
            .when(offer_group, |d| {
                let label = format!("Preview for {} workers", pending.len());
                d.child(div().flex_1()).child(
                    secondary_button("goal-preview-workers", label.clone(), false, state.busy)
                        .debug_selector(|| "goal-preview-workers".into())
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.preview_recipients(&pending, window, cx)
                        })),
                )
            });
        let panel = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .child(heading)
            .child(div().font_weight(FontWeight::MEDIUM).child(goal.goal.clone()))
            .child(quiet(format!("Done when · {}", goal.done_when)))
            .when_some(view.problem.clone(), |d, problem| {
                d.child(quiet(problem).text_color(warning()))
            })
            .when(view.available && goal.state == BotGoalState::Open, |d| {
                let next = if goal.lead.result.is_some() {
                    "Check the final report against the selected evidence before closing."
                } else if goal.collect_questions {
                    "Workers outline the choices. The lead groups questions from the excerpts you select."
                } else {
                    "One read-only turn per Bot. Select which worker excerpts to share with the lead."
                };
                d.child(quiet(next))
            })
            .when_some(group, |d, reviews| d.child(self.goal_prompt(reviews, cx)))
            .children(members(goal).filter_map(|member| {
                let status = view.members.iter().find(|s| s.bot_id == member.bot_id)?;
                Some(self.goal_member(view, member, status, compact, cx))
            }));
        if goal.state != BotGoalState::Open {
            return panel;
        }
        let mut actions = div().flex().flex_wrap().items_center().gap_2().pt_1();
        if state.confirm_end {
            let keep = secondary_button("goal-keep", "Keep goal open", false, state.busy)
                .debug_selector(|| "goal-keep".into())
                .child("Keep open")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pages.home.goals.confirm_end = false;
                    cx.notify();
                }));
            actions = actions
                .child(quiet("End the round and stop its active turns? Work already done stays in each chat."))
                .child(keep);
        } else if can_close {
            actions = actions.child(
                primary_button("goal-close", "Close goal", state.busy)
                    .debug_selector(|| "goal-close".into())
                    .child("Close goal")
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.finish_goal(&close, false, cx)),
                    ),
            );
        }
        let label = if state.confirm_end {
            "End and stop"
        } else {
            "End goal…"
        };
        panel.child(
            actions.child(
                secondary_button("goal-end", label, true, state.busy)
                    .debug_selector(|| "goal-end".into())
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.finish_goal(&id, true, cx))),
            ),
        )
    }

    fn goal_member(
        &self,
        view: &BotGoalView,
        member: &BotGoalMember,
        status: &BotGoalMemberStatus,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.pages.home.goals;
        let id = &member.bot_id;
        let goal = &view.goal;
        let bot = self.home_bot(id, cx);
        let lead = id == &goal.lead.bot_id;
        let name = bot
            .map(Bot::label)
            .unwrap_or_else(|| "Bot unavailable".into());
        let role = if lead { "Lead" } else { "Worker" };
        let session = member.session;
        let result = state.result(id);
        let preview = state
            .preview
            .as_deref()
            .filter(|reviews| reviews.iter().any(|p| &p.bot == id));
        let live = turn_driver::goal_run(&self.store, member, cx);
        let waiting = live.is_some()
            && goal.state == BotGoalState::Open
            && self.notification_chat(session, cx).is_some_and(|view| {
                let chat = view.read(cx);
                chat.running_goal(&member.message_id).is_some() && chat.needs_approval()
            });
        let message = if live.is_some() && goal.state == BotGoalState::Cancelled {
            "Stop requested"
        } else if waiting {
            "Needs you"
        } else if live.is_some() {
            "Working"
        } else if goal.state != BotGoalState::Open && status.delivery == BotWorkDelivery::Pending {
            "Not sent"
        } else if lead && status.delivery == BotWorkDelivery::Pending && !state.share.is_empty() {
            "Ready to review"
        } else if status.has_result && state.read.is_none() && result.is_none() {
            "Report unavailable"
        } else {
            member_status(status, lead)
        };
        let mut header = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                bot.map(|b| {
                    crate::avatar::bot_avatar(
                        b,
                        if waiting {
                            "needs-you"
                        } else if live.is_some() {
                            "working"
                        } else {
                            "idle"
                        },
                        22.,
                    )
                })
                .unwrap_or_else(|| icon("bot", 22.).into_any_element()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{name} · {role}")),
                    )
                    .child(quiet(message).truncate().when(waiting, |d| {
                        d.debug_selector(move || format!("goal-waiting-{session}"))
                            .text_color(warning())
                    })),
            );
        let mut actions = div().flex().flex_wrap().gap_2().items_center();
        let open = goal.state == BotGoalState::Open;
        let can_prepare = open && view.available && !state.confirm_end;
        let lead_unsent = view
            .members
            .iter()
            .find(|s| s.bot_id == goal.lead.bot_id)
            .is_some_and(|s| s.delivery == BotWorkDelivery::Pending)
            && turn_driver::goal_run(&self.store, &goal.lead, cx).is_none();
        if let Some(run) = live {
            let member = member.clone();
            actions = actions.child(
                secondary_button(
                    ("goal-stop", session as usize),
                    format!("Stop {name}"),
                    true,
                    false,
                )
                .debug_selector(move || format!("goal-stop-{session}"))
                .child("Stop")
                .on_click(
                    cx.listener(move |this, _, _, cx| this.stop_goal_member(&member, &run, cx)),
                ),
            );
        } else if can_prepare
            && status.delivery == BotWorkDelivery::Pending
            && preview.is_none()
            && (lead || goal.approved.is_empty())
            && (!lead || !state.share.is_empty())
        {
            let label = if lead {
                "Preview report request"
            } else {
                "Preview"
            };
            let id = id.clone();
            actions = actions.child(
                secondary_button(
                    ("goal-preview", session as usize),
                    format!("{label} for {name}"),
                    false,
                    state.busy,
                )
                .debug_selector(move || format!("goal-preview-{session}"))
                .child(label)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.preview_goal(&id, window, cx)),
                ),
            );
        }
        if view.available {
            let linked = result.is_some();
            let (goal_id, worker_id) = (goal.id.clone(), id.clone());
            let label = if linked { "Open report" } else { "Open chat" };
            actions = actions.child(
                secondary_button(
                    ("goal-chat", session as usize),
                    format!("{label} · {name}"),
                    false,
                    false,
                )
                .debug_selector(move || format!("goal-chat-{session}"))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if linked {
                        let (goal_id, worker_id) = (goal_id.clone(), worker_id.clone());
                        this.resolve_home_link(
                            session,
                            move |store| {
                                Store::read_bot_goal_result(store, &goal_id, &worker_id, 1)
                            },
                            cx,
                        );
                    } else {
                        this.open_work_source(session, None, window, cx);
                    }
                })),
            );
        }
        let mut actions = Some(actions);
        if !compact {
            header = header.children(actions.take())
        }
        let mut card = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(radius::CONTAINER))
            .border_1()
            .border_color(content(0.10))
            .child(header)
            .children(actions);
        if let Some(evidence) = result {
            card = card.child(
                div()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .child(super::super::work::excerpt(evidence)),
            );
            if !lead && can_prepare && lead_unsent {
                let selected = state.share.contains(id);
                let label = if selected {
                    "Selected for lead"
                } else if evidence.truncated {
                    "Include this excerpt"
                } else {
                    "Include for lead"
                };
                let id = id.clone();
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(
                            secondary_button(
                                ("goal-share", session as usize),
                                format!("{label} · {name}"),
                                false,
                                state.busy,
                            )
                            .debug_selector(move || format!("goal-share-{session}"))
                            .aria_selected(selected)
                            .when(selected, |d| d.bg(content(0.09)).child(icon("check", 12.)))
                            .child(label)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.toggle_excerpt(&id, cx)),
                            ),
                        )
                        .when(evidence.truncated, |d| {
                            d.child(quiet(format!("First {EXCERPT} characters")))
                        }),
                );
            } else if goal.approved.iter().any(|approved| &approved.bot_id == id) {
                card = card.child(quiet("Selected for the lead’s report"));
            }
        }
        if let Some(reviews) = preview.filter(|reviews| reviews.len() == 1) {
            card = card.child(self.goal_prompt(reviews, cx));
        }
        card
    }

    fn goal_prompt(&self, reviews: &[Review], cx: &Context<Self>) -> Div {
        let busy = self.pages.home.goals.busy;
        let mut disabled = busy;
        let mut details = Vec::new();
        let mut names = Vec::new();
        for review in reviews {
            let name = self
                .home_bot(&review.bot, cx)
                .map(Bot::label)
                .unwrap_or_else(|| "Bot unavailable".into());
            let provider = self
                .notification_chat(review.dispatch.session, cx)
                .map(|chat| {
                    let chat = chat.read(cx);
                    let provider = Kind::display_label(&chat.summary.provider);
                    let model = chat.bot_model_label();
                    if model.is_empty() || model.eq_ignore_ascii_case(provider) {
                        format!("{provider} · Read-only")
                    } else {
                        format!("{provider} · {model} · Read-only")
                    }
                })
                .unwrap_or_else(|| "Read-only".into());
            let line = if let Err(error) = self.review_chat(review, cx) {
                disabled = true;
                quiet(format!("{name} · {error}")).text_color(warning())
            } else {
                quiet(format!("{name} · {provider}"))
            };
            names.push(name);
            details.push(line);
        }
        let recipients = names.join(", ");
        let label = if reviews.len() == 1 {
            format!("Send to {recipients}")
        } else {
            format!("Send to {} workers", reviews.len())
        };
        let prompt = reviews[0].dispatch.prompt.clone();
        let outgoing = reviews.to_vec();
        let send = primary_button("goal-send", label.clone(), disabled)
            .debug_selector(|| "goal-send".into())
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !disabled {
                    this.send_goal(&outgoing, cx);
                }
            }));
        let dismiss = secondary_button("goal-dismiss", "Close preview", false, busy)
            .debug_selector(|| "goal-dismiss".into())
            .child("Close preview")
            .on_click(cx.listener(|this, _, _, cx| {
                let state = &mut this.pages.home.goals;
                if !state.busy {
                    state.preview = None;
                    state.error = None;
                    cx.notify();
                }
            }));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .debug_selector(|| "goal-review".into())
            .role(Role::Group)
            .aria_label(format!("Message for {recipients}"))
            .when_some(self.pages.home.goals.preview_focus.as_ref(), |d, focus| d.track_focus(focus))
            .children(details)
            .child(
                div()
                    .p_3()
                    .text_size(px(13.))
                    .line_height(px(19.))
                    .bg(content(0.04))
                    .rounded(px(radius::CONTROL))
                    .child(prompt),
            )
            .child(quiet(if reviews.len() > 1 {
                "Each Bot receives this message in its own conversation. App controls are off."
            } else {
                "Uses this Bot’s existing conversation and memory. App controls are off for this turn."
            }))
            .child(div().flex().flex_wrap().gap_2().child(send).child(dismiss))
    }
}
