use super::*;
use crate::shell::page::{card, link, row, stack, title};
use vorkspace_core::{
    store::{ActionEdit, ActionItem},
    work::{Board, Status, Ticket},
};

#[derive(Default)]
pub(super) struct Cards {
    visible: bool,
    read: Option<vorkui::Task<()>>,
    dirty: bool,
    reveal: Option<String>,
    pub(super) saving: bool,
    pub(super) items: Vec<ActionItem>,
    tasks: Option<ActiveTasks>,
    pub(super) loaded: bool,
    task_error: Option<String>,
    pub(super) item_error: Option<String>,
    pub(super) message: Option<String>,
}

/// Project the board on the reader thread. A frame on Home only needs the
/// five most recent active tickets and a count, regardless of board size.
struct ActiveTasks {
    count: usize,
    recent: Vec<Ticket>,
}

impl From<Board> for ActiveTasks {
    fn from(board: Board) -> Self {
        let mut active = board.tickets.into_iter().filter(|t| {
            !t.status.closed()
                && (t.status != Status::Todo || t.sessions.iter().any(|s| s.active()))
        });
        let mut recent = Vec::with_capacity(5);
        recent.extend(active.by_ref().take(5));
        let count = recent.len() + active.count();
        Self { count, recent }
    }
}

impl Shell {
    pub(in crate::shell) fn sync_home_cards(&mut self, visible: bool, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.cards;
        if state.visible == visible {
            return;
        }
        state.visible = visible;
        if visible {
            self.refresh_home_cards(cx);
        } else {
            state.read = None;
            state.dirty = false;
            state.tasks = None;
            state.task_error = None;
            state.item_error = None;
            state.loaded = false;
            self.pages.home.actions.picker = None;
            if !self.showing_home() && self.pages.settings.is_none() {
                self.pages.home.main_bot_picker = false;
                self.pages.home.scroll.set_offset(Default::default());
            }
            self.pages.home.actions.deadline = None;
        }
    }

    pub(in crate::shell) fn refresh_home_cards(&mut self, cx: &mut Context<Self>) {
        self.read_home_cards(true, cx);
    }

    pub(in crate::shell) fn refresh_action_items(&mut self, cx: &mut Context<Self>) {
        self.read_home_cards(false, cx);
    }

