//! Work is a global app pane. The saved layout knows only which pane is open.
//! The store owns tickets and revisions, Bots own execution, and this view
//! owns navigation, unsaved drafts and filters. No polling or transcript reads.
use super::*;
use crate::controls::{button, primary_button, secondary_button};
use crate::notifications::delivery::Target;
use crate::workspace::AppPane;
use serde_json::{Value, json};
use vorkspace_core::work::{Board, Epic, Priority, Status, Ticket};
use vorkspace_ui::{fluid, radius};
use vorkui::{Div, Hsla};

mod activity;
mod artifacts;
mod details;
mod editor;
mod filters;
mod overview;
mod sessions;
#[cfg(test)]
mod tests;

const PAGE: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    List,
    Board,
    Epics,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Detail {
    Ticket(String),
    Epic(String),
}

struct Visit {
    item: Detail,
    previous_page: usize,
    previous_offset: Point<Pixels>,
    previous_log_count: usize,
}

#[derive(Default)]
pub(super) struct WorkPages {
    visible: bool,
    sessions_visible: bool,
    #[cfg(test)]
    reads: usize,
    data: Option<Board>,
    read: Option<vorkui::Task<()>>,
    jump: Option<vorkui::Task<()>>,
    dirty: bool,
    saving: bool,
    read_error: Option<String>,
    error: Option<String>,
    view: View,
    preferred: View,
    trail: Vec<Visit>,
    filters: filters::Filters,
    scroll: ScrollHandle,
    page: usize,
    expanded: [usize; 4],
    log_count: usize,
    log: Option<LoadedLog>,
    /// A session link followed while the task editor held a draft.
    after_edit: Option<String>,
    edit: Option<editor::Draft>,
    sessions: sessions::Browser,
}

/// The latest part of one ticket's history. The board itself has none.
#[derive(Default)]
struct LoadedLog {
    ticket: String,
    entries: u64,
    from: u64,
    log: Vec<vorkspace_core::work::Entry>,
    /// Rich notes only. Absolute offsets survive pagination and tail reads.
    notes: HashMap<u64, crate::markdown::Note>,
    read: Option<vorkui::Task<()>>,
    error: Option<String>,
}

impl WorkPages {
    fn select(&mut self, view: View) {
        self.view = view;
        self.trail.clear();
        self.filters.picker = None;
        self.reset_range();
    }

    fn reset_range(&mut self) {
        self.expanded = [0; 4];
        self.page = 0;
        self.reset_position();
    }

    fn reset_position(&mut self) {
        self.jump = None;
        self.log_count = PAGE;
        self.error = None;
        self.scroll.set_offset(Default::default());
    }

    fn path(&self) -> impl DoubleEndedIterator<Item = &Detail> {
        self.trail.iter().map(|v| &v.item)
    }

    fn visit(&mut self, item: Detail) {
        if let Some(ix) = self.trail.iter().position(|v| v.item == item) {
            self.trail.truncate(ix + 1);
        } else {
            self.trail.push(Visit {
                item,
                previous_page: self.page,
                previous_offset: self.scroll.offset(),
                previous_log_count: self.log_count,
            });
        }
        self.page = 0;
        self.reset_position();
    }

    fn finish_edit(&mut self, saved: Option<Detail>) {
        self.edit = None;
        if let Some(detail) = saved {
            self.visit(detail);
        } else {
            self.reset_position();
        }
        if let Some(id) = self.after_edit.take() {
            self.visit(Detail::Ticket(id));
        }
    }

    fn back(&mut self) {
        self.reset_position();
        if let Some(previous) = self.trail.pop() {
            self.page = previous.previous_page;
            self.log_count = previous.previous_log_count;
            self.scroll.set_offset(previous.previous_offset);
        }
    }
}

impl Shell {
    pub(super) fn sync_board_visibility(
        &mut self,
        board: bool,
        sessions: bool,
        cx: &mut Context<Self>,
    ) {
        let visible = (board || sessions) && self.window.visible;
        let work = &mut self.pages.board;
        let first_sessions = visible && sessions && !work.sessions_visible;
        work.sessions_visible = visible && sessions;
        if !work.sessions_visible {
            work.sessions.chats = None;
        }
        // Sessions shares the board for ticket links, never the open task's log.
        // Keep the draft, navigation and scroll positions across both switches.
        if !visible || !board {
            work.log = None;
            work.jump = None;
        }
        if work.visible == visible && !first_sessions {
            return;
        }
        work.visible = visible;
        if visible {
            self.refresh_board(cx);
        } else {
            work.read = None;
            work.dirty = false;
            work.read_error = None;
            work.data = None;
        }
    }

