use vorkspace_ui::radius;
mod approvals;
mod attachment_drop;
mod bot;
pub(crate) use bot::{StartInFolder, folder_starter};
pub(crate) mod bot_settings;
mod commands;
mod composer_draft;
pub(crate) mod composer_features;
mod find;
mod notices;

mod composer_view;
mod context_panel;
mod history;
mod local_submissions;
use local_submissions::Review;
mod model_menu;
mod notifications;
#[cfg(test)]
pub(crate) mod receive_tests;
mod response_menu;
mod response_transfer;
mod responsive_toolbar;
mod session_load;
#[cfg(test)]
mod submission_tests;
mod title;
mod todos;
pub(crate) mod turn_driver;
mod turn_flow;
mod turn_projection;
use crate::{
    input,
    pickers::{
        ModelList, ModelPicked, cached_model_name, model_display_name, model_name, remember_model,
    },
    popover::{
        Align, Anchor, AnchorSlot, Flyout, Menu, MenuAction, MenuEvent, MenuItem, MenuStyle, Side,
        menu_popover, popover,
    },
    response_actions::{Request as ResponseRequest, Transfer},
    transcript::TranscriptView,
};
#[cfg(test)]
use std::path::Path;
use std::sync::Arc;
use vorkspace_core::{
    agent::{AccessMode, Approval, Control, Decision, Settings},
    catalog::{self, Model, ModelRows},
};
use vorkspace_core::{
    provider::Kind,
    store::{Database, Session, locked},
};
use vorkspace_runtime::runtime::TurnOutcome;
use vorkspace_ui::clock::Instant;
use vorkspace_ui::{composer_motion::ComposerMotion, theme::*};
use vorkui::{
    AnyElement, App, Context, CursorStyle, Entity, EventEmitter, Focusable, MouseButton, Role,
    SharedString, StyleRefinement, Subscription, Window, canvas, div, prelude::*, px,
};
// Keep empty and docked composers aligned with the transcript column. Below
// this width the empty session drops its title.
const COMPOSER_COLUMN: f32 = COLUMN;
/// Below this height an empty page keeps only its question and composer.
const SHORT_EMPTY_HEIGHT: f32 = 520.;
const UNCONFIRMED_TURN: &str =
    "Provider connection ended before completion was confirmed. This turn was not replayed.";
