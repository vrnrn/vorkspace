use super::editor::Edit;
use super::*;

const COLUMNS: [&str; 4] = ["To do", "In progress", "Waiting", "Closed"];
const BATCH: usize = 12;

fn lane(status: Status) -> usize {
    match status {
        Status::Todo => 0,
        Status::InProgress => 1,
        Status::Blocked | Status::NeedsInput | Status::InReview => 2,
        Status::Done | Status::Cancelled => 3,
    }
}

#[derive(Default)]
pub(super) struct Progress {
    total: usize,
    done: usize,
    cancelled: usize,
}

impl Progress {
    fn add(&mut self, status: Status) {
        self.total += 1;
        self.done += usize::from(status == Status::Done);
        self.cancelled += usize::from(status == Status::Cancelled);
    }

    pub(super) fn for_epic(data: &Board, id: &str) -> Self {
        let mut progress = Self::default();
        for ticket in data
            .tickets
            .iter()
            .filter(|t| t.epic.as_deref() == Some(id))
        {
            progress.add(ticket.status);
        }
        progress
    }

    pub(super) fn render(&self) -> Div {
        let live = self.total - self.cancelled;
        let mut text = if self.total == 0 {
            "No tasks yet".into()
        } else {
            format!("{} of {live} done", self.done)
        };
        if self.cancelled > 0 {
            text.push_str(&format!(" · {} cancelled", self.cancelled));
        }
        column(6.).child(quiet(text)).when(live > 0, |d| {
            d.child(
                div()
                    .w_full()
                    .h(px(3.))
                    .rounded_full()
                    .bg(content(0.09))
                    .child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(if self.done == live {
                                success()
                            } else {
                                working()
                            })
                            .w(vorkui::relative(self.done as f32 / live as f32)),
                    ),
            )
        })
    }
}

impl Shell {
    pub(super) fn work_overview(&self, data: &Board, width: f32, cx: &Context<Self>) -> Div {
        let work = &self.pages.board;
        let epics = work.view == View::Epics;
        let head = row()
            .child(title(if epics { "Epics" } else { "Tasks" }))
            .child(self.work_create_button(
                if epics {
                    Edit::NewEpic
                } else {
                    Edit::NewTask(work.filters.epic.clone())
                },
                cx,
            ));
        let tabs = row().gap_1().children(
            [
                (View::List, "List"),
                (View::Board, "Board"),
                (View::Epics, "Epics"),
            ]
            .map(|(view, label)| {
                chip(format!("work-view-{label}"), label, work.view == view).on_click(cx.listener(
                    move |this, _, _, cx| {
                        let work = &mut this.pages.board;
                        if (work.view == View::Epics) != (view == View::Epics) {
                            // The other filters don’t apply to both.
                            let team = work.filters.team.take();
                            work.filters.clear(cx);
                            work.filters.team = team;
                        }
                        work.preferred = view;
                        work.select(view);
                        cx.notify();
                    },
                ))
            }),
        );
        let mut page = column(16.)
            .child(head)
            .child(tabs)
            .child(self.work_filters(data, false, cx));
        if epics {
            return page.child(self.epic_index(data, cx));
        }
        let epic_names = if work.filters.query.is_empty() {
            HashMap::new()
        } else {
            data.epics
                .iter()
                .map(|e| (e.id.as_str(), e.title.as_str()))
                .collect()
        };
        let tickets = data
            .tickets
            .iter()
            .filter(|t| work.filters.matches(t, &epic_names))
            .collect::<Vec<_>>();
        if tickets.is_empty() {
            let copy = if data.tickets.is_empty() {
                (
                    "No tasks yet",
                    "Tell your main Bot what you’d like done, or add a task here.",
                )
            } else {
                (
                    "No matching tasks",
                    "Try a different search or clear your filters.",
                )
            };
            return page.child(empty(copy.0, copy.1));
        }
        page = page.child(if work.view == View::Board {
            self.kanban(&tickets, width, cx)
        } else {
            self.ticket_list(&tickets, width, cx)
        });
        page
    }

    pub(super) fn ticket_list(&self, tickets: &[&Ticket], width: f32, cx: &Context<Self>) -> Div {
        let (skip, pages) = self.work_page_controls(tickets.len(), false, cx);
        column(1.)
            .children(
                tickets
                    .iter()
                    .skip(skip)
                    .take(PAGE)
                    .map(|t| self.ticket_row(t, width, cx)),
            )
            .children(pages)
    }

