//! Apply an admitted turn's updates to a conversation without owning execution.
use super::*;
use vorkspace_runtime::runtime::{
    ProviderBinding, TranscriptPatch, TurnOutcome, TurnSettlement, TurnTransition, Update,
};

pub(super) struct TurnProjection {
    pub(super) generation: u64,
    source_provider: String,
    source_provider_id: Option<String>,
    turn_model_id: Option<String>,
    pub(super) message_id: Option<String>,
}

impl TurnProjection {
    pub(super) fn new(
        generation: u64,
        source_provider: String,
        source_provider_id: Option<String>,
        turn_model_id: Option<String>,
    ) -> Self {
        Self {
            generation,
            source_provider,
            source_provider_id,
            turn_model_id,
            message_id: None,
        }
    }

    pub(super) fn apply(
        &mut self,
        this: &mut Conversation,
        mut update: Update,
        cx: &mut Context<Conversation>,
    ) {
        if this.submission_generation != self.generation {
            return;
        }
        let (accepted, settlement) = match std::mem::take(&mut update.transition) {
            TurnTransition::Progress => (false, None),
            TurnTransition::Reconnecting => {
                this.input_ready = false;
                if !this.is_stopping() {
                    this.turn_state = TurnState::Reconnecting;
                    this.status = update.status;
                    cx.notify();
                }
                return;
            }
            TurnTransition::StopFailed(error) => {
                if this.is_stopping() {
                    this.cancel.store(false, Ordering::Release);
                    this.turn_state = TurnState::Running;
                    this.notification_cancelled = false;
                    this.status = format!("Stop unconfirmed. Try Stop again. {error}");
                    cx.emit(SessionChanged::Turn);
                    cx.notify();
                }
                return;
            }
            TurnTransition::MessageAccepted(origin) => {
                this.accept_composer_submission(&origin, cx);
                self.message_id.get_or_insert(origin);
                (true, None)
            }
            TurnTransition::Settled(settlement) => (false, Some(settlement)),
        };
        let outcome = settlement.as_ref().map(|settlement| settlement.outcome);
        let finished = settlement.is_some();
        if finished && let Some(origin) = self.message_id.as_ref() {
            this.finish_composer_submission(origin, cx);
        }
        this.apply_peer_receipt(
            accepted || update.turn_ready || outcome == Some(TurnOutcome::Completed),
            update.input_result.as_ref(),
        );
        let stopping = this.is_stopping();
        // The final update settles accepted rows and storage.
        // Ignore streaming notifications after the user stops.
        if stopping && this.controls.is_none() && !finished && !accepted {
            return;
        }
        if let Some((from, to)) = update.committed_range {
            let current = this.loaded_history_revision.unwrap_or(from);
            if (from..=to).contains(&current)
                && let Ok(store) = this.store.try_lock()
            {
                store.observe_turn_tail(this.summary.id, from, to);
                this.loaded_history_revision = Some(to);
                this.transcript
                    .update(cx, |view, _| view.observe_turn_tail(from, to));
            } else {
                this.complete_history_requested = true;
            }
        }
        let source_selected = this.summary.provider == self.source_provider;
        if source_selected
            && this.summary.has_default_title()
            && let Some(title) = update.title.take()
        {
            this.rename(title, cx);
        }
        let new_requests = !update.approvals.is_empty() || !update.questions.is_empty();
        let inputs_changed = update.reconnected
            || (!stopping && new_requests)
            || !update.approvals_resolved.is_empty()
            || !update.questions_resolved.is_empty();
        let refresh_chrome = accepted
            || finished
            || inputs_changed
            || new_requests
            || update.input_result.is_some()
            || update.commands.is_some()
            || update.provider_turn_id.is_some()
            || !matches!(update.binding, ProviderBinding::Unchanged)
            || update.model.is_some()
            || update.configuration.is_some()
            || update
                .context
                .is_some_and(|context| this.context != Some(context))
            || update.metrics.is_some()
            || update.handoff_retired;
        if let Some(commands) = update.commands.take().filter(|_| source_selected)
            && let Some(completion) = &this.completion
        {
            completion.update(cx, |completion, cx| {
                completion.set_native_commands(commands, cx)
            });
        }
        let patch = std::mem::take(&mut update.transcript);
        Self::apply_transcript(
            this,
            patch,
            update.reconnected,
            stopping && this.controls.is_none(),
            cx,
        );
        self.apply_provider(this, &mut update, source_selected, cx);
        // Retain incoming requests until we know whether Stop succeeded.
        let input_was_ready = this.input_ready;
        let previous_status = std::mem::take(&mut this.status);
        Self::apply_inputs(
            this,
            update,
            stopping && this.controls.is_none(),
            finished,
            cx,
        );
        if stopping && !finished {
            this.status = "Stopping…".into();
        }
        if let Some(settlement) = settlement {
            self.apply_settlement(this, settlement, stopping, cx);
        } else if inputs_changed {
            cx.emit(SessionChanged::Attention);
        }
        // Transcript patches already notify their own visible surface.
        if refresh_chrome || this.input_ready != input_was_ready || this.status != previous_status {
            cx.notify();
        }
    }

