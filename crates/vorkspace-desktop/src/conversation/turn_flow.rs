//! Submitting prompts and receiving a turn's updates.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
};
use vorkspace_core::{agent::LiveInput, bot::peers, process::TurnToken};

#[derive(Default)]
pub(super) struct Turn {
    pub(super) state: TurnState,
    // A restored failure may offer recovery without emitting another settlement.
    pub(super) interrupted_revision: Option<i64>,
    /// Kept only while the user is reading this failure.
    pub(super) details_scroll: Option<vorkui::ScrollHandle>,
    pub(super) access: Option<AccessMode>,
    pub(super) notification_cancelled: bool,
    pub(super) peer: Option<peers::Origin>,
    pub(super) reporting: bool,
    // The latest acknowledged input survives connection teardown for notifications.
    pub(super) accepted_bot_message: Option<String>,
    connection: Option<Connection>,
}

// This is the view's connection to an admitted turn. Admission itself can
// outlive the view. Input readiness only has meaning while connected.
pub(super) struct Connection {
    sender: Sender<Control>,
    cancel: Arc<AtomicBool>,
    ready: bool,
    pub(super) message_id: Option<String>,
}

impl Connection {
    pub(super) fn new(sender: Sender<Control>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            sender,
            cancel,
            ready: false,
            message_id: None,
        }
    }
}

impl Turn {
    pub(super) fn connected(&self) -> bool {
        self.connection.is_some()
    }

    pub(super) fn ready(&self) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|connection| connection.ready)
    }

    pub(super) fn set_ready(&mut self, ready: bool) {
        if let Some(connection) = &mut self.connection {
            connection.ready = ready;
        }
    }

    pub(super) fn send(&self, id: String, decision: Decision) -> bool {
        self.connection
            .as_ref()
            .is_some_and(|connection| connection.sender.send(Control { id, decision }).is_ok())
    }

    pub(super) fn stop_failed(&mut self) -> bool {
        if self.state != TurnState::Stopping {
            return false;
        }
        if let Some(connection) = &self.connection {
            connection.cancel.store(false, Ordering::Release);
        }
        self.state = TurnState::Running;
        self.notification_cancelled = false;
        true
    }

    #[cfg(test)]
    pub(super) fn connect_for_test(&mut self, sender: Sender<Control>) -> Arc<AtomicBool> {
        let cancel = Arc::new(AtomicBool::new(false));
        self.connection = Some(Connection::new(sender, cancel.clone()));
        cancel
    }
}

enum PromptSource {
    Composer { origin: String, plan: bool },
    Direct,
    Task(String),
    Internal { hop: u8, id: String },
    Habit(String),
}

impl Conversation {
    /// The same identity used by Running Work. A reconnecting or stopped
    /// turn can have stale cards on screen, but can't accept a decision.
    pub(super) fn turn_message_id(&self) -> Option<&str> {
        self.turn.connection.as_ref()?.message_id.as_deref()
    }

    pub(crate) fn accepted_bot_message(&self) -> Option<&str> {
        self.turn.accepted_bot_message.as_deref()
    }

    pub(crate) fn decision_turn(&self) -> Option<TurnToken> {
        let connection = self.turn.connection.as_ref()?;
        (self.turn.state == TurnState::Running && !connection.cancel.load(Ordering::Acquire))
            .then(|| TurnToken::from(&connection.cancel))
    }

    pub(crate) fn owns_running_turn(&self, token: &TurnToken) -> bool {
        self.responding()
            && self
                .turn
                .connection
                .as_ref()
                .is_some_and(|connection| token.matches(&connection.cancel))
    }

    pub(crate) fn stop_running_turn(&mut self, token: &TurnToken, cx: &mut Context<Self>) -> bool {
        if !self.owns_running_turn(token) {
            return false;
        }
        self.stop(cx);
        true
    }