    fn read_home_cards(&mut self, include_tasks: bool, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.cards;
        if !state.visible {
            return;
        }
        if state.read.is_some() || state.saving {
            state.dirty = true;
            return;
        }
        let include_tasks = include_tasks || state.tasks.is_none() || state.dirty;
        state.dirty = false;
        let db = self.store.clone();
        let read = cx.background_executor().spawn(async move {
            with_reader(&db, |reader| {
                let items = reader.action_items().map(|mut items| {
                    // Stable grouping lets the virtual list address each row directly.
                    items.sort_by_key(|item| item.done);
                    items
                });
                let tasks = include_tasks.then(|| reader.work_board().map(ActiveTasks::from));
                Ok((items, tasks))
            })
        });
        state.read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                let state = &mut this.pages.home.cards;
                state.read = None;
                if !state.visible {
                    return;
                }
                if state.dirty {
                    this.refresh_home_cards(cx);
                    return;
                }
                let (items, tasks) = result.unwrap_or_else(|error| {
                    (Err(error.clone()), include_tasks.then_some(Err(error)))
                });
                if let Some(tasks) = tasks {
                    match tasks {
                        Ok(tasks) => {
                            state.tasks = Some(tasks);
                            state.task_error = None;
                        }
                        Err(e) => state.task_error = Some(e),
                    }
                }
                match items {
                    Ok(items) => {
                        state.item_error = None;
                        this.pages.home.actions.sync_items(&state.items, &items);
                        state.items = items;
                        state.loaded = true;
                        if let Some(id) = state.reveal.take()
                            && let Some(index) = state
                                .items
                                .iter()
                                .filter(|t| !t.done)
                                .position(|t| t.id == id)
                        {
                            this.pages.home.actions.scroll.scroll_to_reveal_item(index);
                        }
                        this.schedule_item_deadline(cx);
                    }
                    Err(e) => state.item_error = Some(e),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn save_action_edit(&mut self, edit: ActionEdit, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.cards;
        if state.saving || !state.visible {
            return;
        }
        state.saving = true;
        state.message = None;
        // A save supersedes an in-flight list read. Include any interrupted
        // board refresh in the follow-up read after the write finishes.
        state.dirty |= state.read.take().is_some();
        let shared = self.app_core.read(cx).bot_roster.clone();
        let store = self.store.clone();
        let editor = matches!(
            edit,
            ActionEdit::Add { .. } | ActionEdit::Update { .. } | ActionEdit::Delete(_)
        );
        let added = matches!(edit, ActionEdit::Add { .. });
        let reveal = match &edit {
            ActionEdit::Toggle(before) if before.done => Some(before.id.clone()),
            _ => None,
        };
        if editor && let Some(fields) = &self.pages.home.actions.editor {
            fields.set_saving(true, cx);
        }
        let write = cx
            .background_executor()
            .spawn(async move { locked(&store)?.edit_action_item(edit) });
        cx.spawn(async move |this, cx| {
            let result = write.await;
            let changed = result.is_ok();
            let _ = this.update(cx, |this, cx| {
                let home = &mut this.pages.home;
                home.cards.saving = false;
                home.actions.picker = None;
                if changed {
                    if editor {
                        home.actions.editor = None;
                    }
                    home.cards.reveal = reveal;
                    if added {
                        home.actions.scroll.scroll_to(Default::default());
                    }
                } else {
                    if editor && let Some(fields) = &home.actions.editor {
                        fields.set_saving(false, cx);
                    }
                    home.cards.message = result.err();
                    this.refresh_action_items(cx);
                }
                cx.notify();
            });
            if changed {
                cx.update(|cx| {
                    shared.update(cx, |_, cx| cx.emit(crate::bots::DashboardChanged::Home))
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn home_cards(
        &mut self,
        inner: f32,
        first_run: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        // Everything else on Home is empty on a first launch. Show the way in.
        if first_run {
            return stack(GAP).w_full().child(card().child(self.home_start(cx)));
        }
        let split = inner >= page::SPLIT_WIDTH;
        let inbox = card().child(self.inbox(cx));
        let left = stack(GAP)
            .child(inbox)
            .child(self.active_tasks(cx).when(split, |d| d.flex_grow(1.)));
        // Beside a long column of work, an empty list would be a tall blank card.
        // Count the rows beyond the single line each quiet card shows anyway.
        let requests = self.notification_state.pending_input_sessions.len();
        let tasks = self.pages.home.cards.tasks.as_ref();
        let tasks = tasks.map_or(0, |tasks| tasks.recent.len());
        let unread = match self.unread_sessions(cx).len() {
            0 => 0,
            rows => rows + 1, // Its heading.
        };
        let busy = requests.saturating_sub(1) + tasks.saturating_sub(1) + unread > 1;
        let one_line = busy && self.action_list_empty();
        let items = if one_line {
            self.empty_action_card(split, cx)
        } else {
            self.action_card(cx)
        };
        let cards = if split && !one_line {
            div()
                .w_full()
                .flex()
                .gap(px(GAP))
                .child(left.flex_1())
                .child(items.w(px((inner - GAP) * 0.41)))
        } else {
            left.child(items)
        };
        let right = (inner * 0.326).max(264.);
        let chart_width = if split { inner - right - GAP } else { inner };
        let usage = div()
            .w_full()
            .flex()
            .gap(px(GAP))
            .when(!split, |d| d.flex_col())
            .child(
                self.token_activity(chart_width, cx)
                    .when(split, |d| d.flex_1()),
            )
            .child(self.api_cost_card(cx).when(split, |d| d.w(px(right))));
        stack(GAP).w_full().child(cards).child(usage)
    }

    fn active_tasks(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.pages.home.cards;
        let count = state.tasks.as_ref().map_or(0, |tasks| tasks.count);
        let head = page::card_header()
            .child(
                row()
                    .child(title("Active tasks"))
                    .when(count > 0, |d| d.child(quiet(count.to_string()))),
            )
            .child(
                link("home-all-tasks", "View all tasks")
                    .debug_selector(|| "home-all-tasks".into())
                    .child("View all")
                    .child(icon("chevron-right", 12.))
                    .on_click(cx.listener(|this, _, window, cx| this.show_board(None, window, cx))),
            );
        card()
            .debug_selector(|| "home-active-tasks".into())
            .gap_2()
            .child(head)
            .when_some(state.task_error.clone(), |d, msg| {
                d.child(quiet(msg).text_color(warning()))
            })
            .when(count == 0 && state.task_error.is_none(), |d| {
                d.child(
                    quiet(if state.tasks.is_some() {
                        "No active tasks."
                    } else {
                        "Reading tasks…"
                    })
                    .py_2(),
                )
            })
            .when_some(state.tasks.as_ref(), |d, tasks| {
                d.children(tasks.recent.iter().map(|t| self.home_ticket(t, cx)))
            })
    }

    fn home_ticket(&self, t: &Ticket, cx: &mut Context<Self>) -> Div {
        let bot = self
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .and_then(|r| r.get(&t.owner));
        let id = t.id.clone();
        let key = format!("home-active-{id}");
        let color = match t.status {
            Status::NeedsInput => warning(),
            Status::Blocked => danger(),
            Status::Done => success(),
            Status::InProgress => working(),
            _ => content(0.6),
        };
        let status = if t.status == Status::Todo && t.sessions.iter().any(|s| s.state == "Queued") {
            "Queued"
        } else {
            t.status.label()
        };
        button(
            SharedString::from(key.clone()),
            format!("Open {} · {} · {status}", t.id, t.title),
            true,
        )
        .debug_selector(move || key.clone())
        .map(list_row)
        .gap_2()
        .border_t_1()
        .border_color(content(0.055))
        .child(div().size(px(8.)).rounded_full().flex_shrink_0().bg(color))
        .child(
            stack(1.)
                .flex_1()
                .child(div().truncate().child(t.title.clone()))
                .child(
                    quiet(match self.team_tag(t.team.as_deref(), cx) {
                        Some(team) => format!("{} · {status} · {team}", t.id),
                        None => format!("{} · {status}", t.id),
                    })
                    .truncate(),
                ),
        )
        .when_some(bot, |d, bot| {
            d.child(
                row()
                    .gap_1()
                    .max_w(vorkui::relative(0.3))
                    .child(crate::avatar::bot_avatar(bot, "idle", 16.))
                    .child(quiet(bot.label()).min_w_0().truncate()),
            )
        })
        .child(icon("chevron-right", 12.).text_color(content(0.5)))
        .on_click(
            cx.listener(move |this, _, window, cx| this.show_work_ticket(id.clone(), window, cx)),
        )
    }
}