    fn apply_transcript(
        this: &mut Conversation,
        patch: TranscriptPatch,
        snapshot: bool,
        stopping: bool,
        cx: &mut Context<Conversation>,
    ) {
        if stopping || !matches!(patch, TranscriptPatch::Unchanged) {
            this.transcript.update(cx, |view, cx| {
                if let TranscriptPatch::Tail { start, rows } = patch {
                    let origin = view.storage_origin().unwrap_or_default();
                    let local = start.saturating_sub(origin);
                    if local <= view.source_rows().len() {
                        if snapshot {
                            view.resume_at(local);
                        }
                        view.patch_live(
                            local,
                            rows.into_iter().skip(origin.saturating_sub(start)),
                            cx,
                        );
                    } else {
                        this.loaded_history_revision = None;
                        this.complete_history_requested = true;
                    }
                }
                if stopping {
                    view.stop_streaming(cx);
                }
            });
        }
    }

    fn apply_provider(
        &mut self,
        this: &mut Conversation,
        update: &mut Update,
        source_selected: bool,
        cx: &mut Context<Conversation>,
    ) {
        let source_provider = self.source_provider.as_str();
        if let Some(id) = update.provider_turn_id.take() {
            this.transcript
                .update(cx, |view, _| view.record_provider_turn(id));
        }
        if let ProviderBinding::Set(id) = std::mem::take(&mut update.binding) {
            if let Some(pending) = this.settings.pending_provider_switch.as_mut()
                && pending.from == source_provider
                && pending.provider_id == self.source_provider_id
            {
                pending.provider_id = id.clone();
            } else if source_selected && this.summary.provider_id == self.source_provider_id {
                this.summary.provider_id = id.clone();
            }
            self.source_provider_id = id;
        }
        let source_bound = source_selected && this.summary.provider_id == self.source_provider_id;
        if update.handoff_retired && source_bound {
            this.settings.pending_provider_switch = None;
            this.settings.handoff = None;
        }
        if let Some(configuration) = update.configuration.take() {
            if let Some(pending) = this.settings.pending_provider_switch.as_mut()
                && pending.from == source_provider
                && pending.provider_id == configuration.provider_id
            {
                configuration.patch.apply_to_switch(pending);
            } else if source_selected
                && this.settings.revision == configuration.revision
                && this.summary.provider_id == configuration.provider_id
            {
                configuration.patch.apply(&mut this.settings);
                this.model = this.settings.model.clone();
            }
        }
        if let Some(model) = update.model.take() {
            self.turn_model_id = Some(model.clone());
            let name: SharedString = this
                .catalog
                .iter()
                .find(|entry| source_selected && entry.id == model)
                .map(|entry| {
                    let name =
                        model_display_name(Kind::from_id(source_provider), &entry.id, &entry.name);
                    name.strip_prefix("Claude ")
                        .unwrap_or(&name)
                        .to_owned()
                        .into()
                })
                .unwrap_or_else(|| model_name(Kind::from_id(source_provider), Some(&model)));
            if source_selected {
                this.resolved_model = Some(model);
            }
            this.transcript
                .update(cx, |v, _| v.identity(source_provider, &name));
        }
        if let Some(context) = update.context.take().filter(|_| source_bound) {
            this.context = Some(context);
        }
        if let Some(metrics) = update.metrics.take() {
            this.transcript.update(cx, |v, _| v.metrics(metrics));
        }
    }

