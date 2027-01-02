//! Bot workspaces: one runtime per identity, shared by the rail, tabs,
//! overview and settings.
pub(crate) use crate::avatar;
use vorkspace_ui::radius;
mod attachments;
pub(crate) mod cards;
mod chief;
mod creation;
mod decisions;
mod document_pane;
mod files;
mod habit_panel;
mod habit_settings;
#[cfg(test)]
mod header_tests;
mod host;
pub(crate) mod host_api;
mod memory_ui;
mod notifications;
mod panel_stack;
mod panels;
mod peers;
mod rail;
mod reattach;
mod roster;
pub(crate) use roster::{PreparedRoster, ReportRetry, SharedRoster, initial_access};
mod scheduler;
mod search;
mod tasks;
mod teams;
pub(crate) use tasks::LiveTask;
#[cfg(test)]
mod tests;

#[cfg(test)]
fn test_document(
    store: &Database,
    owner: &str,
    id: &str,
    kind: &str,
    body: &str,
) -> BotDocumentSource {
    use serde_json::json;
    let db = locked(store).unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let session = match roster.get(owner).and_then(|bot| bot.session_id) {
        Some(id) => id,
        None => {
            let id = db.create("codex", "/test").unwrap().id;
            roster.bots.push(Bot {
                id: owner.into(),
                session_id: Some(id),
                ..Bot::default()
            });
            roster.save(&db).unwrap();
            id
        }
    };
    let request = bot::new_id();
    let input = json!({"id":id,"kind":kind,"title":id,"body":body});
    db.admit_app_command(session, &request, "artifacts.write", &input)
        .unwrap();
    let (_, doc, _) = db
        .publish_bot_output(owner, session, &request, "artifacts.write", &input)
        .unwrap();
    BotDocumentSource {
        bot: owner.into(),
        document: doc.unwrap(),
        store: store.clone(),
    }
}

use crate::{
    conversation::{Conversation, SessionChanged},
    input::{self, Input},
    popover::{Anchor, AnchorSlot, Menu, MenuEvent, menu_popover, popover},
};
pub(crate) use document_pane::BotDocumentPane;
use panels::{OpenPicker, Route, SettingsSection};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use vorkspace_core::{
    agent::{AccessMode, Settings},
    bot::{
        self, Bot, Roster,
        files::AgentFiles,
        habits::{self, Habit},
    },
    provider::Kind,
    store::{Database, Session, locked},
};
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, MouseButton, Role, SharedString,
    Subscription, WeakEntity, Window, div, prelude::*, px, rgb,
};
pub(crate) enum Changed {
    Display,
    Conversation(i64),
}
pub(crate) enum DashboardChanged {
    Home,
    Usage,
}
impl EventEmitter<DashboardChanged> for SharedRoster {}
pub(crate) struct WorkChanged;
impl EventEmitter<WorkChanged> for SharedRoster {}

/// A queue control changed. The board and usage history are still current.
pub(crate) struct ExecutionChanged;
impl EventEmitter<ExecutionChanged> for SharedRoster {}

/// A roster commit changed persisted task or session data. This event
/// updates the open views without asking the scheduler to admit more work.
pub(crate) struct BoardChanged;
impl EventEmitter<BoardChanged> for SharedRoster {}

pub(crate) struct DocumentSaved {
    pub bot: String,
    pub id: String,
}
impl EventEmitter<DocumentSaved> for SharedRoster {}

pub(crate) struct TabOpened(pub String);
/// A minute passed under the running sessions in the sidebar.
pub(crate) struct RailTicked;
/// A team was folded or unfolded in the sidebar.
pub(crate) struct TeamsFolded;
/// The Bot's face shows or hides the workspace's task panel.
pub(crate) struct TaskPanelToggled;
#[derive(Clone, Debug)]
pub(crate) struct OpenWorkspacePane {
    pub(crate) bot: String,
    pub(crate) document: String,
}
#[derive(Clone)]
pub(crate) struct BotDocumentSource {
    pub store: Database,
    pub bot: String,
    pub document: bot::Document,
}
pub(crate) use crate::conversation::BotConversations;
pub(crate) use notifications::{NotificationChanged, NotificationFinished};