// Each access mode's id, label, hint and icon; Full access is amber.
const ACCESS_MODES: &[(&str, &str, &str, &str)] = &[
    (
        "supervised",
        "Supervised",
        "Ask before commands and file changes.",
        "square-lock",
    ),
    (
        "auto-accept-edits",
        "Auto-accept edits",
        "Auto-approve edits, ask before other actions.",
        "pencil-edit",
    ),
    (
        "auto",
        "Auto",
        "An AI reviewer can approve or deny actions.",
        "sparkles",
    ),
    (
        "full-access",
        "Full access",
        "Allow commands, edits, and supported MCP confirmations in non-plan turns without prompts.",
        "shield-alert",
    ),
];
// Tailwind v4 accents the composer menus tint their icons with.
const YELLOW_300: u32 = 0xffdf20;
fn tint(color: u32, alpha: f32) -> vorkui::Hsla {
    let mut c: vorkui::Hsla = vorkui::rgb(color).into();
    c.a = alpha;
    c
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComposerMenu {
    Add,
    Model,
    /// ModelPicker's recent models, on right-click or `App: Switch Model`.
    Recent,
    Access,
    CompactSettings,
}
struct OpenMenu {
    kind: ComposerMenu,
    menu: Entity<Menu>,
    _events: Vec<Subscription>,
}
use response_menu::ResponseMenu;
#[derive(Clone, Copy)]
pub(crate) enum SessionChanged {
    Catalog,
    Draft,
    Configuration,
    History,
    Turn,
    Settled,
    Attention,
    Loaded,
    /// A usage limit ended. Messages held back for it can go out.
    Available,
    /// The to-do list or the tool in use moved on.
    Progress,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TurnState {
    #[default]
    Idle,
    Running,
    Reconnecting,
    /// Stop was requested. Keep the control channel until the runner responds.
    Stopping,
    /// The observer closed. Read its saved thread binding before accepting another turn.
    CheckingOutcome,
    Settled(TurnOutcome),
    Unconfirmed,
}

impl SessionChanged {
    pub(crate) fn affects_attention(self) -> bool {
        matches!(
            self,
            Self::Attention | Self::Turn | Self::Settled | Self::Loaded | Self::Available
        )
    }
}
pub(crate) type BotConversations = std::rc::Rc<
    std::cell::RefCell<std::collections::HashMap<i64, vorkui::WeakEntity<Conversation>>>,
>;

/// A request the user sends from a page without consuming the chat draft.
/// Carry what they saw until both the stored data and the chat are checked.
pub(crate) enum DirectRequest {
    Item(vorkspace_core::store::ActionItem),
    StartTask { id: String, revision: u64 },
}

/// A reserved session can have an empty history and no running turn yet.
/// It belongs to its Bot until the roster records a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Assignment {
    pub owner: SharedString,
    pub ticket: Option<SharedString>,
    pub state: AssignmentState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssignmentState {
    Paused,
    Queued,
    Running,
}

impl Assignment {
    pub(crate) fn from_task(
        task: &vorkspace_core::bot::BotTask,
        owner: &vorkspace_core::bot::Bot,
        paused: bool,
    ) -> Option<Self> {
        if task.result.is_some() {
            return None;
        }
        let state = if task.queued_prompt.is_none() {
            AssignmentState::Running
        } else if paused {
            AssignmentState::Paused
        } else {
            AssignmentState::Queued
        };
        Some(Self {
            owner: owner.label().into(),
            ticket: task.ticket.clone().map(Into::into),
            state,
        })
    }

    pub(crate) fn label(&self) -> &'static str {
        match self.state {
            AssignmentState::Paused => "Queue paused",
            AssignmentState::Queued => "Queued",
            AssignmentState::Running => "Running",
        }
    }

    fn notice(&self) -> &'static str {
        match self.state {
            AssignmentState::Paused => {
                "The queue is paused. Resume it in Analytics under Execution."
            }
            AssignmentState::Queued => {
                "This session is queued. You can send a message when the Bot finishes."
            }
            AssignmentState::Running => {
                "A Bot is working here. You can send a message when it finishes."
            }
        }
    }
}

vorkui::action_type!(conversation, AskSessionOwner);
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AskSessionOwner(pub i64);