    /// `Session: Stop` on Escape cancels a running turn.
    pub(crate) fn stop_if_busy(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
    }

    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.responding() {
            return;
        }
        self.turn.state = TurnState::Stopping;
        self.turn.notification_cancelled = true;
        let remote = self.turn.connection.as_ref().is_some_and(|connection| {
            connection.cancel.store(true, Ordering::Release);
            turn_driver::stop_remote(
                &self.store,
                self.summary.id,
                &(&connection.cancel).into(),
                cx,
            )
        });
        if !remote {
            self.turn.connection = None;
            self.approvals.clear();
            self.questions.clear();
            self.transcript
                .update(cx, |view, cx| view.stop_streaming(cx));
        }
        // A late acceptance still clears the same unedited draft.
        self.return_offered(cx);
        self.status = "Stopping…".into();
        cx.emit(SessionChanged::Turn);
        cx.notify();
    }

    pub(super) fn connect_turn(
        &mut self,
        connection: Connection,
        access: Option<AccessMode>,
        cx: &mut Context<Self>,
    ) {
        self.turn.connection = Some(connection);
        self.turn.access = access;
        cx.emit(SessionChanged::Turn);
        cx.notify();
    }

    pub(super) fn execution_provider(&self) -> Result<Kind, String> {
        Kind::require(&self.summary.provider)
    }
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        // A keyboard submit can arrive after a Bot has reserved this
        // session, even before the composer has rendered the change.
        if self.assignment.is_some()
            || self.submission_review != Review::Ready
            || self.unconfirmed_draft(cx)
        {
            cx.notify();
            return;
        }
        if self.composer_draft.submitting() {
            self.persist_composer(cx);
            if self.composer_draft.offered() && self.input.read(cx).has_message_text() {
                self.composer_draft.tried_send = true;
                cx.notify();
            }
            return;
        }
        let kind = match self.execution_provider() {
            Ok(kind) => kind,
            Err(error) => {
                self.status = error;
                self.composer_draft.refusal = Some("Choose a provider to send a message.");
                cx.notify();
                return;
            }
        };
        if !self.loaded || self.history_unloaded || self.history_loading() {
            self.load(cx);
            self.status = "Opening the conversation. Send when it’s ready.".into();
            cx.notify();
            return;
        }
        if self.handle_local_command(cx) {
            return;
        }
        if self.attaching
            || self.input.read(cx).is_composing()
            || (!self.input.read(cx).has_message_text() && self.attachments.is_empty())
        {
            return;
        }
        if self.turn_in_flight() {
            if self.live_input_available(kind, cx).is_err() {
                self.composer_draft.tried_send = true;
                cx.notify();
                return;
            }
        } else if !turn_driver::available(&self.store, self.summary.id, cx) {
            self.status = turn_driver::unavailable_reason(cx).into();
            cx.notify();
            return;
        }
        self.submit_turn_input(cx);
    }

    pub(super) fn live_input_available(
        &self,
        kind: Kind,
        cx: &vorkui::App,
    ) -> Result<(), &'static str> {
        if self
            .input
            .read(cx)
            .content
            .trim()
            .eq_ignore_ascii_case("/compact")
        {
            return Err("Wait for this turn to finish before compacting.");
        }
        if self.settings.pending_provider_switch.is_some()
            || self.settings.plan
            || vorkspace_core::composer::consume_command(&self.input.read(cx).content, "plan")
                .is_some()
        {
            return Err("Send with the new settings when this turn ends.");
        }
        if self.project_review(&self.input.read(cx).content) {
            return Err("Start the review when Codex finishes replying.");
        }
        // Codex acknowledges a skill sent to turn/steer but omits its instructions.
        if kind == Kind::Codex && self.completion.read(cx).has_selected_skills() {
            return Err("Send this skill when Codex finishes replying.");
        }
        self.live_delivery_available(kind, cx)
    }

    fn live_delivery_available(&self, kind: Kind, cx: &vorkui::App) -> Result<(), &'static str> {
        self.live_delivery_allowed(kind, cx)?;
        if !self.responding() || !self.turn.ready() {
            return Err("Waiting for the agent to accept messages.");
        }
        Ok(())
    }

    fn live_delivery_allowed(&self, kind: Kind, cx: &vorkui::App) -> Result<(), &'static str> {
        if self.turn.state == TurnState::CheckingOutcome {
            return Err("Checking the previous turn. Your message is still here.");
        }
        if !kind.supports_live_input() {
            return Err("Send when this provider finishes its turn.");
        }
        if self
            .bot_ui
            .peer_delivery
            .as_ref()
            .is_some_and(|delivery| !delivery.receipt.is_closed())
        {
            return Err("Waiting for the previous Bot message to be confirmed.");
        }
        if !self.approvals.is_empty()
            || self
                .questions
                .iter()
                .any(|(q, _)| q.read(cx).blocks_input())
        {
            return Err("Answer the open request before sending a message.");
        }
        Ok(())
    }

    fn send_live(&mut self, text: String, origin: String, cx: &mut Context<Self>) -> bool {
        let id = origin;
        let message = LiveInput {
            id: id.clone(),
            text,
            attachments: self.attachments.clone(),
            internal: false,
            peer_hop: 0,
        };
        let sent = self.offer_live_input(message);
        if !sent {
            self.status = "The turn ended before sending. Try again.".into();
        }
        cx.notify();
        sent
    }

    fn offer_live_input(&self, message: LiveInput) -> bool {
        self.turn.send(message.id.clone(), Decision::Send(message))
    }

    /// A turn has one last message. Do not promise it to two senders or
    /// let a new request take over a report that is already being written.
    pub(crate) fn peer_request_id(
        &self,
        sender: &str,
        request_origin: Option<&vorkspace_core::bot::RequestOrigin>,
    ) -> Result<String, String> {
        if self.turn_in_flight() {
            if let Some(origin) = &self.turn.peer
                && origin.id == sender
                && origin.request_origin.as_ref() == request_origin
                && let Some(request) = &origin.request
            {
                return Ok(request.clone());
            }
            if self.turn.peer.is_some() || self.turn.reporting {
                return Err("The recipient is already answering another request. Try again after it finishes.".into());
            }
        }
        Ok(vorkspace_core::bot::new_id())
    }

    /// A main Bot may refine its own running assignment. A cached peer alone
    /// is insufficient: an accepted human interjection owns the later input.
    pub(crate) fn main_peer_followup_request(
        &self,
        sender: &str,
        request_origin: Option<&vorkspace_core::bot::RequestOrigin>,
        cx: &vorkui::App,
    ) -> Option<&str> {
        let root = request_origin.filter(|origin| origin.valid())?;
        if self.turn.state != TurnState::Running
            || self.turn.reporting
            || self.settings.plan
            || self.settings.pending_provider_switch.is_some()
            || !self.composer_draft.ready_for_replacement()
            || self.input.read(cx).is_composing()
            || !self.input.read(cx).content.is_empty()
            || self.attaching
            || !self.attachments.is_empty()
            || !self.pending_attachments.is_empty()
            || !self.questions.is_empty()
            || self.completion.read(cx).has_selected_skills()
            || !self.turn.connected()
            || self
                .live_delivery_allowed(self.execution_provider().ok()?, cx)
                .is_err()
        {
            return None;
        }
        let active = self.turn.peer.as_ref().filter(|origin| {
            !origin.answer && origin.id == sender && origin.request_origin.as_ref() == Some(root)
        })?;
        let request = active.request.as_deref()?;
        let prompt = self
            .bot_rows(cx)
            .iter()
            .rev()
            .find(|row| row.first && row.is_prompt())?;
        if prompt.role != "bot-system" || !peers::from_main(&prompt.text) {
            return None;
        }
        let latest = peers::origin(&prompt.text)?;
        (!latest.answer
            && latest.id == sender
            && latest.request.as_deref() == Some(request)
            && latest.request_origin.as_ref() == Some(root))
        .then_some(request)
    }

    pub(crate) fn send_peer_prompt(
        &mut self,
        prompt: String,
        hop: u8,
        sender_access: AccessMode,
        receipt: async_channel::Sender<Result<(), String>>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let kind = self.execution_provider()?;
        if !sender_access.permits(self.bot_effective_access()) {
            return Err("The recipient Bot has broader access than the sender".into());
        }
        if self.settings.usage_limit.is_some() {
            return Err("The recipient Bot is rate limited".into());
        }
        if self.composer_draft.submitting() {
            return Err("The recipient is already sending a message".into());
        }
        let origin = peers::origin(&prompt);
        let id = if self.turn_in_flight() {
            if self.settings.pending_provider_switch.is_some() {
                return Err("The recipient is changing providers".into());
            }
            self.live_delivery_available(kind, cx)?;
            let id = vorkspace_core::bot::new_id();
            if !self.offer_live_input(LiveInput {
                id: id.clone(),
                text: prompt,
                internal: true,
                peer_hop: hop,
                ..Default::default()
            }) {
                return Err("The recipient turn ended before sending".into());
            }
            Some(id)
        } else {
            if !self.loaded {
                return Err("The recipient conversation is still loading".into());
            }
            let id = origin
                .as_ref()
                .and_then(|o| o.request.clone())
                .unwrap_or_else(vorkspace_core::session::new_id);
            if !self.launch_turn(prompt, PromptSource::Internal { hop, id }, cx) {
                return Err(self.status.clone());
            }
            None
        };
        self.bot_ui.peer_delivery = Some(super::bot::PeerDelivery {
            live_id: id,
            origin,
            receipt,
        });
        cx.notify();
        Ok(())
    }

    fn submit_turn_input(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.input.read(cx).content.as_ref();
        let plan_text = vorkspace_core::composer::consume_command(text, "plan");
        let plan = plan_text.is_some();
        let prompt = plan_text.unwrap_or(text).to_owned();
        if prompt.trim().is_empty() && self.attachments.is_empty() {
            return false;
        }
        self.completion
            .update(cx, |completion, cx| completion.dismiss(cx));
        let Some(origin) = self.prepare_composer_submission(cx) else {
            return false;
        };
        self.composer_draft.refusal = None;
        self.composer_draft.reason = None;
        self.composer_draft.tried_send = false;
        self.turn.details_scroll = None;
        let launched = if self.turn_in_flight() {
            self.send_live(prompt, origin.clone(), cx)
        } else {
            let launched = self.launch_turn(
                prompt.clone(),
                PromptSource::Composer {
                    origin: origin.clone(),
                    plan,
                },
                cx,
            );
            if launched {
                // A CLI can take seconds to start. The message is on its way.
                self.offer_composer_submission(&prompt, cx);
            }
            launched
        };
        if !launched {
            self.finish_composer_submission(&origin, cx);
            self.composer_draft.refusal = Some(composer_draft::KEPT);
            self.composer_draft.reason = Some(self.status.clone());
        }
        launched
    }
    /// Reject a premature steer before it can replace the first queued message.
    pub(crate) fn work_steer_target(&self, cx: &vorkui::App) -> Result<TurnToken, String> {
        let kind = self.execution_provider()?;
        if self.settings.usage_limit.is_some() || self.composer_draft.submitting() {
            return Err("The working session cannot accept another message yet.".into());
        }
        self.live_delivery_available(kind, cx)?;
        self.decision_turn()
            .ok_or_else(|| "The working session is not ready to accept messages.".into())
    }

    /// Give a working session its instructions or a follow-up. `Ok(false)` means
    /// the conversation is still opening and the caller should try again.
    pub(crate) fn send_task_prompt(
        &mut self,
        prompt: &str,
        message: &str,
        receipt: Option<async_channel::Sender<Result<(), String>>>,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let kind = self.execution_provider()?;
        if self.settings.usage_limit.is_some() {
            return Err("This session reached its usage limit".into());
        }
        if self.composer_draft.submitting() {
            return Err("The user is sending a message in this session".into());
        }
        let live = self.turn_in_flight();
        if !live && (!self.loaded || self.history_unloaded || self.history_loading()) {
            self.load(cx);
            return Ok(false);
        }
        let prompt = vorkspace_core::bot::tasks::assignment_prompt(&self.summary.title, prompt);
        if live {
            self.live_delivery_available(kind, cx)?;
            return if self.offer_live_input(LiveInput {
                id: message.to_owned(),
                text: prompt,
                internal: true,
                ..Default::default()
            }) {
                self.bot_ui.peer_delivery = receipt.map(|receipt| super::bot::PeerDelivery {
                    live_id: Some(message.to_owned()),
                    origin: None,
                    receipt,
                });
                Ok(true)
            } else {
                Err("The session ended before sending".into())
            };
        }
        if self.launch_turn(prompt, PromptSource::Task(message.to_owned()), cx) {
            Ok(true)
        } else {
            Err(self.status.clone())
        }
    }

    /// Continue an idle Bot with what its tasks or another Bot reported. The receipt closes
    /// unanswered if the provider never takes the message.
    pub(crate) fn launch_report(
        &mut self,
        prompt: String,
        hop: u8,
        id: String,
        receipt: async_channel::Sender<Result<(), String>>,
        cx: &mut Context<Self>,
    ) -> bool {
        let launched = !self.composer_draft.submitting()
            && self.settings.usage_limit.is_none()
            && self.launch_turn(prompt, PromptSource::Internal { hop, id }, cx);
        if launched {
            self.turn.reporting = true;
            self.bot_ui.peer_delivery = Some(super::bot::PeerDelivery {
                live_id: None,
                origin: None,
                receipt,
            });
        }
        launched
    }

    pub(crate) fn send_direct_request(
        &mut self,
        request: DirectRequest,
        owner: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.turn_in_flight() || self.composer_draft.submitting() || self.assignment.is_some() {
            return Err(format!(
                "{owner} is busy. Wait for the current reply before sending another request."
            ));
        }
        if self.settings.usage_limit.is_some() || self.settings.pending_provider_switch.is_some() {
            return Err(format!(
                "Check {owner}’s provider settings before sending this request."
            ));
        }
        let prompt = match request {
            DirectRequest::Item(item) => match item.due {
                Some(due) => format!("{}\n\nDue {due}", item.title),
                None => item.title,
            },
            DirectRequest::StartTask { id, .. } => {
                if self.settings.plan || self.settings.access == AccessMode::ReadOnly {
                    return Err(format!(
                        "Allow {owner} to make changes before starting this task."
                    ));
                }
                vorkspace_core::work::start_request(&id)
            }
        };
        if !self.launch_turn(prompt, PromptSource::Direct, cx) {
            return Err(self.status.clone());
        }
        Ok(())
    }

    pub(super) fn launch_prompt(&mut self, prompt: String, cx: &mut Context<Self>) {
        self.launch_turn(prompt, PromptSource::Direct, cx);
    }
    pub(crate) fn launch_habit_prompt(
        &mut self,
        prompt: String,
        run_id: String,
        cx: &mut Context<Self>,
    ) -> bool {
        self.settings.usage_limit.is_none()
            && self.launch_turn(prompt, PromptSource::Habit(run_id), cx)
    }

    fn launch_turn(
        &mut self,
        prompt: String,
        source: PromptSource,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.assignment.is_some()
            && matches!(source, PromptSource::Direct | PromptSource::Composer { .. })
        {
            return false;
        }
        if let Err(error) = self.execution_provider() {
            self.status = error;
            cx.notify();
            return false;
        }
        if self.turn_in_flight() {
            return false;
        }
        if !self.loaded || self.history_unloaded || self.history_loading() {
            self.load(cx);
            self.status = "Opening the conversation. Send when it’s ready.".into();
            cx.notify();
            return false;
        }
        let view = cx.weak_entity();
        let Some(admission) = turn_driver::admit(&self.store, self.summary.id, view, cx) else {
            self.status = turn_driver::unavailable_reason(cx).into();
            cx.notify();
            return false;
        };
        self.launch_admitted_turn(prompt, source, admission, cx);
        true
    }

    fn launch_admitted_turn(
        &mut self,
        prompt: String,
        source: PromptSource,
        admission: turn_driver::Admission,
        cx: &mut Context<Self>,
    ) {
        self.limit_reset = None;
        self.settings.usage_limit = None;
        let model_label = self.model_label();
        self.transcript
            .update(cx, |v, _| v.identity(&self.summary.provider, &model_label));
        self.begin_turn(cx);
        let generation = self.submission_generation;
        let source_provider = self.summary.provider.clone();
        self.status = if self.settings.pending_provider_switch.is_some() {
            "Preparing handoff…"
        } else {
            "Connecting…"
        }
        .into();
        let summary = self.summary.clone();
        let mut settings = self.settings_with_model();
        settings.peer_hop = 0;
        let message_id = match source {
            PromptSource::Composer { origin, plan } => {
                settings.plan |= plan;
                settings.codex_review = !plan && self.project_review(&prompt);
                settings.codex_skills = self.completion.read(cx).codex_skills(&prompt);
                settings.attachments.clone_from(&self.attachments);
                origin
            }
            PromptSource::Habit(id) => {
                settings.habit_run_id = Some(id.clone());
                settings.internal_message = true;
                settings.attachments.clear();
                id
            }
            PromptSource::Internal { hop, id } => {
                settings.internal_message = true;
                settings.attachments.clear();
                settings.peer_hop = hop;
                id
            }
            PromptSource::Task(message) => {
                settings.internal_message = true;
                settings.attachments.clear();
                settings.codex_review = false;
                settings.codex_skills.clear();
                message
            }
            PromptSource::Direct => {
                settings.attachments.clear();
                settings.codex_review = false;
                settings.codex_skills.clear();
                vorkspace_core::session::new_id()
            }
        };
        self.prepare_turn_settings(&mut settings, &model_label, cx);
        let access = if settings.plan {
            AccessMode::ReadOnly
        } else {
            settings.access
        };
        self.approvals.clear();
        self.questions.clear();
        let turn_model_id = settings
            .turn_model
            .as_ref()
            .and_then(|t| t.model_id.clone())
            .or_else(|| settings.model.clone());

        let projection = turn_projection::TurnProjection::new(
            generation,
            source_provider,
            summary.provider_id.clone(),
            turn_model_id,
        );
        let connection = admission.launch(
            vorkspace_runtime::runtime::TurnInput {
                compact: false,
                summary,
                prompt,
                settings,
                message_id,
            },
            projection,
            self.settings_write.take(),
            cx,
        );
        self.connect_turn(connection, Some(access), cx);
    }

    fn prepare_turn_settings(
        &mut self,
        settings: &mut Settings,
        model_label: &str,
        cx: &mut Context<Self>,
    ) {
        if self.model_info().is_some_and(|model| model.long_context) {
            settings.long_context.get_or_insert(true);
        }
        settings.turn_model = Some(vorkspace_core::agent::TurnInfo {
            provider: self.summary.provider.clone(),
            model: model_label.to_string(),
            model_id: self
                .model_info()
                .map(|model| model.id.clone())
                .or_else(|| settings.model.clone()),
            started_at: Some(vorkspace_core::time::now_ms()),
            ..Default::default()
        });
        settings.disable_claude_hooks = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_some_and(|p| !p.claude_hooks);
    }

    #[cfg(test)]
    pub(super) fn receive_turn_updates(
        &mut self,
        rx: async_channel::Receiver<vorkspace_runtime::runtime::Update>,
        projection: turn_projection::TurnProjection,
        cx: &mut Context<Self>,
    ) {
        let view = cx.weak_entity();
        turn_driver::project(view, rx, projection, None, cx);
    }

    pub(super) fn apply_receipts(
        &mut self,
        input: Option<(String, Result<(), String>)>,
        cx: &mut Context<Self>,
    ) {
        let Some((origin, result)) = input else {
            return;
        };
        match result {
            Ok(()) => self.accept_composer_submission(&origin, cx),
            Err(error) if self.composer_draft.pending_origin() == Some(&origin) => {
                self.finish_composer_submission(&origin, cx);
                self.composer_draft.refusal = Some(composer_draft::KEPT);
                self.composer_draft.reason = Some(error);
                self.refresh_submission_recovery(cx);
            }
            Err(_) => {}
        }
    }

    pub(super) fn close_input(&mut self, cx: &mut Context<Self>) {
        self.turn.access = None;
        self.turn.connection = None;
        self.composer_draft.tried_send = false;
        if let Some(delivery) = self.bot_ui.peer_delivery.take() {
            let error = if self.status == "Ready" || self.status == "Stopping…" {
                "The turn ended before the recipient confirmed delivery".into()
            } else {
                format!(
                    "The recipient did not confirm delivery. {}",
                    Self::peer_failure(&self.status)
                )
            };
            let _ = delivery.receipt.try_send(Err(error));
        }
        if let Some(origin) = self.composer_draft.pending_origin().cloned() {
            self.finish_composer_submission(&origin, cx);
        }
    }
    pub(super) fn turn_updates_closed(
        &mut self,
        generation: u64,
        message_id: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        // The sender can disappear while unwinding, without a final Update.
        // A superseded worker must never release the replacement turn's UI.
        if self.submission_generation != generation || !self.turn_in_flight() {
            return;
        }
        let follow_up = self
            .composer_draft
            .pending_origin()
            .filter(|id| Some(id.as_str()) != message_id)
            .cloned();
        if let Some(connection) = &self.turn.connection {
            connection.cancel.store(true, Ordering::Relaxed);
        }
        self.turn.state = TurnState::CheckingOutcome;
        self.close_input(cx);
        self.approvals.clear();
        self.questions.clear();
        self.status = "Checking the saved outcome…".into();
        self.transcript
            .update(cx, |view, cx| view.streaming(false, cx));
        self.refresh_submission_recovery(cx);
        self.check_detached_result(message_id.map(str::to_owned), follow_up, cx);
        cx.notify();
    }
    pub(super) fn begin_turn(&mut self, cx: &mut Context<Self>) {
        self.input
            .update(cx, input::Input::dismiss_prompt_suggestion);
        self.clear_sign_in();
        self.submission_generation = self.submission_generation.wrapping_add(1);
        if !self.summary.has_messages {
            self.composer_motion.capture(self.composer_anchor.get());
        }
        self.turn = Turn {
            state: TurnState::Running,
            ..Default::default()
        };
        self.summary.updated_at = vorkspace_core::time::now_ms();
        self.transcript.update(cx, |v, cx| v.streaming(true, cx));
        self.summary.has_messages = true;
    }
}