pub(crate) struct Bots {
    pub(crate) conversation_views: BotConversations,
    parent_window: Option<vorkui::AnyWindowHandle>,
    owner: std::rc::Rc<dyn host_api::BotsHost>,
    store: Database,
    root: PathBuf,
    prefs: vorkspace_ui::preferences::Preferences,
    pub(crate) roster: Roster,
    pub(crate) roster_loaded: bool,
    shared_roster: Entity<SharedRoster>,
    roster_revision: u64,
    pending_roster_writes: usize,
    pub(crate) active: Option<String>,
    /// The first team's lead. The other teams name theirs in the roster.
    main_bot: Option<String>,
    chats: attachments::Chats,
    pending_jump: Option<(i64, usize, String)>,
    visible_panes: HashSet<String>,
    visible_session_views: HashSet<vorkui::EntityId>,
    observations: Vec<Subscription>,
    _bridge_task: vorkui::Task<()>,
    scheduler: scheduler::Scheduler,
    loading_chats: HashSet<String>,
    awaiting_creation: HashSet<String>,
    pub(crate) error: Option<String>,
    notice_region: AnchorSlot,
    habit_panel: Entity<habit_panel::HabitPanel>,
    route: Option<Route>,
    settings: Option<SettingsSection>,
    creation: Option<creation::Creation>,
    settings_focus: vorkui::FocusHandle,
    fields: HashMap<String, Entity<Input>>,
    memory: memory_ui::MemorySettings,
    field_blurs: HashSet<vorkui::EntityId>,
    file_versions: HashMap<String, (String, String)>,
    saving_files: HashSet<String>,
    file_load_revision: u64,
    files: Option<AgentFiles>,
    habits: Vec<Habit>,
    habit_ui: habit_settings::HabitUi,
    picker: Option<OpenPicker>,
    settings_anchor: AnchorSlot,
    model_anchor: AnchorSlot,
    access_anchor: AnchorSlot,
    menu: Option<(String, Entity<Menu>, Vec<Subscription>)>,
    team_window: Option<Entity<teams::TeamWindow>>,
    /// Teams whose Bots the sidebar hides, by `teams::key`.
    folded: HashSet<String>,
    menu_anchor: Anchor,
    rail: rail::Rail,
    failed_reports: HashSet<String>,
    report_reloads: HashSet<String>,
    delivering_results: HashSet<String>,
    // Keep an uncertain submission from blocking unrelated replies. The
    // existing submission log is authoritative again on the next launch.
    unconfirmed_deliveries: HashSet<String>,
}
impl EventEmitter<Changed> for Bots {}
impl EventEmitter<TabOpened> for Bots {}
impl EventEmitter<TaskPanelToggled> for Bots {}
impl EventEmitter<OpenWorkspacePane> for Bots {}
impl EventEmitter<RailTicked> for Bots {}
impl EventEmitter<TeamsFolded> for Bots {}
impl Bots {
    pub(crate) fn presentation_bot(&self, id: &str) -> Option<Bot> {
        self.roster.get(id).cloned()
    }
    pub(crate) fn conversation_for_session(
        &self,
        id: i64,
        cx: &App,
    ) -> Option<Entity<Conversation>> {
        self.notification_entity(id, cx)
    }
    pub(crate) fn bind_window(&mut self, window: &Window) {
        self.parent_window = Some(window.window_handle());
    }
    pub(crate) fn open_document_workspace_pane(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bot) = self.current() else {
            return;
        };
        if !self
            .documents(&bot.id, cx)
            .iter()
            .any(|document| document.id == id)
        {
            return;
        }
        let bot = bot.id.clone();
        cx.emit(OpenWorkspacePane {
            bot,
            document: id.to_owned(),
        });
        cx.notify();
    }

    pub(crate) fn documents<'a>(&self, bot: &str, cx: &'a App) -> &'a [bot::Document] {
        self.shared_roster
            .read(cx)
            .catalog
            .documents
            .get(bot)
            .map_or(&[], Vec::as_slice)
    }
    pub(crate) fn document_for_pane(
        &self,
        bot: &str,
        id: &str,
        cx: &App,
    ) -> Option<BotDocumentSource> {
        self.roster.get(bot)?;
        let document = self.documents(bot, cx).iter().find(|doc| doc.id == id)?;
        Some(BotDocumentSource {
            bot: bot.into(),
            document: document.clone(),
            store: self.store.clone(),
        })
    }
    pub(crate) fn new(
        shared_roster: Entity<SharedRoster>,
        owner: std::rc::Rc<dyn host_api::BotsHost>,
        prefs: vorkspace_ui::preferences::Preferences,
        active: Option<String>,
        main_bot: Option<String>,
        notice_region: AnchorSlot,
        cx: &mut Context<Self>,
    ) -> Self {
        let shared = shared_roster.read(cx);
        let store = shared.store.clone();
        let root = shared.root.clone();
        let roster_revision = shared.revision;
        let (roster, roster_error) = match &shared.snapshot {
            Ok(roster) => (roster.fork(), None),
            Err(error) => (Roster::default(), Some(error.clone())),
        };
        let roster_subscription =
            cx.observe(&shared_roster, |this, _, cx| this.sync_shared_roster(cx));
        let document_subscription =
            cx.subscribe(&shared_roster, |this, _, event: &DocumentSaved, cx| {
                if this.active.as_ref() == Some(&event.bot)
                    || this.visible_panes.contains(&event.bot)
                {
                    if let Some(chat) = this.chats.get(&event.bot) {
                        let transcript = chat.read(cx).transcript.entity_id();
                        App::notify(cx, transcript);
                    }
                    cx.notify();
                }
            });
        cx.subscribe(&shared_roster, |this, _, _: &WorkChanged, cx| {
            this.drain_work_queue(cx);
            this.deliver_cancelled(cx);
        })
        .detach();
        cx.subscribe(&shared_roster, |this, _, _: &ExecutionChanged, cx| {
            this.drain_work_queue(cx);
        })
        .detach();
        let task_subscription =
            cx.subscribe(&shared_roster, |this, _, event: &tasks::TaskMoved, cx| {
                this.notify_task_cards(&event.0, cx);
            });
        let (send, calls) = async_channel::bounded(32);
        crate::conversation::turn_driver::set_bot_sender(send, cx);
        let bridge_task = cx.spawn(async move |this, cx| {
            while let Ok(call) = calls.recv().await {
                if this
                    .update_in(cx, |this, window, cx| this.app_call(call, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let manager = cx.entity();
        let habit_panel = cx.new_entity(|cx| habit_panel::HabitPanel::new(manager, cx));
        let mut this = Self {
            parent_window: None,
            owner,
            store,
            root,
            prefs,
            roster,
            roster_loaded: roster_error.is_none(),
            shared_roster,
            roster_revision,
            pending_roster_writes: 0,
            active: None,
            main_bot,
            chats: attachments::Chats::default(),
            pending_jump: None,
            visible_panes: HashSet::new(),
            visible_session_views: HashSet::new(),
            observations: vec![
                roster_subscription,
                document_subscription,
                task_subscription,
            ],
            _bridge_task: bridge_task,
            scheduler: scheduler::Scheduler::default(),
            loading_chats: HashSet::new(),
            awaiting_creation: HashSet::new(),
            error: roster_error,
            notice_region,
            habit_panel,
            conversation_views: Default::default(),
            route: None,
            settings: None,
            creation: None,
            settings_focus: cx.focus_handle(),
            fields: HashMap::new(),
            memory: memory_ui::MemorySettings::default(),
            field_blurs: HashSet::new(),
            file_versions: HashMap::new(),
            saving_files: HashSet::new(),
            file_load_revision: 0,
            files: None,
            habits: Vec::new(),
            habit_ui: habit_settings::HabitUi::default(),
            picker: None,
            settings_anchor: AnchorSlot::default(),
            model_anchor: AnchorSlot::default(),
            access_anchor: AnchorSlot::default(),
            menu: None,
            team_window: None,
            folded: HashSet::new(),
            menu_anchor: Anchor::Point(vorkui::Point::default()),
            rail: rail::Rail::default(),
            failed_reports: HashSet::new(),
            report_reloads: HashSet::new(),
            delivering_results: HashSet::new(),
            unconfirmed_deliveries: HashSet::new(),
        };
        this.restore_active(cx);
        this.scheduler.arm(!this.roster.bots.is_empty(), cx);
        if let Some(id) = active.filter(|id| this.roster.get(id).is_some()) {
            this.active = Some(id.clone());
            this.ensure_chat(&id, cx);
            this.reload_files(&id, cx);
        }
        this.open_report_chats(cx);
        this.restore_unread_habit_chats(cx);
        this.recover_work(cx);
        this
    }

    /// Settle what ended without this app, then start what is still queued.
    fn recover_work(&mut self, cx: &mut Context<Self>) {
        self.recover_tasks(cx);
        self.drain_work_queue(cx);
        self.recover_peer_answers(cx);
    }

    pub(crate) fn runner_recovered(&mut self, cx: &mut Context<Self>) {
        self.restore_active(cx);
        self.recheck_habits(cx);
        self.recover_work(cx);
    }
    pub(crate) fn is_bot_session(&self, id: i64) -> bool {
        self.roster
            .internal_session_ids()
            .any(|session| session == id)
    }
    pub(crate) fn protected_app_target(&self, id: i64) -> bool {
        // Sidebar visibility is a display choice. Only internal identities
        // (and their active owners) are protected from ordinary app controls.
        self.is_bot_session(id) || self.scheduler.running.contains_key(&id)
    }
    pub(crate) fn app_project_allowed(&self, caller: i64, project: &str, cx: &App) -> bool {
        self.operator_bot(caller, cx)
            .is_some_and(|bot| bot.works_on(project))
    }
    pub(crate) fn set_preferences(
        &mut self,
        prefs: vorkspace_ui::preferences::Preferences,
        cx: &mut Context<Self>,
    ) {
        for chat in self.chats.values() {
            chat.update(cx, |chat, cx| chat.apply_preferences(&prefs, cx));
        }
        self.prefs = prefs;
        cx.notify();
    }
    pub(crate) fn current(&self) -> Option<&Bot> {
        self.active.as_deref().and_then(|id| self.roster.get(id))
    }
    pub(crate) fn chat(&self) -> Option<Entity<Conversation>> {
        self.active
            .as_ref()
            .and_then(|id| self.chats.get(id))
            .cloned()
    }
    /// The chat in front is still being prepared.
    pub(crate) fn loading_chat(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|id| self.loading_chats.contains(id))
    }
    /// Look up the conversation shown in a pane without opening a new chat.
    pub(crate) fn pane_chat(&self, bot: &str) -> Option<&Entity<Conversation>> {
        if self.active.as_deref() == Some(bot) && self.settings.is_some() {
            return None;
        }
        self.chats.get(bot)
    }
    /// Open a Bot's chat in the background for an application action.
    pub(crate) fn chat_for_action(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        self.ensure_chat(id, cx);
        self.chats.get(id).cloned()
    }

    pub(crate) fn set_visible_panes(
        &mut self,
        visible: HashSet<String>,
        visible_chats: HashSet<vorkui::EntityId>,
        cx: &mut Context<Self>,
    ) -> HashSet<vorkui::EntityId> {
        // Loading belongs to visibility transitions and explicit opens. Repainting
        // a failed load must never retry the same disk read every frame.
        let previous = std::mem::replace(&mut self.visible_panes, visible);
        for id in self
            .visible_panes
            .difference(&previous)
            .cloned()
            .collect::<Vec<_>>()
        {
            self.ensure_chat(&id, cx);
        }
        self.visible_session_views = visible_chats;
        self.chats
            .iter()
            .map(|(id, chat)| {
                self.apply_chat_visibility(id, chat, cx);
                chat.entity_id()
            })
            .collect()
    }

    fn chat_visible(&self, id: &str, chat: &Entity<Conversation>) -> bool {
        self.visible_panes.contains(id) || self.visible_session_views.contains(&chat.entity_id())
    }
    fn apply_chat_visibility(&self, id: &str, chat: &Entity<Conversation>, cx: &mut App) {
        let shown = self.chat_visible(id, chat);
        chat.update(cx, |view, cx| view.set_visible(shown, cx));
    }
    fn sync_peer_looks(&self, cx: &mut Context<Self>) {
        let looks = crate::transcript::peer_looks(&self.roster.bots);
        for view in self.chats.values() {
            let transcript = view.read(cx).transcript.clone();
            transcript.update(cx, |t, cx| t.set_peer_looks(&looks, cx));
        }
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.scheduler.arm(!self.roster.bots.is_empty(), cx);
        cx.emit(Changed::Display);
        cx.notify();
    }
    pub(crate) fn confirmed_missing(&self, id: &str, cx: &App) -> bool {
        let shared = self.shared_roster.read(cx);
        self.roster_loaded
            && !self.awaiting_creation.contains(id)
            && (self.roster.get(id).is_none() || shared.removed.contains_key(id))
            && shared
                .committed()
                .is_some_and(|roster| roster.get(id).is_none())
    }

    fn persist_roster(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.pending_roster_writes += 1;
        self.shared_roster
            .update(cx, |shared, cx| shared.save(self.roster.clone(), cx))
    }

    fn roster_write_finished(&mut self, cx: &mut Context<Self>) {
        self.pending_roster_writes -= 1;
        self.sync_shared_roster(cx);
    }

    pub(crate) fn refresh_external_changes(&mut self, cx: &mut Context<Self>) {
        let loaded = self
            .chats
            .values()
            .filter_map(|view| view.read(cx).loaded_bot_history())
            .collect();
        let checked = self
            .shared_roster
            .update(cx, |shared, cx| shared.check_external_changes(loaded, cx));
        // The schedule should see the latest Bot list. Checking sooner also
        // mistakes the catalog read for an unfinished write and defers it.
        cx.spawn(async move |this, cx| {
            let Ok(result) = checked.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(stale) => {
                        for session in stale {
                            if let Some(bot) = this.roster.of_session(session) {
                                let id = bot.id.clone();
                                this.refresh_report_chat(&id, cx);
                            }
                        }
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
                this.recheck_habits(cx);
            });
        })
        .detach();
    }

    fn sync_shared_roster(&mut self, cx: &mut Context<Self>) {
        let shared = self.shared_roster.read(cx);
        if self.roster_revision == shared.revision {
            return;
        }
        let Ok(committed) = &shared.snapshot else {
            return;
        };
        let deleted: HashSet<_> = self
            .chats
            .keys()
            .chain(self.scheduler.running.values().map(|run| &run.bot))
            .chain(self.roster.bots.iter().map(|bot| &bot.id))
            .filter(|id| shared.removed.contains_key(*id))
            .cloned()
            .collect();
        let replaced = self
            .chats
            .iter()
            .filter(|(id, view)| {
                committed
                    .get(id)
                    .is_some_and(|bot| bot.session_id != Some(view.read(cx).summary.id))
            })
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in replaced {
            self.stop_chat(&id, cx);
        }
        for id in deleted {
            self.rail.bounds.remove(&id);
            self.stop_deleted_bot(&id, cx);
        }
        // A queued snapshot still needs its original editor's save baseline.
        // Revoking a view is independent of whether its editor can rebase.
        if self.pending_roster_writes > 0 {
            return;
        }
        let shared = self.shared_roster.read(cx);
        let committed = shared.committed().expect("published Bot roster");
        // Deletion is an explicit committed operation on the latest Bot. A
        // failed save from a former owner cannot keep a deleted local editor.
        self.roster
            .bots
            .retain(|bot| !shared.removed.contains_key(&bot.id));
        let folders_changed =
            committed.filesystem != self.roster.filesystem || committed.teams != self.roster.teams;
        let changed = match self.roster.rebase_onto(committed) {
            Ok(changed) => changed,
            Err(error) => {
                self.error = Some(error);
                cx.emit(Changed::Display);
                cx.notify();
                return;
            }
        };
        let deletion_published = shared
            .removed
            .values()
            .any(|&revision| revision > self.roster_revision);
        self.roster_revision = shared.revision;
        self.roster_loaded = true;
        if folders_changed {
            if let Some(draft) = &mut self.creation {
                let team = draft.bot.team.as_deref();
                draft.bot.projects = self.roster.folders(team).to_vec();
            }
            for id in self.chats.keys().cloned().collect::<Vec<_>>() {
                self.configure_chat(&id, cx);
            }
        }
        if changed || deletion_published {
            self.sync_peer_looks(cx);
            if let Some(id) = self.active.clone() {
                if self.roster.get(&id).is_some() {
                    self.ensure_chat(&id, cx);
                    self.configure_chat(&id, cx);
                } else {
                    self.close(cx);
                }
            }
            self.changed(cx);
        }
        if !self.shared_roster.read(cx).catalog.pending_cards.is_empty() {
            self.open_report_chats(cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.sync_peer_looks(cx);
        let recipients = self.awaiting_creation.iter().cloned().collect::<Vec<_>>();
        let saved = self.persist_roster(cx);
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("Bot roster write was interrupted".into()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                    Ok(()) => {
                        for id in recipients {
                            if this.awaiting_creation.remove(&id) {
                                this.ensure_chat(&id, cx);
                            }
                        }
                    }
                }
                this.roster_write_finished(cx);
                this.scheduler.arm(!this.roster.bots.is_empty(), cx);
            });
        })
        .detach();
        self.changed(cx);
    }
    fn ensure_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.awaiting_creation.contains(id)
            || self.chats.contains_key(id)
            || self.loading_chats.contains(id)
            || self.roster.get(id).is_none()
        {
            return;
        }
        self.load_bot_chat(id, None, cx);
    }

    fn load_bot_chat(&mut self, id: &str, ready: Option<peers::ChatReady>, cx: &mut Context<Self>) {
        self.loading_chats.insert(id.into());
        let id = id.to_owned();
        // Serialize backing-session preparation with roster changes.
        let prepared = self.shared_roster.update(cx, |shared, cx| {
            shared.prepare_chat(id.clone(), self.prefs.clone(), cx)
        });
        cx.spawn(async move |this, cx| {
            let result = prepared
                .recv()
                .await
                .unwrap_or_else(|_| Err("Bot conversation preparation was interrupted".into()));
            let _ = this.update(cx, |this, cx| {
                this.loading_chats.remove(&id);
                // Every way out of here ends the wait, even without a chat.
                this.changed(cx);
                let (summary, settings, warning) = match result {
                    Ok(value) => value,
                    Err(e) => {
                        this.error = Some(e.clone());
                        if let Some(ready) = ready {
                            let _ = ready.try_send(Err(e));
                        }
                        return;
                    }
                };
                let shared = this.shared_roster.read(cx);
                let saved = shared.committed().and_then(|roster| roster.get(&id));
                let current = saved.or_else(|| this.roster.get(&id));
                if shared.removed.contains_key(&id)
                    || current.is_none_or(|bot| bot.session_id != Some(summary.id))
                {
                    let refresh = this.active.as_deref() == Some(&id)
                        && saved.is_some_and(|bot| bot.session_id != Some(summary.id));
                    this.sync_shared_roster(cx);
                    if refresh
                        && this.pending_roster_writes == 0
                        && this
                            .roster
                            .get(&id)
                            .is_some_and(|bot| bot.session_id != Some(summary.id))
                    {
                        this.ensure_chat(&id, cx);
                    }
                    return;
                }
                if let Some(warning) = warning {
                    this.error = Some(warning);
                }
                let prepared_new_chat = settings.is_some();
                if !this.roster.hidden_sessions.contains(&summary.id) {
                    this.roster.hidden_sessions.push(summary.id);
                }
                let leads = this.leads(&id);
                let Some(bot) = this.roster.get_mut(&id) else {
                    return;
                };
                bot.session_id = Some(summary.id);
                bot.initial_configuration = None;
                let page_chat = this.active.as_deref() == Some(id.as_str()) || ready.is_some();
                let view = cx.new_entity(|cx| Conversation::new(summary, this.store.clone(), cx));
                this.conversation_views
                    .borrow_mut()
                    .insert(view.read(cx).summary.id, view.downgrade());
                let root = this.root.clone();
                view.update(cx, |view, cx| {
                    view.allow_storage_paging = page_chat;
                    if let Some(settings) = settings {
                        view.install_transfer(settings, cx);
                    }
                    view.configure_bot(bot, root, cx);
                    view.set_main_bot(leads);
                    view.load(cx);
                });
                this.attach_chat(id.clone(), view.clone(), cx);
                this.reveal_pending_jump(&view, cx);
                if let Some(ready) = ready {
                    let _ = ready.try_send(Ok(view));
                }
                this.sync_peer_looks(cx);
                if let Some(handle) = this.parent_window {
                    let owner = cx.weak_entity();
                    let id = id.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.active.as_deref() == Some(&id)
                                    && this.settings_focus.is_focused(window)
                                {
                                    this.focus_active(window, cx);
                                }
                            });
                        });
                    });
                }
                // prepare_chat already committed the backing identity and its configuration.
                this.publish_reports(&id, cx);
                if prepared_new_chat {
                    this.recheck_habits(cx);
                }
            });
        })
        .detach();
    }
    fn configure_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        if let (Some(bot), Some(view)) = (self.roster.get(id), self.chats.get(id)) {
            let root = self.root.clone();
            let leads = self.leads(id);
            view.update(cx, |view, cx| {
                view.configure_bot(bot, root, cx);
                view.set_main_bot(leads);
            });
        }
    }
    fn chat_changed(&mut self, id: &str, event: &SessionChanged, cx: &mut Context<Self>) {
        if matches!(event, SessionChanged::Draft) {
            return;
        }
        let Some(view) = self.chats.get(id).cloned() else {
            return;
        };
        if matches!(
            event,
            SessionChanged::Loaded | SessionChanged::Attention | SessionChanged::Settled
        ) {
            self.refresh_main_question(id, view.read(cx).summary.id, cx);
        }
        if matches!(event, SessionChanged::Available) {
            self.deliver_task_results(id, cx);
            self.deliver_peer_answers(id, cx);
        }
        if matches!(event, SessionChanged::Loaded | SessionChanged::Settled) {
            self.answer_peers(id, cx);
            if matches!(event, SessionChanged::Settled) {
                self.close_failed_asks(id, None, cx);
            }
            self.deliver_task_results(id, cx);
            self.deliver_peer_answers(id, cx);
        }
        if self.active.as_deref() != Some(id)
            && self
                .roster
                .get(id)
                .is_some_and(|bot| bot.seen_rows < view.read(cx).bot_row_origin(cx))
        {
            view.update(cx, |view, cx| view.load_complete(cx));
            return;
        }
        let view = view.read(cx);
        let row_count = view.bot_row_count(cx);
        let finished = view.bot_settled() && matches!(event, SessionChanged::Settled);
        let completion = if finished && !self.quiet_completion(id, view, cx) {
            view.completion_notice(cx)
                .map(|(result, body)| NotificationFinished {
                    summary: view.summary.clone(),
                    body,
                    result,
                })
        } else {
            None
        };
        let session = view.summary.id;
        if event.affects_attention() {
            cx.emit(NotificationChanged(session));
        }
        if let Some(completion) = completion {
            cx.emit(completion);
        }
        if self.active.as_deref() == Some(id)
            && let Some(bot) = self.roster.get_mut(id)
        {
            bot.seen_rows = row_count;
        }
        if finished {
            self.reload_files(id, cx);
            if self.report_reloads.remove(id) {
                self.refresh_report_chat(id, cx);
            }
        }
        if matches!(event, SessionChanged::Settled) {
            self.shared_roster
                .update(cx, |_, cx| cx.emit(DashboardChanged::Usage));
        }
        if matches!(
            event,
            SessionChanged::Loaded | SessionChanged::Settled | SessionChanged::History
        ) {
            self.publish_reports(id, cx);
        }
        if matches!(
            event,
            SessionChanged::Attention | SessionChanged::Configuration
        ) {
            cx.emit(Changed::Display);
        } else {
            cx.emit(Changed::Conversation(session));
        }
        cx.notify();
    }
    pub(crate) fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_workspace_pane(id, window, cx) {
            cx.emit(TabOpened(id.into()));
        }
    }

    /// Prepare an already selected Bot pane synchronously. Sidebar navigation
    /// still uses `open` to ask Shell to select its workspace tab.
    pub(crate) fn open_workspace_pane(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.roster.get(id).is_none() {
            return false;
        }
        // A restored chat can finish loading before the shell's first paint.
        self.bind_window(window);
        let already_active = self.active.as_deref() == Some(id);
        self.set_workspace_context(Some(id), cx);
        if already_active {
            self.ensure_chat(id, cx);
            self.reload_files(id, cx);
            self.remember_seen(Some(id), cx);
        }
        self.focus_active(window, cx);
        true
    }
    /// Follow the Bot that owns the visible workspace context without
    /// changing the selected pane or claiming keyboard focus from a sibling.
    pub(crate) fn set_workspace_context(&mut self, bot: Option<&str>, cx: &mut Context<Self>) {
        let bot = bot
            .filter(|id| self.roster.get(id).is_some())
            .map(str::to_owned);
        if self.active == bot {
            return;
        }
        self.pending_jump = None;
        let Some(id) = bot else {
            self.park_workspace_context(cx);
            return;
        };
        self.save_open_file(cx);
        self.route = None;
        self.habit_panel.update(cx, |panel, cx| panel.reset(cx));
        self.fields.retain(|k, _| k.starts_with("file:"));
        self.files = None;
        self.habits.clear();
        self.memory.reset_view();
        self.settings = None;
        self.active = Some(id.clone());
        self.ensure_chat(&id, cx);
        self.reload_files(&id, cx);
        self.remember_seen(Some(&id), cx);
        cx.notify();
    }

    // A pane switch alone is not a roster edit. Persist the last active chat's
    // progress too, including rows it received while the user was reading it.
    fn remember_seen(&mut self, visible: Option<&str>, cx: &mut Context<Self>) {
        if let Some(id) = visible
            && let Some(chat) = self.chats.get(id).map(|view| view.read(cx))
            && !chat.bot_history_loading()
            && let Some(bot) = self.roster.get_mut(id)
        {
            bot.seen_rows = chat.bot_row_count(cx);
        }
        let saved = self.shared_roster.read(cx).committed();
        if saved.is_some_and(|roster| {
            self.roster.bots.iter().any(|bot| {
                roster
                    .get(&bot.id)
                    .is_some_and(|old| old.seen_rows != bot.seen_rows)
            })
        }) {
            self.save(cx);
        }
    }

    pub(crate) fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_creation(window, cx) {
            return;
        }
        if self.settings.is_none()
            && let Some(chat) = self.chat()
        {
            window.focus(&chat.read(cx).input.focus_handle(cx), cx);
        } else {
            window.focus(&self.settings_focus, cx);
        }
    }
    /// Focus this Bot's chat or modal.
    pub(crate) fn focus_bot_pane(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_deref() == Some(id) {
            self.focus_active(window, cx);
        }
    }
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.park_workspace_context(cx);
    }
    fn park_workspace_context(&mut self, cx: &mut Context<Self>) {
        self.pending_jump = None;
        self.save_open_file(cx);
        if self.active.take().is_some() {
            self.habit_panel.update(cx, |panel, cx| panel.reset(cx));
            self.settings = None;
            self.picker = None;
            self.remember_seen(None, cx);
        }
        cx.notify();
    }
    /// Opens the current Bot's look editor in its settings, for captures.
    #[cfg(test)]
    pub(crate) fn open_look_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active.clone() {
            self.settings = Some(SettingsSection::General);
            self.open_settings_look(&id, window, cx);
        }
    }
    /// Shows one settings section, for captures of each page.
    #[cfg(test)]
    pub(crate) fn show_settings_section(&mut self, section: &str, cx: &mut Context<Self>) {
        self.settings = Some(match section {
            "soul" => SettingsSection::Soul,
            "memory" => SettingsSection::Memory,
            "habits" => SettingsSection::Habits,
            _ => SettingsSection::General,
        });
        cx.notify();
    }
    pub(crate) fn dismiss_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker.take().is_some() || self.menu.take().is_some() {
            cx.notify();
            return true;
        }
        if self.creation.is_some() {
            self.cancel_creation(window, cx);
            return true;
        }
        if self.settings.take().is_none() {
            return false;
        }
        self.save_open_file(cx);
        if let Some(chat) = self.chat() {
            window.focus(&chat.read(cx).input.focus_handle(cx), cx);
        }
        cx.notify();
        true
    }
    fn reload_files(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.active.as_deref() != Some(id) {
            return;
        }
        self.file_load_revision += 1;
        let revision = self.file_load_revision;
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        let root = self.root.clone();
        let id = id.to_string();
        let load_topics = self.settings == Some(SettingsSection::Memory);
        if load_topics {
            self.memory.start_loading();
        }
        let work = cx.background_executor().spawn(async move {
            let files = bot::load_files(&root, &bot)?;
            let topics = load_topics.then(|| files::load_memory_topics(&root, &files));
            Ok::<_, String>((files, habits::load(&root, &bot.id)?, topics))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.active.as_deref() == Some(&id) && this.file_load_revision == revision {
                    match result {
                        Ok((files, habits, topics)) => {
                            this.files = Some(files);
                            this.habits = habits;
                            this.sync_habit_labels(&id, habits::started_cards(&this.habits), cx);
                            this.memory.finish_loading(topics);
                        }
                        Err(error) => {
                            this.memory.finish_loading(Some(Err(error.clone())));
                            this.error = Some(error);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Web previews are native views above everything the app draws, so the
    /// window hides them while this is open.
    pub(crate) fn dialog_open(&self) -> bool {
        self.creation.is_some()
            || self.team_window.is_some()
            || (self.active.is_some() && (self.settings.is_some() || self.menu.is_some()))
    }
    pub(crate) fn any_working(&self, cx: &App) -> bool {
        !self.scheduler.running.is_empty()
            || self
                .chats
                .values()
                .any(|view| view.read(cx).bot_status() == "working")
    }
    pub(crate) fn activity(&self, id: &str, cx: &App) -> &'static str {
        if self.needs_decision(id, cx) {
            return "needs-you";
        }
        let mut status = self
            .chats
            .get(id)
            .map_or("idle", |view| view.read(cx).bot_status());
        for run in self.scheduler.running.values().filter(|run| run.bot == id) {
            if status == "needs-you" || run.view.read(cx).needs_approval() {
                return "needs-you";
            }
            status = "working";
        }
        status
    }
}
impl Bots {
    pub(crate) fn render_bot_pane(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> vorkui::AnyElement {
        let Some(bot) = self.presentation_bot(id) else {
            return div().into_any_element();
        };
        let chat = self.chats.get(id).cloned();
        // Shell owns focus; only the selected Bot can paint settings and other overlays.
        let owns_overlays = self.active.as_deref() == Some(id);
        let header_action: Option<crate::bot_header::Activate> = (!self.creating()).then(|| {
            let manager = cx.weak_entity();
            std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = manager.update(cx, |_, cx| cx.emit(TaskPanelToggled));
            }) as crate::bot_header::Activate
        });
        div()
            .size_full()
            .min_w_0()
            .flex()
            .relative()
            .on_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape"
                    && this.settings.is_some()
                    && this.picker.is_none()
                    && this.menu.is_none()
                {
                    this.save_open_file(cx);
                    this.settings = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(|_, window, _| {
                window.focus_content();
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .relative()
                    .children(
                        self.attention_views(&bot.id, cx)
                            .into_iter()
                            .map(|view| view.update(cx, |v, cx| v.bot_attention(window, cx))),
                    )
                    .when_some(chat, |d, chat| {
                        chat.update(cx, |chat, cx| {
                            chat.show_bot_header(header_action, cx);
                        });
                        d.child(div().flex_1().min_h_0().child(chat))
                    }),
            )
            .when(owns_overlays, |d| {
                d.children(self.settings_modal(&bot, window, cx))
            })
            .when(owns_overlays && !self.creating(), |d| {
                d.children(self.picker_surface(cx))
            })
            .when(owns_overlays, |d| d.children(self.options_surface(cx)))
            .into_any_element()
    }
}
