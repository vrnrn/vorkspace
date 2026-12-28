//! Archived teammates and previous team decisions remain available from Activity.
//! Current recommendations are reviewed in the Bot's own chat.
use super::*;
use vorkspace_core::store::TeamSize;

#[derive(Default)]
pub(super) struct Hiring {
    busy: bool,
    error: Option<String>,
    show_history: bool,
}

impl Shell {
    fn await_team_change(
        &mut self,
        saved: async_channel::Receiver<Result<(), String>>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.pages.home.hiring;
        state.busy = true;
        state.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = saved.recv().await.unwrap_or_else(|_| {
                Err("Couldn’t confirm the team change. Check Home before retrying.".into())
            });
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.pages.home.hiring;
                state.busy = false;
                state.error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn team_history(&self, cx: &Context<Self>) -> Option<Div> {
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let team = shared.team();
        let size = team.size(shared.committed()?, self.workspace.main_bot.as_deref());
        let state = &self.pages.home.hiring;
        if team.archived.is_empty()
            && team.history.is_empty()
            && state.error.is_none()
            && size.headcount == 0
        {
            return None;
        }
        let expanded = state.show_history;
        let mut section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .when_some(state.error.clone(), |d, msg| {
                d.child(quiet(msg).text_color(warning()))
            })
            .child(
                button("home-team-history", "Review team changes", true)
                    .debug_selector(|| "home-team-history".into())
                    .map(list_row)
                    .child(div().font_weight(FontWeight::MEDIUM).child("Team"))
                    .child(
                        quiet(format!(
                            "{} of {} seats in use",
                            size.headcount, size.budget
                        ))
                        .flex_1(),
                    )
                    .when(!team.archived.is_empty(), |d| {
                        d.child(quiet(format!("{} archived", team.archived.len())))
                    })
                    .child(
                        icon(
                            if expanded {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.,
                        )
                        .text_color(content(0.5)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pages.home.hiring.show_history = !expanded;
                        cx.notify();
                    })),
            );
        if !expanded {
            return Some(section);
        }
        section = section.child(quiet(
            "Your main Bot doesn’t use a teammate seat. You approve every hire.",
        ));
        for archive in &team.archived {
            let id = archive.id.clone();
            let name = archive.name.clone();
            let at = archive.at;
            let selector = format!("team-restore-{id}");
            section = section.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        secondary_button(
                            SharedString::from(selector.clone()),
                            format!("Restore {name}"),
                            false,
                            state.busy,
                        )
                        .debug_selector(move || selector.clone())
                        .child("Restore…")
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.confirm_restore(id.clone(), &name, at, size, window, cx);
                            },
                        )),
                    ),
            );
        }
        for change in &team.history {
            let label = match change.action.as_str() {
                "hired" => "Hired",
                "declined" => "Declined proposal for",
                "expired" => "Main Bot or chat changed. Expired proposal for",
                "archived" => "Archived",
                "restored" => "Restored",
                _ => continue,
            };
            section = section.child(quiet(format!("{label} {}", change.name)));
        }
        Some(section)
    }

    fn confirm_restore(
        &mut self,
        id: String,
        name: &str,
        at: u64,
        size: TeamSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pages.home.hiring.busy {
            return;
        }
        let mut detail = "The Bot returns with its saved conversation, memory and documents. Scheduled habits can run again.".to_owned();
        if size.expanding() {
            detail.push_str(&format!(
                " Restoring adds a seat and raises your budget to {}.",
                size.headcount + 1
            ));
        }
        let answer = window.prompt(
            vorkui::PromptLevel::Warning,
            &format!("Restore {name}?"),
            Some(&detail),
            &["Cancel", "Restore"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await.ok() != Some(1) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let owner = this.app_core.read(cx).bot_roster.clone();
                let saved =
                    owner.update(cx, |shared, cx| shared.restore_teammate(id, at, size, cx));
                this.await_team_change(saved, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::home::tests::{click, work_window};
    use vorkspace_core::{
        bot::{Bot, RequestOrigin},
        store::HireProposal,
    };
    use vorkui::{TestAppContext, VisualTestContext};

    #[test]
    fn switching_main_bot_clears_the_card_and_badge_and_keeps_the_expiry() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        let (lead, other) = win
            .update(visual, |shell, _, cx| {
                let roster = shell
                    .app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .committed()
                    .unwrap();
                (roster.bots[0].clone(), roster.bots[1].id.clone())
            })
            .unwrap();
        click(visual, "home-main-bot-choose");
        click(visual, &format!("home-main-bot-select-{}", lead.id));
        win.update(visual, |shell, _, cx| {
            let proposal = HireProposal {
                id: "candidate".into(),
                candidate: Bot {
                    name: "Patch".into(),
                    created_by: Some(lead.id.clone()),
                    ..Default::default()
                },
                source: RequestOrigin {
                    session: lead.session_id.unwrap(),
                    message_id: "first".into(),
                },
                reason: "Repeated work on CLI regression tests".into(),
                evidence: Some("Two regression suites need ongoing maintenance.".into()),
                created_at: 1,
            };
            locked(&shell.store)
                .unwrap()
                .save_setting(
                    "team-hire/candidate",
                    &serde_json::to_string(&proposal).unwrap(),
                )
                .unwrap();
            shell
                .app_core
                .read(cx)
                .bot_roster
                .clone()
                .update(cx, |shared, cx| shared.refresh_team(cx));
        })
        .unwrap();
        visual.run_until_parked();
        let row = format!("home-attention-{}", lead.session_id.unwrap());
        assert!(visual.debug_bounds(&row).is_some());
        assert!(visual.debug_bounds("hire-approve").is_none());
        win.update(visual, |shell, _, _| {
            assert_eq!(shell.pending_home_count(), 1);
            assert_eq!(shell.dock_badge(), 1, "the Dock agrees with Home");
        })
        .unwrap();
        assert!(visual.debug_bounds("home-main-bot-open").is_none());
        click(visual, "home-activity");
        click(visual, "home-main-bot-choose");
        click(visual, &format!("home-main-bot-select-{other}"));
        assert!(visual.debug_bounds(&row).is_none());
        win.update(visual, |shell, _, cx| {
            assert_eq!(shell.pending_home_count(), 0);
            assert_eq!(shell.dock_badge(), 0);
            let shared = shell.app_core.read(cx).bot_roster.read(cx);
            assert_eq!(shared.team().history[0].action, "expired");
            assert_eq!(shared.team().history[0].name, "Patch");
            assert_eq!(shared.committed().unwrap().bots.len(), 3);
        })
        .unwrap();
    }
}