    fn apply_inputs(
        this: &mut Conversation,
        update: Update,
        stopping: bool,
        finished: bool,
        cx: &mut Context<Conversation>,
    ) {
        if update.reconnected {
            if this.turn_state == TurnState::Reconnecting {
                this.turn_state = TurnState::Running;
            }
            this.approvals.clear();
            this.questions
                .retain(|(card, _)| update.questions.iter().any(|q| q.id == card.read(cx).id()));
            this.input_ready = false;
        }
        if update.turn_ready && !stopping {
            this.input_ready = true;
        }
        if !stopping || finished {
            this.status = update.status;
        }
        if update.reconnected || finished || matches!(update.input_result, Some((_, Err(_)))) {
            this.load_composer(cx);
        }
        this.apply_receipts(update.input_result, cx);
        if !stopping {
            this.approvals
                .retain(|old| !update.approvals.iter().any(|a| a.id == old.id));
            this.approvals.extend(update.approvals);
        }
        for id in update.approvals_resolved {
            this.approvals.retain(|approval| approval.id != id);
        }
        for id in update.questions_resolved {
            this.questions.retain(|(card, _)| card.read(cx).id() != id);
        }
        for request in update.questions.into_iter().filter(|_| !stopping) {
            if let Some((card, _)) = this
                .questions
                .iter()
                .find(|(card, _)| card.read(cx).id() == request.id)
            {
                card.update(cx, |card, cx| card.refresh_question(request, cx));
            } else {
                Self::append_question(this, request, cx);
            }
        }
        if !finished && !this.approvals.is_empty() {
            this.status = "Waiting for approval".into();
        } else if !finished && !this.questions.is_empty() {
            this.status = "Waiting for your answer".into();
        }
    }

    fn append_question(
        this: &mut Conversation,
        request: vorkspace_core::agent::Question,
        cx: &mut Context<Conversation>,
    ) {
        let card = cx.new_entity(|cx| crate::composer::questions::QuestionCard::new(request, cx));
        let events = cx.subscribe(
            &card,
            |this, _, reply: &crate::composer::questions::Answered, cx| {
                if !this.can_answer()
                    || this
                        .questions
                        .front()
                        .is_none_or(|(card, _)| card.read(cx).id() != reply.id)
                {
                    return;
                }
                let decision = reply
                    .answers
                    .clone()
                    .map_or(Decision::Deny, Decision::Answer);
                if this.controls.as_ref().is_none_or(|controls| {
                    controls
                        .send(Control {
                            id: reply.id.clone(),
                            decision,
                        })
                        .is_err()
                }) {
                    this.status = "The provider is no longer waiting for this answer".into();
                    cx.notify();
                    return;
                }
                this.questions.pop_front();
                this.status = if !this.approvals.is_empty() {
                    "Waiting for approval"
                } else if !this.questions.is_empty() {
                    "Waiting for your answer"
                } else {
                    "Working…"
                }
                .into();
                cx.emit(SessionChanged::Attention);
                cx.notify();
            },
        );
        let keep_open = cx.subscribe(
            &card,
            |this, _, request: &crate::composer::questions::KeptOpen, cx| {
                if let Some(controls) = &this.controls {
                    let _ = controls.send(Control {
                        id: request.id.clone(),
                        decision: Decision::KeepOpen,
                    });
                }
                cx.emit(SessionChanged::Attention);
                cx.notify();
            },
        );
        this.questions.push_back((card, vec![events, keep_open]));
        this.status = "Waiting for your answer".into();
    }

    fn apply_settlement(
        &self,
        this: &mut Conversation,
        settlement: TurnSettlement,
        stopping: bool,
        cx: &mut Context<Conversation>,
    ) {
        let outcome = settlement.outcome;

        this.summary.updated_at = vorkspace_core::time::now_ms();
        this.turn_state = TurnState::Settled(outcome);

        this.sign_in = None;
        if !stopping && this.summary.provider == self.source_provider {
            if outcome == TurnOutcome::Failed {
                this.detect_sign_in(&self.source_provider);
            }
            if let Some(limit) = settlement.usage_limit {
                this.settings.usage_limit = Some(limit);
            }
            this.detect_usage_limit(cx);
        }
        let transcript = this.transcript.read(cx);
        if outcome != TurnOutcome::Completed
            && transcript.source_rows().is_empty()
            && transcript.storage_origin().unwrap_or_default() == 0
        {
            this.summary.has_messages = false;
        }
        // A refusal before the first provider acknowledgement has no row
        // in the transcript to explain it. Keep the reason with the input.
        if outcome == TurnOutcome::Failed
            && transcript.active_turn().is_none()
            && this.settings.usage_limit.is_none()
            && this.status != "Ready"
            && !this.status.is_empty()
        {
            this.composer_draft.refusal = Some(this.status.clone());
        }
        this.close_input(cx);
        this.approvals.clear();
        this.questions.clear();
        this.controls = None;
        this.refresh_submission_recovery(cx);
        this.transcript.update(cx, |v, cx| v.streaming(false, cx));
        let model_id = self.turn_model_id.clone();
        this.transcript.update(cx, |view, _| {
            if let Some(turn) = view.active_turn()
                && let Some(info) = view.turns.get_mut(&turn)
            {
                info.model_id = model_id;
            }
        });
        if std::mem::take(&mut this.complete_history_requested) || settlement.refresh_history {
            this.recover_history_in_place(cx);
        }
        cx.emit(SessionChanged::Settled);
    }
}