    /// Read the open ticket's history when it is first shown, grows, or is
    /// scrolled further back.
    fn ensure_ticket_log(&mut self, cx: &mut Context<Self>) {
        let work = &mut self.pages.board;
        let Some(Detail::Ticket(id)) = work.trail.last().map(|v| &v.item) else {
            work.log = None;
            return;
        };
        let Some(ticket) = work
            .data
            .as_ref()
            .and_then(|data| data.tickets.iter().find(|t| &t.id == id))
        else {
            work.log = None;
            return;
        };
        if work.edit.is_some() {
            return;
        }
        // A queued and a running entry can fold into one row. Read enough to
        // fill the page and to know whether there is more.
        let wanted = 2 * (work.log_count.max(PAGE) as u64 + 1);
        let entries = ticket.entries;
        let from = entries.saturating_sub(wanted);
        if work
            .log
            .as_ref()
            .is_none_or(|log| log.ticket != *id || log.entries > entries)
        {
            // Changing tickets drops the old read and its error together.
            work.log = Some(LoadedLog {
                ticket: id.clone(),
                entries: from,
                from,
                ..Default::default()
            });
        }
        let log = work.log.as_mut().unwrap();
        if log.read.is_some() || log.error.is_some() {
            return;
        }
        // Saved entries never change. Fetch the missing end first, then the
        // older prefix if a request for more arrived during the same read.
        let (start, end) = if log.entries < entries {
            (log.entries.max(from), entries)
        } else {
            (from, log.from)
        };
        if start >= end {
            return;
        }
        let db = self.store.clone();
        let ticket = id.clone();
        let read = cx.background_executor().spawn(async move {
            let rows = with_reader(&db, |db| db.ticket_log(&ticket, start, end))?;
            if rows.len() as u64 != end - start {
                return Err("Some entries are missing.".to_owned());
            }
            let notes = rows
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    if entry.session.is_some() {
                        return None;
                    }
                    crate::markdown::Note::prepare(&entry.text).map(|note| (start + i as u64, note))
                })
                .collect::<Vec<_>>();
            Ok((rows, notes))
        });
        log.read = Some(cx.spawn(async move |shell, cx| {
            let result = read.await;
            let _ = shell.update(cx, |shell, cx| {
                let Some(log) = &mut shell.pages.board.log else {
                    return;
                };
                log.read = None;
                match result {
                    Ok((mut rows, notes)) if end == log.from => {
                        rows.append(&mut log.log);
                        log.log = rows;
                        log.from = start;
                        log.notes.extend(notes);
                    }
                    Ok((rows, notes)) => {
                        // Keep only the requested window, even if a burst of
                        // updates overtook our entire previous page.
                        let drop = from.saturating_sub(log.from) as usize;
                        log.log.drain(..drop.min(log.log.len()));
                        log.from = from.max(log.from);
                        log.notes.retain(|&index, _| index >= log.from);
                        log.notes.extend(notes);
                        log.log.extend(rows);
                        log.entries = end;
                    }
                    Err(error) => log.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    /// Coalesce a burst of Bot reports into at most one in-flight SQLite read
    /// and a final refresh. Never publish an older view over a local edit.
    pub(crate) fn refresh_board(&mut self, cx: &mut Context<Self>) {
        let work = &mut self.pages.board;
        if !work.visible {
            return;
        }
        if work.read.is_some() || work.saving {
            work.dirty = true;
            return;
        }
        work.dirty = false;
        #[cfg(test)]
        {
            work.reads += 1;
        }
        let db = self.store.clone();
        let primary = work.sessions_visible.then(|| {
            self.app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .into_iter()
                .flat_map(|r| &r.bots)
                .filter_map(|b| b.session_id)
                .filter(|id| self.directory.get(*id).is_none())
                .collect()
        });
        let read = cx.background_executor().spawn(async move {
            with_reader(&db, |reader| {
                let chats = primary.map(|ids| sessions::Chats::read(reader, ids));
                Ok((reader.work_board(), chats))
            })
        });
        work.read = Some(cx.spawn(async move |shell, cx| {
            let result = read.await;
            let _ = shell.update(cx, |shell, cx| {
                let work = &mut shell.pages.board;
                work.read = None;
                if !work.visible || work.saving {
                    return;
                }
                let board = result.and_then(|(data, chats)| {
                    if work.sessions_visible && chats.is_some() {
                        work.sessions.chats = chats;
                    }
                    data
                });
                match board {
                    Ok(data) => {
                        work.data = Some(data);
                        work.read_error = None;
                    }
                    Err(error) => work.read_error = Some(error),
                }
                // A busy team can publish continuously. Show this snapshot
                // while the single follow-up read catches up.
                if work.dirty {
                    shell.refresh_board(cx);
                }
                cx.notify();
            });
        }));
    }

    fn save_work(&mut self, action: &'static str, input: Value, cx: &mut Context<Self>) {
        let work = &mut self.pages.board;
        if work.saving || work.read_error.is_some() {
            return;
        }
        work.saving = true;
        work.read = None;
        work.error = None;
        if let Some(draft) = &work.edit {
            draft.set_busy(true, cx);
        }
        cx.notify();
        let roster = self.app_core.read(cx).bot_roster.clone();
        let write = roster.update(cx, |roster, cx| roster.edit_board(action, input, cx));
        // Closing a tab is not a request to abort a committed write. Inform
        // every window, even if the original window has since disappeared.
        cx.spawn(async move |shell, cx| {
            let result = write
                .recv()
                .await
                .unwrap_or_else(|_| Err("Couldn’t confirm this change.".into()));
            let saved = result.is_ok();
            let _ = shell.update(cx, |shell, cx| {
                let work = &mut shell.pages.board;
                work.saving = false;
                match result {
                    Ok((data, id)) => {
                        if work.visible {
                            work.data = Some(data);
                        }
                        // A quick Mark done updates the data in place. It must
                        // never reopen a ticket the person already left.
                        if work.edit.is_some() {
                            let detail = if action.starts_with("epics.") {
                                Detail::Epic(id)
                            } else {
                                Detail::Ticket(id)
                            };
                            work.finish_edit(Some(detail));
                        }
                    }
                    Err(error) => {
                        work.error = Some(error);
                        if let Some(draft) = &work.edit {
                            draft.set_busy(false, cx);
                        }
                        shell.refresh_board(cx);
                    }
                }
                cx.notify();
            });
            if saved {
                cx.update(|cx| roster.update(cx, |_, cx| cx.emit(crate::bots::WorkChanged)));
            }
        })
        .detach();
    }

    /// Withdraw a session that has not started. Its Bot is told.
    fn cancel_queued_session(&mut self, session: i64, cx: &mut Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.clone();
        let saved = roster.update(cx, |roster, cx| roster.cancel_queued_session(session, cx));
        cx.spawn(async move |shell, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("Couldn’t confirm this change.".into()));
            let ok = result.is_ok();
            let _ = shell.update(cx, |shell, cx| {
                shell.pages.board.error = result.err();
                shell.refresh_board(cx);
                cx.notify();
            });
            if ok {
                cx.update(|cx| roster.update(cx, |_, cx| cx.emit(crate::bots::WorkChanged)));
            }
        })
        .detach();
    }

    pub(super) fn on_work_page(&self, page: AppPane) -> bool {
        self.workspace
            .active
            .and_then(|id| self.workspace.app_panes.get(&id))
            == Some(&page)
    }

    fn open_work_page(&mut self, page: AppPane, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_task_panel(cx);
        self.remember_title_tab_file_focus();
        self.remember_active_title_tab();
        self.quick_open = None;
        if let Some(id) = self.workspace.app_pane(page) {
            self.open_app_pane(id, window, cx);
        }
    }

    pub(super) fn show_board(
        &mut self,
        bot: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = &mut self.pages.board;
        if work.edit.is_none() && !work.saving {
            // An owner filter needs a task view. Visiting a Bot's work
            // should not replace an explicit preference for the epic index.
            let view = if bot.is_some() && work.preferred == View::Epics {
                View::List
            } else {
                work.preferred
            };
            work.select(view);
            work.filters.clear(cx);
            work.filters.owner = bot;
        }
        self.open_work_page(AppPane::Board, window, cx);
    }

    pub(super) fn show_work_ticket(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let board = &mut self.pages.board;
        if board.edit.is_some() {
            // Keep the unfinished fields and any validation error in place.
            board.after_edit = Some(id);
            board.scroll.set_offset(Default::default());
        } else {
            board.visit(Detail::Ticket(id));
        }
        self.open_work_page(AppPane::Board, window, cx);
    }

    fn work_session(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_session(id, None, cx) {
            self.error = Some("This session is no longer available.".into());
            cx.notify();
        } else if !self.show_notice_target(Target(id), window, cx) {
            // Another window can publish a ticket before this window sees
            // its session header. Resolve the exact saved conversation.
            self.open_search_session(id, None, window, cx);
        }
    }

    fn work_bot<'a>(&'a self, id: &str, cx: &'a App) -> Option<&'a vorkspace_core::bot::Bot> {
        self.app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()?
            .get(id)
    }

    fn work_actor(&self, id: &str, cx: &App) -> String {
        match id {
            "user" => "You".into(),
            "system" => "Vorkspace".into(),
            _ => self
                .work_bot(id, cx)
                .map(|b| b.label())
                .unwrap_or_else(|| "Former Bot".into()),
        }
    }

    fn work_width(&self, id: i64) -> f32 {
        let full = self.pane_available_width();
        self.workspace
            .active_tab()
            .and_then(|tab| {
                let layout = self.workspace.layout(tab);
                let width = full.max(layout.width_for_minimum(MIN_CHAT_WIDTH.min(full)));
                layout
                    .leaves()
                    .into_iter()
                    .find(|p| p.id == id)
                    .map(|p| p.rect.w * width)
            })
            .unwrap_or(full)
    }

    pub(super) fn board_page(&mut self, id: i64, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_work_search(false, cx);
        self.ensure_ticket_log(cx);
        let width = self.work_width(id);
        let work = &self.pages.board;
        // A short loading frame clamps a tracked offset to zero. Leave the
        // real handle untouched until the restored page can fit its content.
        if work.edit.is_none()
            && work.read_error.is_none()
            && work.scroll.offset().y != px(0.)
            && (work.data.is_none()
                || work
                    .log
                    .as_ref()
                    .is_some_and(|log| log.log.is_empty() && log.read.is_some()))
        {
            return surface("work-board", "Tasks", width, &ScrollHandle::new())
                .child(page_frame(width).child(quiet("Loading tasks…")))
                .into_any_element();
        }
        let mut page = column(18.);
        if let Some(error) = &work.read_error {
            page = page.child(self.read_failure("tasks", error, cx));
        }
        if let Some(error) = &work.error {
            page = page.child(message(error.clone()).debug_selector(|| "work-error".into()));
        }
        let body = match (&work.data, &work.edit, work.path().next_back()) {
            (_, Some(draft), _) => self.work_editor(draft, cx),
            (None, _, _) if work.read_error.is_none() => quiet("Loading tasks…"),
            (None, _, _) => div(),
            (Some(data), _, Some(detail)) => self.work_details(data, detail, width, cx),
            (Some(data), _, None) => self.work_overview(data, width, cx),
        };
        surface("work-board", "Tasks", width, &work.scroll)
            .child(page_frame(width).child(page.child(body)))
            .into_any_element()
    }

    fn read_failure(&self, subject: &str, error: &str, cx: &Context<Self>) -> Div {
        column(8.)
            .child(message(format!("Couldn’t refresh {subject}. {error}")))
            .child(
                secondary_button("board-retry", "Try again", false, false)
                    .debug_selector(|| "board-retry".into())
                    .child("Try again")
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_board(cx))),
            )
    }
}

use super::page::{page_frame, quiet, surface};

fn column(gap: f32) -> Div {
    div().w_full().min_w_0().flex().flex_col().gap(px(gap))
}

fn row() -> Div {
    div().w_full().min_w_0().flex().items_center().gap_2()
}

fn title(label: impl Into<SharedString>) -> Div {
    super::page::heading(label).flex_1()
}

fn heading(label: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

fn message(error: String) -> Div {
    div().text_color(danger()).text_size(px(13.)).child(error)
}

fn section(label: impl Into<SharedString>) -> Div {
    column(9.)
        .border_t_1()
        .border_color(content(0.09))
        .pt_4()
        .child(heading(label))
}

fn list_row(d: Div) -> Div {
    d.w_full()
        .min_w_0()
        .py_2()
        .px_2()
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.bg(fluid::hover(0.06)))
}

fn status_color(status: Status) -> Hsla {
    match status {
        Status::Todo | Status::Cancelled => content(0.55),
        Status::InProgress | Status::InReview => accent_color(),
        Status::NeedsInput => warning(),
        Status::Blocked => danger(),
        Status::Done => success(),
    }
}

fn status_mark(status: Status) -> Div {
    let color = status_color(status);
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_size(px(12.))
        .text_color(color)
        .child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(color))
        .child(status.label())
}

fn chip(id: String, label: impl Into<SharedString>, selected: bool) -> Div {
    let label = label.into();
    button(SharedString::from(id.clone()), label.clone(), true)
        .debug_selector(move || id.clone())
        .aria_selected(selected)
        .max_w_full()
        .min_w_0()
        .rounded(px(radius::CONTROL))
        .px_2()
        .py_1()
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(content(if selected { 1. } else { 0.66 }))
        .when(selected, |d| d.bg(content(0.1)))
        .hover(|s| s.bg(fluid::hover(0.08)).text_color(content(1.)))
        .child(div().min_w_0().truncate().child(label))
}
