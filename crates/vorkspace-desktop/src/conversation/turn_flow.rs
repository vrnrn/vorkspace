//! Submitting prompts and receiving a turn's updates.
use super::*;
use vorkspace_core::agent::LiveInput;

enum PromptSource {
    Composer { origin: String, plan: bool },
    Direct,
    Internal(u8),
    Habit(String),
}
impl Conversation {
    pub(super) fn execution_provider(&self) -> Result<Kind, String> {
        Kind::require(&self.summary.provider)
    }
    pub(super) fn send(&mut self, cx: &mut Context<Self>) {
        if self.composer_draft.submitting() {
            self.persist_composer(cx);
            return;
        }
        let kind = match self.execution_provider() {
            Ok(kind) => kind,
            Err(error) => {
                self.status = error;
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
        self.live_delivery_available(kind, cx)
    }

    fn live_delivery_available(&self, kind: Kind, cx: &vorkui::App) -> Result<(), &'static str> {
        if self.turn_state == TurnState::CheckingOutcome {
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
        if !self.responding() || !self.input_ready || self.controls.is_none() {
            return Err("Waiting for the agent to accept messages.");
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
        self.controls.as_ref().is_some_and(|controls| {
            controls
                .send(Control {
                    id: message.id.clone(),
                    decision: Decision::Send(message),
                })
                .is_ok()
        })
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
        let id = if self.turn_in_flight() {
            if self.settings.pending_provider_switch.is_some() {
                return Err("The recipient is changing providers".into());
            }
            self.live_delivery_available(kind, cx)?;
            let id = vorkspace_core::bot::new_id();
            if !self.offer_live_input(LiveInput {
                id: id.clone(),
                text: prompt,
                attachments: Vec::new(),
                internal: true,
                peer_hop: hop,
            }) {
                return Err("The recipient turn ended before sending".into());
            }
            Some(id)
        } else {
            if !self.loaded {
                return Err("The recipient conversation is still loading".into());
            }
            if !self.launch_turn(prompt, PromptSource::Internal(hop), cx) {
                return Err(self.status.clone());
            }
            None
        };
        self.bot_ui.peer_delivery = Some(super::bot::PeerDelivery {
            live_id: id,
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
        if let Some(completion) = &self.completion {
            completion.update(cx, |completion, cx| completion.dismiss(cx));
        }
        let Some(origin) = self.prepare_composer_submission(cx) else {
            return false;
        };
        self.composer_draft.refusal = None;
        self.composer_draft.tried_send = false;
        let launched = if self.turn_in_flight() {
            self.send_live(prompt, origin.clone(), cx)
        } else {
            self.launch_turn(
                prompt,
                PromptSource::Composer {
                    origin: origin.clone(),
                    plan,
                },
                cx,
            )
        };
        if !launched {
            self.finish_composer_submission(&origin, cx);
            self.composer_draft.refusal = Some(self.status.clone());
        }
        launched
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
        self.cancel = admission.cancel_handle();
        let summary = self.summary.clone();
        let mut settings = self.settings.clone();
        settings.peer_hop = 0;
        let message_id = match source {
            PromptSource::Composer { origin, plan } => {
                settings.plan |= plan;
                settings.attachments.clone_from(&self.attachments);
                origin
            }
            PromptSource::Habit(id) => {
                settings.habit_run_id = Some(id.clone());
                settings.internal_message = true;
                settings.attachments.clear();
                id
            }
            PromptSource::Internal(hop) => {
                settings.internal_message = true;
                settings.attachments.clear();
                settings.peer_hop = hop;
                vorkspace_core::session::new_id()
            }
            PromptSource::Direct => vorkspace_core::session::new_id(),
        };
        self.prepare_turn_settings(&mut settings, &model_label, cx);
        self.turn_access = Some(if settings.plan {
            AccessMode::ReadOnly
        } else {
            settings.access
        });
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
        self.controls = Some(admission.launch(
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
        ));
        cx.emit(SessionChanged::Turn);
        cx.notify();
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
                .or(self.model.clone()),
            started_at: Some(vorkspace_core::time::now_ms()),
            ..Default::default()
        });
        settings.disable_claude_hooks = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_some_and(|p| !p.claude_hooks);
        settings.model = self.model.clone();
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
                self.composer_draft.refusal = Some(error);
                self.refresh_submission_recovery(cx);
            }
            Err(_) => {}
        }
    }

    pub(super) fn close_input(&mut self, cx: &mut Context<Self>) {
        self.turn_access = None;
        self.composer_draft.tried_send = false;
        self.input_ready = false;
        if let Some(delivery) = self.bot_ui.peer_delivery.take() {
            let error = if self.status == "Ready" || self.status == "Stopping…" {
                "The turn ended before the recipient confirmed delivery".into()
            } else {
                format!("The recipient did not confirm delivery. {}", self.status)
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
        self.cancel.store(true, Ordering::Relaxed);
        self.turn_state = TurnState::CheckingOutcome;
        self.close_input(cx);
        self.approvals.clear();
        self.questions.clear();
        self.controls = None;
        self.status = "Checking the saved outcome…".into();
        self.transcript
            .update(cx, |view, cx| view.streaming(false, cx));
        self.refresh_submission_recovery(cx);
        self.check_detached_result(message_id.map(str::to_owned), follow_up, cx);
        cx.notify();
    }
    pub(super) fn begin_turn(&mut self, cx: &mut Context<Self>) {
        self.sign_in = None;
        self.submission_generation = self.submission_generation.wrapping_add(1);
        if !self.summary.has_messages {
            self.composer_motion.capture(self.composer_anchor.get());
        }
        self.turn_state = TurnState::Running;
        self.notification_cancelled = false;
        self.input_ready = false;
        self.summary.updated_at = vorkspace_core::time::now_ms();
        self.transcript.update(cx, |v, cx| v.streaming(true, cx));
        self.summary.has_messages = true;
    }
}
