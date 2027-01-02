//! Named people belong here through explicit main-Bot creation or assignment.
use super::*;
use vorkspace_core::bot::{AskState, Bot, PeerAsk, Roster};
use vorkui::Div;

#[cfg(test)]
mod tests;

fn assigned_by(ask: &PeerAsk, main: &str) -> bool {
    ask.main_assignment && ask.from == main
}

fn team_project<'a>(main: &'a Bot, current: &'a str) -> Option<&'a str> {
    if !current.is_empty() && main.works_on(current) {
        Some(current)
    } else {
        main.projects.first().map(String::as_str)
    }
}

fn member(bot: &Bot, main: &Bot, project: &str) -> bool {
    bot.id != main.id
        && !bot.name.trim().is_empty()
        && !project.is_empty()
        && main.works_on(project)
        && bot.works_on(project)
        && (bot.created_by.as_deref() == Some(main.id.as_str())
            || bot.asks.iter().any(|ask| assigned_by(ask, &main.id)))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Status {
    NeedsYou,
    Working,
    ReportPending,
    Idle,
}

impl Status {
    fn for_bot(bot: &Bot, main: &str, activity: &str) -> Self {
        match activity {
            "needs-you" => Self::NeedsYou,
            "working" => Self::Working,
            _ if bot.asks.iter().any(|ask| {
                assigned_by(ask, main) && ask.state == AskState::Finished && ask.answer.is_some()
            }) =>
            {
                Self::ReportPending
            }
            _ => Self::Idle,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::ReportPending => "Report pending",
            Self::Idle => "Idle",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs-you",
            Self::Working => "working",
            Self::ReportPending => "report-pending",
            Self::Idle => "idle",
        }
    }

    fn avatar(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs-you",
            Self::Working => "working",
            Self::ReportPending | Self::Idle => "idle",
        }
    }
}

fn participants<'a>(roster: &'a Roster, main: &Bot, project: &str) -> Vec<&'a Bot> {
    roster
        .bots
        .iter()
        .filter(|bot| member(bot, main, project))
        .collect()
}

impl Shell {
    pub(in crate::shell) fn task_panel_teammates(&self, cx: &Context<Self>) -> Option<Div> {
        let scope = self.task_scope(cx)?;
        let main_id = scope.as_str();
        let manager = self.bots.as_ref()?;
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed()?;
        if !roster.leads(main_id, self.workspace.main_bot.as_deref()) {
            return None;
        }
        let main = roster.get(main_id)?;
        let project = team_project(main, &self.workspace.project)?;
        let bots = manager.read(cx);
        let mut teammates = participants(roster, main, project)
            .into_iter()
            .map(|bot| {
                (
                    bot,
                    Status::for_bot(bot, main_id, bots.activity(&bot.id, cx)),
                )
            })
            .collect::<Vec<_>>();
        if teammates.is_empty() {
            return None;
        }
        teammates.sort_by(|(a, status_a), (b, status_b)| {
            status_a
                .cmp(status_b)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        let count = teammates.len();
        let rows = teammates.into_iter().map(|(bot, status)| {
            let id = bot.id.clone();
            let selector = format!("task-panel-teammate-{id}");
            let status_selector = format!("task-panel-teammate-status-{id}-{}", status.key());
            let specialty_selector = format!("task-panel-teammate-specialty-{id}");
            let manager = manager.clone();
            let has_chat = bot.session_id.is_some();
            let label = if bot.specialty.trim().is_empty() {
                format!("{} · {}. Open chat", bot.label(), status.label())
            } else {
                format!(
                    "{} · {} · {}. Open chat",
                    bot.label(),
                    bot.specialty,
                    status.label()
                )
            };
            crate::controls::button(SharedString::from(selector.clone()), label, has_chat)
                .debug_selector(move || selector.clone())
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(6.))
                .rounded(px(radius::CONTROL))
                .when(has_chat, |d| {
                    d.cursor_pointer().hover(|s| s.bg(content(0.05)))
                })
                .child(crate::avatar::bot_avatar(bot, status.avatar(), 22.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.85))
                                        .child(bot.label()),
                                )
                                .child(
                                    div()
                                        .debug_selector(move || status_selector.clone())
                                        .flex_shrink_0()
                                        .text_size(px(11.))
                                        .text_color(content(if status == Status::NeedsYou {
                                            0.85
                                        } else {
                                            0.5
                                        }))
                                        .child(status.label()),
                                ),
                        )
                        .when(!bot.specialty.trim().is_empty(), |d| {
                            d.child(
                                div()
                                    .debug_selector(move || specialty_selector.clone())
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.5))
                                    .child(bot.specialty.clone()),
                            )
                        }),
                )
                // Do not hold Shell's entity while Bots::open publishes its
                // existing navigation event back to that same Shell.
                .on_click(move |_, window, cx| {
                    if has_chat {
                        manager.update(cx, |bots, cx| bots.open(&id, window, cx));
                    }
                    cx.stop_propagation();
                })
        });
        Some(
            div()
                .debug_selector(|| "task-panel-teammates".into())
                .min_h_0()
                .max_h(px(260.))
                .flex_shrink_1()
                .flex()
                .flex_col()
                .px_2()
                .pb_2()
                .child(
                    section_label("Teammates").flex_shrink_0().child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(count.to_string()),
                    ),
                )
                .child(
                    div()
                        .id("task-panel-teammate-list")
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows),
                ),
        )
    }
}
