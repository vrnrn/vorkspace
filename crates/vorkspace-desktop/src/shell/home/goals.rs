//! A team goal is a local review with named participants. One ordinary
//! conversation owns each turn. The Home page can only prepare an assignment
//! or launch the exact preview the user just chose.
use super::*;
use crate::conversation::turn_driver;
use vorkspace_core::{
    bot::Bot,
    store::{
        BotGoal, BotGoalDispatch, BotGoalDraft, BotGoalMember, BotGoalMemberStatus, BotGoalState,
        BotGoalView, BotWorkDelivery, BotWorkEvidence, Store,
    },
};

mod actions;
mod editor;
#[cfg(test)]
mod tests;
mod view;

const PER_PAGE: usize = 3;
const EXCERPT: usize = 600;
const REPORT: usize = 2000;

#[derive(Default)]
pub(super) struct Goals {
    editor: Option<editor::Editor>,
    rows: Vec<BotGoalView>,
    selected: Option<String>,
    evidence: Vec<(String, BotWorkEvidence)>,
    share: Vec<String>,
    // A group previews one identical message for the listed workers.
    // The lead always has a separate, single-recipient preview.
    preview: Option<Vec<Review>>,
    preview_focus: Option<FocusHandle>,
    confirm_end: bool,
    open_count: usize,
    before: Vec<String>,
    older: Option<String>,
    busy: bool,
    error: Option<String>,
    read_error: Option<String>,
    read: Option<vorkui::Task<()>>,
    generation: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct Review {
    id: String,
    project: String,
    assigned: String,
    bot: String,
    excerpts: Vec<(String, usize)>,
    dispatch: BotGoalDispatch,
}

impl Goals {
    fn selected(&self) -> Option<&BotGoalView> {
        let selected = self.selected.as_ref()?;
        self.rows.iter().find(|v| &v.goal.id == selected)
    }

    fn select(&mut self, id: Option<String>) {
        self.selected = id;
        self.error = None;
        self.confirm_end = false;
        self.preview = None;
        self.evidence.clear();
        self.share.clear();
    }

    fn reset_read(&mut self) {
        self.read = None;
        self.rows.clear();
        self.older = None;
        self.open_count = 0;
        self.evidence.clear();
        self.share.clear();
        self.preview = None;
        self.confirm_end = false;
        self.read_error = None;
    }

    /// Offer a shortcut only before the person has chosen a subset. The
    /// lead's normal preview and source checks still guard the actual send.
    fn can_preview_all(&self, view: &BotGoalView) -> bool {
        self.selected.as_deref() == Some(view.goal.id.as_str())
            && self.preview.is_none()
            && self.share.is_empty()
            && !self.confirm_end
            && view.available
            && view.goal.state == BotGoalState::Open
            && view.goal.approved.is_empty()
            && view.goal.workers.len() > 1
            && view
                .goal
                .workers
                .iter()
                .all(|m| self.result(&m.bot_id).is_some())
            && view.members.iter().any(|m| {
                m.bot_id == view.goal.lead.bot_id && m.delivery == BotWorkDelivery::Pending
            })
    }

    fn result(&self, bot: &str) -> Option<&BotWorkEvidence> {
        self.evidence
            .iter()
            .find(|(id, _)| id == bot)
            .map(|(_, result)| result)
    }
}

impl Shell {
    fn home_bot<'a>(&'a self, id: &str, cx: &'a App) -> Option<&'a Bot> {
        self.app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()?
            .get(id)
    }

    pub(in crate::shell) fn goal_chat_finished(&mut self, session: i64, cx: &mut Context<Self>) {
        if self
            .pages
            .home
            .goals
            .rows
            .iter()
            .any(|v| members(&v.goal).any(|m| m.session == session))
        {
            self.refresh_home_goals(false, cx);
        }
    }

    pub(in crate::shell) fn refresh_home_goals(&mut self, clear: bool, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.goals;
        state.generation = state.generation.wrapping_add(1);
        if clear {
            state.reset_read();
        }
        if !self.pages.home.work.visible {
            return;
        }
        let generation = state.generation;
        let store = self.store.clone();
        let selected = state.selected.clone();
        let before = state.before.last().cloned();
        let db = store.clone();
        let load = cx.background_executor().spawn(async move {
            Store::read_bot_goals(
                &db,
                PER_PAGE,
                before.as_deref(),
                selected.as_deref(),
                REPORT,
                EXCERPT,
            )
        });
        state.read = Some(cx.spawn(async move |this, cx| {
            let page = load.await;
            let _ = this.update(cx, |shell, cx| {
                let state = &mut shell.pages.home.goals;
                if generation != state.generation
                    || !shell.pages.home.work.visible
                    || !Arc::ptr_eq(&store, &shell.store)
                {
                    return;
                }
                state.read = None;
                match page {
                    Ok(page) => {
                        state.read_error = None;
                        state.rows = page.rows;
                        state.open_count = page.open_count;
                        state.older = page.before;
                        state.evidence = page.evidence;
                        if state.selected.is_some() && state.selected().is_none() {
                            state.select(None);
                            state.error = Some("That team goal is no longer available.".into());
                        }
                        if state
                            .selected()
                            .is_none_or(|v| !v.available || v.goal.state != BotGoalState::Open)
                        {
                            state.preview = None;
                            state.confirm_end = false;
                            state.share.clear();
                        }
                        state
                            .share
                            .retain(|id| state.evidence.iter().any(|(worker, _)| worker == id));
                    }
                    Err(message) => {
                        state.reset_read();
                        state.read_error = Some(message);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn step_goals(&mut self, older: bool, cx: &mut Context<Self>) {
        let state = &mut self.pages.home.goals;
        if state.busy || state.selected.is_some() || state.editor.is_some() {
            return;
        }
        if older {
            let Some(cursor) = state.older.take() else {
                return;
            };
            state.before.push(cursor);
        } else if state.before.pop().is_none() {
            return;
        }
        state.select(None);
        self.refresh_home_goals(true, cx);
        cx.notify();
    }

    fn select_goal(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.pages.home.goals.busy {
            return;
        }
        self.set_home_activity(true, cx);
        self.pages.home.goals.select(id);
        self.refresh_home_goals(false, cx);
        cx.notify();
    }
}

fn members(goal: &BotGoal) -> impl Iterator<Item = &BotGoalMember> {
    goal.workers.iter().chain(std::iter::once(&goal.lead))
}