    fn ticket_row(&self, ticket: &Ticket, width: f32, cx: &Context<Self>) -> Div {
        let owner = self.work_actor(&ticket.owner, cx);
        let status = ticket.status;
        let priority = ticket.priority;
        let mut meta = row().gap_2().flex_wrap().child(quiet(ticket.id.clone()));
        if width < 610. {
            meta = meta.child(status_mark(status));
        }
        if priority != Priority::Normal {
            meta = meta.child(priority_label(priority));
        }
        if let Some(epic) = &ticket.epic {
            meta = meta.child(quiet(epic.clone()));
        }
        if let Some(team) = self.team_tag(ticket.team.as_deref(), cx) {
            meta = meta.child(quiet(team).truncate());
        }
        if !ticket.sessions.is_empty() {
            meta = meta.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(icon("message-multiple", 12.))
                    .child(quiet(ticket.sessions.len().to_string())),
            );
        }
        if width < 490. {
            meta = meta.child(quiet(owner.clone()).truncate());
        }
        self.ticket_link(ticket, cx)
            .map(list_row)
            .child(
                column(2.)
                    .flex_1()
                    .child(heading(ticket.title.clone()).truncate())
                    .child(meta),
            )
            .when(width >= 610., |d| {
                d.child(div().w(px(108.)).child(status_mark(status)))
            })
            .when(width >= 490., |d| {
                d.child(
                    div()
                        .w(px(118.))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(self.work_bot(&ticket.owner, cx), |d, b| {
                            d.child(crate::avatar::bot_avatar(b, "idle", 15.))
                        })
                        .child(quiet(owner).truncate()),
                )
            })
            .child(icon("chevron-right", 12.))
    }

    fn ticket_link(&self, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let id = ticket.id.clone();
        let selector = format!("work-ticket-{id}");
        button(
            SharedString::from(selector.clone()),
            format!(
                "{id} · {} · {} · {} · {}",
                ticket.title,
                self.work_actor(&ticket.owner, cx),
                ticket.status.label(),
                ticket.priority.label()
            ),
            true,
        )
        .debug_selector(move || selector.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            this.pages.board.visit(Detail::Ticket(id.clone()));
            cx.notify();
        }))
    }

    fn kanban(&self, tickets: &[&Ticket], width: f32, cx: &Context<Self>) -> Div {
        // At small split-pane widths stack columns. No undiscoverable overflow.
        let wide = width >= 840.;
        let mut lanes: [Vec<&Ticket>; 4] = Default::default();
        for ticket in tickets {
            lanes[lane(ticket.status)].push(ticket);
        }
        div()
            .w_full()
            .min_w_0()
            .flex()
            .gap_3()
            .when(!wide, |d| d.flex_col())
            .children(lanes.into_iter().enumerate().map(|(i, items)| {
                let limit = BATCH + self.pages.board.expanded[i];
                let total = items.len();
                let top = row()
                    .px_1()
                    .child(heading(COLUMNS[i]))
                    .child(quiet(total.to_string()));
                column(8.)
                    .when(wide, |d| d.flex_1())
                    .child(top)
                    .when(total == 0, |d| d.child(quiet("No tasks").px_1().pt_2()))
                    .children(items.into_iter().take(limit).map(|ticket| {
                        let name = self.work_actor(&ticket.owner, cx);
                        let name = match self.team_tag(ticket.team.as_deref(), cx) {
                            Some(team) => format!("{name} · {team}"),
                            None => name,
                        };
                        self.ticket_link(ticket, cx)
                            .w_full()
                            .min_w_0()
                            .p_3()
                            .rounded(px(radius::CONTROL))
                            .border_1()
                            .border_color(content(0.085))
                            .bg(content(0.035))
                            .hover(|s| s.bg(fluid::hover(0.08)))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                row()
                                    .flex_wrap()
                                    .child(quiet(ticket.id.clone()))
                                    .child(status_mark(ticket.status)),
                            )
                            .child(heading(ticket.title.clone()))
                            .child(
                                row()
                                    .when_some(self.work_bot(&ticket.owner, cx), |d, b| {
                                        d.child(crate::avatar::bot_avatar(b, "idle", 15.))
                                    })
                                    .child(quiet(name).flex_1().truncate())
                                    .when(ticket.priority != Priority::Normal, |d| {
                                        d.child(priority_label(ticket.priority))
                                    }),
                            )
                    }))
                    .when(total > limit, |d| {
                        d.child(chip(format!("work-lane-{i}"), "Show more", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.pages.board.expanded[i] += BATCH;
                                cx.notify();
                            }),
                        ))
                    })
            }))
    }

    fn epic_index(&self, data: &Board, cx: &Context<Self>) -> Div {
        let mut progress: HashMap<&str, Progress> = HashMap::new();
        for t in &data.tickets {
            if let Some(id) = &t.epic {
                progress.entry(id).or_default().add(t.status);
            }
        }
        let epics = data
            .epics
            .iter()
            .filter(|e| {
                let filters = &self.pages.board.filters;
                filters.in_team(e.team.as_deref())
                    && filters.search([e.id.as_str(), &e.title, &e.description])
            })
            .collect::<Vec<_>>();
        if epics.is_empty() {
            return if data.epics.is_empty() {
                empty(
                    "No epics yet",
                    "Group related tasks into an epic to track progress toward a larger goal.",
                )
            } else {
                empty("No matching epics", "Try a different search.")
            };
        }
        let (skip, pages) = self.work_page_controls(epics.len(), false, cx);
        column(6.)
            .children(epics.into_iter().skip(skip).take(PAGE).map(|epic| {
                let id = epic.id.clone();
                let selector = format!("work-epic-{id}");
                button(
                    SharedString::from(selector.clone()),
                    format!("{id} · {}", epic.title),
                    true,
                )
                .debug_selector(move || selector.clone())
                .map(list_row)
                .py_3()
                .child(
                    column(6.)
                        .flex_1()
                        .child(quiet(match self.team_tag(epic.team.as_deref(), cx) {
                            Some(team) => format!("{id} · {team}"),
                            None => id.clone(),
                        }))
                        .child(heading(epic.title.clone()))
                        .when(!epic.description.is_empty(), |d| {
                            d.child(quiet(epic.description.clone()).truncate())
                        })
                        .child(progress.remove(id.as_str()).unwrap_or_default().render()),
                )
                .child(icon("chevron-right", 12.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pages.board.visit(Detail::Epic(id.clone()));
                    cx.notify();
                }))
            }))
            .children(pages)
    }

    pub(super) fn work_page_controls(
        &self,
        total: usize,
        sessions: bool,
        cx: &Context<Self>,
    ) -> (usize, Option<Div>) {
        let work = &self.pages.board;
        let page = if sessions {
            work.sessions.page
        } else {
            work.page
        };
        let current = page.min(total.saturating_sub(1) / PAGE);
        let skip = current * PAGE;
        let prefix = if sessions { "sessions" } else { "work" };
        let controls = (total > PAGE).then(|| {
            let steps = [
                ("Previous", current.checked_sub(1)),
                ("Next", (skip + PAGE < total).then_some(current + 1)),
            ];
            row()
                .pt_2()
                .child(
                    quiet(format!(
                        "{}–{} of {total}",
                        skip + 1,
                        (skip + PAGE).min(total)
                    ))
                    .flex_1(),
                )
                .children(steps.into_iter().filter_map(|(label, target)| {
                    let next = target?;
                    Some(
                        chip(format!("{prefix}-page-{label}"), label, false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let work = &mut this.pages.board;
                                if sessions {
                                    work.sessions.page = next;
                                    work.sessions.scroll.set_offset(Default::default());
                                } else {
                                    work.page = next;
                                    work.reset_position();
                                }
                                cx.notify();
                            },
                        )),
                    )
                }))
        });
        (skip, controls)
    }
}

pub(super) fn priority_label(priority: Priority) -> Div {
    let tone = match priority {
        Priority::Urgent => danger(),
        Priority::High => warning(),
        _ => content(0.56),
    };
    quiet(format!("{} priority", priority.label())).text_color(tone)
}

pub(super) fn empty(label: &'static str, detail: &'static str) -> Div {
    column(6.)
        .py_8()
        .px_2()
        .child(heading(label))
        .child(quiet(detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_state_has_a_lane_and_waiting_stays_distinct_from_done() {
        assert_eq!(Status::ALL.map(lane), [0, 1, 2, 2, 2, 3, 3]);
    }
}