pub(crate) struct Conversation {
    pub(crate) summary: Session,
    pub(crate) assignment: Option<Assignment>,
    limit_reset: Option<vorkui::Task<()>>,
    store: Database,
    pub(crate) transcript: Entity<TranscriptView>,
    pub(crate) input: Entity<input::Input>,
    completion: Entity<crate::composer::composer_completion::Completion>,
    _completion_event: Subscription,
    _command_removal: Subscription,
    _draft_observation: Subscription,
    composer_draft: composer_draft::State,
    _draft_quit: Subscription,
    _input_focus: Option<[Subscription; 2]>,
    attachments: Vec<std::path::PathBuf>,
    pending_attachments: Vec<std::path::PathBuf>,
    attaching: bool,
    file_drag: bool,
    attachment_error: Option<String>,
    unconfirmed_submission: Option<vorkspace_core::store::SubmissionReceipt>,
    submission_review: Review,
    submission_recovery_epoch: u64,
    status: String,
    sign_in: Option<Kind>,
    sign_in_event: Option<Subscription>,
    loaded: bool,
    history_unloaded: bool,
    history_partial: bool,
    /// Bots opened in the background load everything. Other chats always page.
    pub(crate) allow_storage_paging: bool,
    complete_history_requested: bool,
    _history_events: Subscription,
    _progress: Subscription,
    todos_collapsed: bool,
    loaded_history_revision: Option<i64>,
    pending_search: Option<(usize, String)>,
    history_read: history::ReadState,
    turn: turn_flow::Turn,
    /// The store's saved-draft flag, until the conversation loads its own.
    pub(crate) draft_hint: bool,
    /// Provisional selection before adopting saved preferences.
    initial_model: Option<String>,
    resolved_model: Option<String>,
    pub(crate) settings: Settings,
    pub(crate) submission_generation: u64,
    bot_ui: bot::ChatState,
    classic_layout: bool,
    catalog: ModelRows,
    catalog_epoch: u64,
    approvals: std::collections::VecDeque<Approval>,
    approval_ui: approvals::State,
    questions: std::collections::VecDeque<(
        Entity<crate::composer::questions::QuestionCard>,
        Vec<Subscription>,
    )>,
    context: Option<vorkspace_core::context::Usage>,
    context_panel: context_panel::Panel,
    menu: Option<OpenMenu>,
    requested_menu: Option<ComposerMenu>,
    add_anchor: AnchorSlot,
    model_anchor: AnchorSlot,
    access_anchor: AnchorSlot,
    compact_anchor: AnchorSlot,
    compact_focus: vorkui::FocusHandle,
    composer_anchor: AnchorSlot,
    composer_motion: ComposerMotion,
    narrow: bool,
    /// The empty page is too short for its decorative field and starters.
    short: bool,
    // A split or review pane sits beside this chat; only then does a narrow
    // pane rest the composer where it docks.
    beside_pane: bool,
    /// Failed fresh app installations must not leave detached settings writes.
    settings_write: Option<async_channel::Receiver<Result<(), String>>>,
    _submission: Subscription,
    response_events: Option<Subscription>,
    response_menu: Option<ResponseMenu>,
    response_request: Option<(usize, Instant)>,
    find: Option<find::Find>,
}
impl Conversation {
    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        // Hidden chats can stay in memory. A previous request for technical
        // details must not expose them when the user returns.
        if !visible && self.turn.details_scroll.take().is_some() {
            cx.notify();
        }
        self.transcript
            .update(cx, |view, cx| view.visible(visible, cx));
    }

    #[cfg(test)]
    pub(crate) fn offer_models_for_test(&mut self, models: &[&str]) {
        self.catalog = models
            .iter()
            .map(|id| Model {
                id: (*id).into(),
                name: (*id).into(),
                alias_target: None,
                efforts: vec![],
                default_effort: None,
                fast: false,
                thinking: false,
                default: false,
                tiers: vec![],
                long_context: false,
            })
            .collect();
    }
    pub(crate) fn settings_models(&self) -> Vec<(String, String)> {
        self.catalog
            .iter()
            .map(|model| {
                (
                    model.id.clone(),
                    model_display_name(
                        Kind::from_id(&self.summary.provider),
                        &model.id,
                        &model.name,
                    )
                    .to_string(),
                )
            })
            .collect()
    }
    pub(crate) fn set_classic_layout(&mut self, cx: &mut Context<Self>) {
        if !self.classic_layout {
            self.classic_layout = true;
            cx.notify();
        }
    }
    pub(crate) fn set_beside_pane(&mut self, beside: bool, cx: &mut Context<Self>) {
        if self.beside_pane != beside {
            self.beside_pane = beside;
            cx.notify();
        }
    }
    pub(crate) fn has_saved_draft(&self) -> bool {
        self.draft_hint
    }
    fn can_answer(&self) -> bool {
        !matches!(
            self.turn.state,
            TurnState::Stopping | TurnState::Reconnecting
        )
    }
    pub(crate) fn needs_approval(&self) -> bool {
        !self.is_stopping() && (!self.approvals.is_empty() || !self.questions.is_empty())
    }
    pub(crate) fn is_stopping(&self) -> bool {
        self.turn.state == TurnState::Stopping
    }
    pub(crate) fn responding(&self) -> bool {
        matches!(
            self.turn.state,
            TurnState::Running | TurnState::Reconnecting
        )
    }
    pub(crate) fn turn_in_flight(&self) -> bool {
        self.responding() || self.is_stopping() || self.turn.state == TurnState::CheckingOutcome
    }
    pub(crate) fn turn_state(&self) -> TurnState {
        self.turn.state
    }
    pub(crate) fn turn_failed(&self) -> bool {
        self.turn.state == TurnState::Settled(TurnOutcome::Failed)
    }
    #[cfg(test)]
    pub(crate) fn set_running_for_test(&mut self, running: bool) {
        self.set_turn_state_for_test(if running {
            TurnState::Running
        } else {
            TurnState::Idle
        });
    }
    #[cfg(test)]
    pub(crate) fn set_turn_state_for_test(&mut self, state: TurnState) {
        self.turn.state = state;
        self.turn.access = self.responding().then_some(if self.settings.plan {
            AccessMode::ReadOnly
        } else {
            self.settings.access
        });
    }
    /// Home, notifications and task reports must never repeat CLI diagnostics.
    pub(crate) fn failure_text(&self) -> &'static str {
        if self.sign_in.is_some() {
            "Sign in to continue."
        } else if self.settings.usage_limit.is_some() {
            "Choose another model or wait for your limit to reset."
        } else if self.turn.state == TurnState::Unconfirmed || self.unconfirmed_submission.is_some()
        {
            "Check the chat before sending again."
        } else {
            vorkspace_core::transcript::INTERRUPTED_REPLY
        }
    }
    #[cfg(test)]
    pub(crate) fn set_status_for_test(&mut self, status: &str) {
        self.status = status.into();
    }
    #[cfg(test)]
    pub(crate) fn fail_turn_for_test(&mut self) {
        self.set_running_for_test(false);
        self.turn.state = TurnState::Settled(TurnOutcome::Failed);
    }
    pub(crate) fn shared_folders_changed(&self, cx: &mut Context<Self>) {
        self.completion
            .update(cx, |completion, cx| completion.folders_changed(cx));
    }

    pub(crate) fn new(summary: Session, store: Database, cx: &mut Context<Self>) -> Self {
        #[cfg(test)]
        vorkspace_ui::clock::use_test_clock(cx);
        let input = cx.new_entity(input::Input::composer);
        let completion = cx.new_entity(|cx| {
            crate::composer::composer_completion::Completion::new(
                input.clone(),
                summary.cwd.clone(),
                (store.clone(), summary.id),
                cx,
            )
        });
        completion.update(cx, |completion, cx| {
            completion.set_provider(&summary.provider, cx)
        });
        let completion_event = cx.subscribe(
            &completion,
            |this, _, picked: &crate::composer::composer_completion::Picked, cx| {
                this.command_picked(*picked, cx);
            },
        );
        let command_removal = cx.subscribe(&input, |this, _, _: &input::CommandRemoved, cx| {
            this.clear_plan(cx)
        });
        let mut last_send_state = (false, false);
        let draft_observation = cx.observe(&input, move |this, input, cx| {
            let send_state = (
                input.read(cx).has_message_text(),
                this.completion.read(cx).has_selected_skills(),
            );
            if last_send_state != send_state {
                last_send_state = send_state;
                cx.notify();
            }
            this.persist_composer(cx);
        });
        let submission = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| this.send(cx));
        let transcript = cx.new_entity(|_| {
            let mut view = TranscriptView::new();
            view.identity(&summary.provider, Kind::display_label(&summary.provider));
            view.file_source = Some(crate::file_link::Source::new(
                crate::file_link::Owner::Session(summary.id),
                summary.cwd.clone(),
            ));
            view
        });
        let history_events = cx.subscribe(
            &transcript,
            |this, transcript, _: &crate::transcript::StorageHistoryStale, cx| {
                this.pending_search = transcript.update(cx, |view, _| view.take_storage_search());
                if this.turn_in_flight() {
                    this.complete_history_requested = true;
                } else {
                    this.history_unloaded = true;
                    this.reload_history(true, cx);
                }
            },
        );
        let progress = cx.subscribe(
            &transcript,
            |_, _, _: &crate::transcript::Progressed, cx| {
                cx.emit(SessionChanged::Progress);
                cx.notify();
            },
        );
        let draft_state = composer_draft::State::new(store.clone(), summary.id);
        cx.on_release(|this, cx| {
            let writer = this.composer_draft.writer.clone();
            if writer.pending() {
                cx.background_executor()
                    .spawn(async move {
                        let _ = composer_draft::flush(&writer);
                    })
                    .detach();
            }
        })
        .detach();
        let draft_quit = cx.on_app_quit(|this, cx| {
            this.capture_composer(cx);
            let writer = this.composer_draft.writer.clone();
            cx.background_executor().spawn(async move {
                let _ = composer_draft::flush(&writer);
            })
        });
        let mut conversation = Self {
            store,
            submission_generation: 0,
            settings_write: None,
            assignment: None,
            limit_reset: None,
            bot_ui: bot::ChatState::default(),
            transcript,
            input,
            completion,
            _completion_event: completion_event,
            _command_removal: command_removal,
            _draft_observation: draft_observation,
            composer_draft: draft_state,
            _draft_quit: draft_quit,
            _input_focus: None,
            attachments: Vec::new(),
            pending_attachments: Vec::new(),
            attaching: false,
            file_drag: false,
            attachment_error: None,
            unconfirmed_submission: None,
            submission_review: Review::Ready,
            submission_recovery_epoch: 0,
            status: "Loading conversation…".into(),
            sign_in: None,
            sign_in_event: None,
            loaded: false,
            history_unloaded: false,
            history_partial: false,
            allow_storage_paging: false,
            complete_history_requested: false,
            _history_events: history_events,
            _progress: progress,
            todos_collapsed: false,
            loaded_history_revision: None,
            pending_search: None,
            history_read: Default::default(),
            turn: Default::default(),
            draft_hint: false,
            initial_model: std::env::var(format!(
                "VORKSPACE_{}_MODEL",
                summary.provider.to_uppercase()
            ))
            .ok(),
            resolved_model: None,
            settings: Settings {
                access: default_access(Kind::from_id(&summary.provider), cx),
                effort: preferred_effort(&summary.provider, cx),
                ..Default::default()
            },
            classic_layout: false,
            catalog: Default::default(),
            catalog_epoch: 0,
            approvals: Default::default(),
            approval_ui: Default::default(),
            questions: Default::default(),
            context: None,
            context_panel: context_panel::Panel::new(cx),
            menu: None,
            requested_menu: None,
            add_anchor: AnchorSlot::default(),
            model_anchor: AnchorSlot::default(),
            access_anchor: AnchorSlot::default(),
            compact_anchor: AnchorSlot::default(),
            compact_focus: cx.focus_handle(),
            composer_anchor: AnchorSlot::default(),
            composer_motion: ComposerMotion::default(),
            narrow: false,
            short: false,
            beside_pane: false,
            _submission: submission,
            response_events: None,
            response_menu: None,
            response_request: None,
            find: None,
            summary,
        };
        conversation.load_composer(cx);
        conversation
    }
    pub(crate) fn reveal_search(&mut self, row: usize, query: String, cx: &mut Context<Self>) {
        if !self.loaded || self.history_unloaded {
            self.pending_search = Some((row, query));
            self.load(cx);
            return;
        }
        self.transcript.update(cx, |view, cx| {
            if self.history_partial {
                view.reveal_storage_search(row, &query, cx);
            } else {
                view.reveal_search(row, &query, cx);
            }
        });
    }
}

impl EventEmitter<SessionChanged> for Conversation {}
impl EventEmitter<Transfer> for Conversation {}

/// The access mode the last composer pick left as the default for new chats.
pub(crate) fn default_access(provider: Kind, cx: &vorkui::App) -> AccessMode {
    cx.try_global::<vorkspace_ui::preferences::Preferences>()
        .and_then(|prefs| prefs.default_access.as_deref())
        .map(AccessMode::from_id)
        .unwrap_or_default()
        .for_provider(provider)
}
pub(crate) fn remember_access(mode: AccessMode, cx: &mut vorkui::App) {
    crate::preference_writes::remember(cx, |prefs| {
        prefs.default_access = Some(mode.id().into());
    });
}
pub(crate) fn preferred_effort(provider: &str, cx: &vorkui::App) -> Option<String> {
    cx.try_global::<vorkspace_ui::preferences::Preferences>()
        .and_then(|prefs| prefs.provider_efforts.get(provider).cloned())
}
pub(crate) fn effort_name(value: &str) -> String {
    match value {
        "default" => "Default",
        "none" => "None",
        "off" => "Off",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "ultra" => "Ultra",
        "ultracode" => "Ultracode",
        "ultrathink" => "Ultrathink",
        other => other,
    }
    .into()
}

#[cfg(test)]
mod composer_motion_tests;
impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._input_focus.is_none() {
            let focus = self.input.focus_handle(cx);
            self._input_focus = Some([
                cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
                cx.on_blur(&focus, window, |_, _, cx| cx.notify()),
            ]);
        }
        if self.response_events.is_none() {
            self.response_events = Some(cx.subscribe_in(
                &self.transcript,
                window,
                |this, _, request: &ResponseRequest, window, cx| {
                    this.response_request(request, window, cx)
                },
            ));
        }
        if let Some(kind) = self.requested_menu.take() {
            self.toggle_menu(kind, window, cx);
        }
        if self.settings.bot.is_some() {
            return self.render_bot(window, cx);
        }
        if !self.summary.has_messages && !self.needs_approval() {
            return self.empty(window, cx);
        }
        self.attachment_drop_target("session-chat", cx)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .when_some(self.response_menu.as_ref(), |d, menu| {
                let panel =
                    menu_popover(&menu.menu, Anchor::Slot(menu.anchor.clone()), cx).side(Side::Top);
                d.child(
                    menu.regions
                        .iter()
                        .fold(panel, |panel, region| panel.ignore(region.clone())),
                )
            })
            .child(self.searchable_transcript(cx))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .when(self.needs_approval(), request_scroll)
                    .child(
                        composer_column(cx)
                            .flex_shrink_0()
                            .child(self.composer_motion.clone().wrap(self.composer(window, cx))),
                    ),
            )
            .into_any()
    }
}

// The composer's `h-6.5` toolbar pills share `bg-selection` and its hover.
fn tool_pill(id: &'static str, label: &'static str) -> vorkui::Div {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .group(id)
        .cursor(CursorStyle::Arrow)
        .relative()
        .flex_shrink_0()
        .h(px(26.))
        .px(px(6.))
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .gap_1()
        .bg(content(0.1))
        .text_color(content(1.))
        .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.15)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
fn full_width_chat(cx: &App) -> bool {
    cx.try_global::<vorkspace_ui::preferences::Preferences>()
        .is_some_and(|prefs| prefs.full_width_chat())
}
/// The request body has its own scroll area, but in a short split even
/// the title, choices and actions together can be taller than the pane.
/// Keep the full column reachable without clipping the first-send animation.
fn request_scroll(frame: vorkui::Div) -> vorkui::Div {
    frame
        .id("request-scroll")
        .min_h_0()
        .flex_shrink_1()
        .overflow_y_scroll()
        .reveal_focus()
}

/// The column a composer sits in, shared by sessions and Bots.
pub(super) fn composer_column(cx: &App) -> vorkui::Div {
    div()
        .w_full()
        .when(!full_width_chat(cx), |d| d.max_w(px(COMPOSER_COLUMN)))
        .mx_auto()
        .px(px(10.))
        .pb(px(6.))
        .flex()
        .flex_col()
}
/// BotComposer's quiet control under the box: plain until hovered or open.
pub(super) fn quiet_control(id: impl Into<vorkui::ElementId>, open: bool) -> vorkui::Div {
    div()
        .id(id)
        .role(Role::Button)
        .cursor(CursorStyle::Arrow)
        .flex_shrink_0()
        .h(px(26.))
        .min_w_0()
        .px_1p5()
        .gap_1p5()
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .text_size(px(12.))
        .text_color(content(if open { 1. } else { 0.55 }))
        .when(open, |d| d.bg(content(0.08)))
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.08))
                .text_color(content(1.))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
#[cfg(test)]
mod menu_tests;
