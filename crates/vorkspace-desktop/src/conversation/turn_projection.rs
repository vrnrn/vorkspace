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

#[cfg(test)]
impl Conversation {
    pub(crate) fn project_inbox_update(&mut self, update: Update, cx: &mut Context<Self>) {
        TurnProjection::new(
            self.submission_generation,
            self.summary.provider.clone(),
            self.summary.provider_id.clone(),
            None,
        )
        .apply(self, update, cx);
    }

    pub(crate) fn inbox_fixture(
        &mut self,
        cx: &mut Context<Self>,
    ) -> std::sync::mpsc::Receiver<Control> {
        self.inbox_with_deadline(None, cx)
    }

    pub(crate) fn inbox_with_deadline(
        &mut self,
        auto_resolve_at: Option<u64>,
        cx: &mut Context<Self>,
    ) -> std::sync::mpsc::Receiver<Control> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.set_running_for_test(true);
        self.turn.connect_for_test(tx);
        self.approvals.clear();
        self.questions.clear();
        self.approvals.push_back(Approval {
            id: "run".into(),
            title: "Run the regression suite".into(),
            detail: "cargo nextest run --cargo-profile verify -p vorkspace-desktop".into(),
            can_remember: false,
        });
        TurnProjection::append_question(
            self,
            vorkspace_core::agent::Question {
                id: "coverage".into(),
                title: "Which releases should we support?".into(),
                auto_resolve_at,
                items: vec![vorkspace_core::agent::QuestionItem {
                    id: "targets".into(),
                    prompt: "Select the macOS versions for the release checks.".into(),
                    multiple: false,
                    allow_custom: true,
                    options: ["Current release", "Last two releases"]
                        .into_iter()
                        .map(|label| vorkspace_core::agent::QuestionOption {
                            id: label.into(),
                            label: label.into(),
                            description: String::new(),
                        })
                        .collect(),
                }],
            },
            cx,
        );
        cx.emit(SessionChanged::Attention);
        cx.notify();
        rx
    }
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
                this.turn.set_ready(false);
                if !this.is_stopping() {
                    if this.turn.state != TurnState::Reconnecting && this.needs_approval() {
                        // Home subscribes to session events. Remove actionable
                        // controls while waiting for the runner's snapshot.
                        cx.emit(SessionChanged::Attention);
                    }
                    this.turn.state = TurnState::Reconnecting;
                    this.status = update.status;
                    cx.notify();
                }
                return;
            }
            TurnTransition::StopFailed(error) => {
                if this.turn.stop_failed() {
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
        let stopped_locally = stopping && !this.turn.connected();
        // The final update settles accepted rows and storage.
        // Ignore streaming notifications after the user stops.
        if stopped_locally && !finished && !accepted {
            return;
        }
        if let Some((from, to)) = update.committed_range {
            let current = this.loaded_history_revision.unwrap_or(from);
            if (from..=to).contains(&current)
                && let Ok(store) = this.store.try_lock()
            {
                store.observe_turn_tail(this.summary.id, from, to);
                this.loaded_history_revision = Some(to);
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
        // The runner clears a main Bot question in the same transaction as
        // the accepted human message. Refresh Home now, even while the Bot
        // is busy, so its next tool call can use the newly supplied answer.
        let bot_input_accepted = this.settings.bot.is_some()
            && (accepted || matches!(&update.input_result, Some((_, Ok(_)))));
        if bot_input_accepted {
            // A live steer can replace the starting message, including in a reconnect snapshot.
            if let Some((message, Ok(()))) = &update.input_result {
                this.turn.accepted_bot_message = Some(message.clone());
            } else if update.accepted_input.is_some() {
                this.turn.accepted_bot_message = update.accepted_input.take();
            } else if this.turn.accepted_bot_message.is_none() {
                this.turn.accepted_bot_message.clone_from(&self.message_id);
            }
        }
        let inputs_changed = bot_input_accepted
            || update.reconnected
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
            || update.context_breakdown.is_some()
            || update.metrics.is_some()
            || update.handoff_retired;
        if let Some(commands) = update.commands.take().filter(|_| source_selected) {
            this.completion.update(cx, |completion, cx| {
                completion.set_native_commands(commands, cx)
            });
        }
        let patch = std::mem::take(&mut update.transcript);
        Self::apply_transcript(this, patch, update.reconnected, stopped_locally, cx);
        self.apply_provider(this, &mut update, source_selected, cx);
        // Retain incoming requests until we know whether Stop succeeded.
        let input_was_ready = this.turn.ready();
        let previous_status = std::mem::take(&mut this.status);
        Self::apply_inputs(this, update, stopped_locally, finished, cx);
        if stopping && !finished {
            this.status = "Stopping…".into();
        }
        if let Some(settlement) = settlement {
            self.apply_settlement(this, settlement, stopping, cx);
        } else if inputs_changed {
            cx.emit(SessionChanged::Attention);
        }
        // Transcript patches already notify their own visible surface.
        if refresh_chrome || this.turn.ready() != input_was_ready || this.status != previous_status
        {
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
                this.initial_model = None;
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
            this.transcript.update(cx, |view, _| {
                if let Some(turn) = view.active_turn() {
                    view.turns.entry(turn).or_default().context_breakdown =
                        update.context_breakdown.take();
                }
            });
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
            if this.turn.state == TurnState::Reconnecting {
                this.turn.state = TurnState::Running;
            }
            this.approvals.clear();
            this.questions
                .retain(|(card, _)| update.questions.iter().any(|q| q.id == card.read(cx).id()));
            this.turn.set_ready(false);
        }
        if update.turn_ready && !stopping {
            this.turn.set_ready(true);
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
            let index = this
                .questions
                .iter()
                .position(|(card, _)| card.read(cx).id() == request.id);
            if let Some(index) = index
                && this.questions[index]
                    .0
                    .read(cx)
                    .matches_request(&request, this.submission_generation)
            {
                let card = &this.questions[index].0;
                card.update(cx, |card, cx| card.refresh_question(request, cx));
            } else {
                if let Some(index) = index {
                    this.questions.remove(index);
                }
                Self::append_question(this, request, cx);
                if let Some(index) = index {
                    let replacement = this.questions.pop_back().expect("new question");
                    this.questions.insert(index, replacement);
                }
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
        let generation = this.submission_generation;
        let card = cx.new_entity(|cx| {
            crate::composer::questions::QuestionCard::new(request, cx).in_turn(generation)
        });
        let events = cx.subscribe(
            &card,
            move |this, source, reply: &crate::composer::questions::Answered, cx| {
                if this.submission_generation != generation
                    || !this.can_answer()
                    || this
                        .questions
                        .front()
                        .is_none_or(|(card, _)| *card != source || card.read(cx).id() != reply.id)
                {
                    return;
                }
                let decision = reply
                    .answers
                    .clone()
                    .map_or(Decision::Deny, Decision::Answer);
                if !this.turn.send(reply.id.clone(), decision) {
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
            move |this, source, request: &crate::composer::questions::KeptOpen, cx| {
                if this.submission_generation != generation
                    || !this.can_answer()
                    || !this
                        .questions
                        .iter()
                        .any(|(card, _)| *card == source && card.read(cx).id() == request.id)
                {
                    return;
                }
                this.turn.send(request.id.clone(), Decision::KeepOpen);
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
        // Inspecting a rejected follow-up says nothing about the enclosing turn.
        this.turn.details_scroll = None;
        this.turn.state = TurnState::Settled(outcome);

        this.clear_sign_in();
        if !stopping && this.summary.provider == self.source_provider {
            if outcome == TurnOutcome::Completed
                && let Some(text) = settlement.prompt_suggestion
                && self.source_provider == "claude"
                && this.summary.provider_id == self.source_provider_id
                && !this.settings.plan
                && this.assignment.is_none()
                && !this.attaching
                && this.attachments.is_empty()
                && !this.composer_draft.submitting()
            {
                this.input
                    .update(cx, |input, cx| input.suggest_prompt(text, cx));
            }
            if outcome == TurnOutcome::Failed {
                this.detect_sign_in(cx);
            }
            if let Some(limit) = settlement.usage_limit {
                this.settings.usage_limit = Some(limit);
            }
            this.detect_usage_limit(cx);
        }
        // Judge a refusal by what the CLI accepted, not by what was shown.
        this.return_offered(cx);
        let transcript = this.transcript.read(cx);
        if outcome != TurnOutcome::Completed
            && transcript.source_rows().is_empty()
            && transcript.storage_origin().unwrap_or_default() == 0
        {
            this.summary.has_messages = false;
        }
        // A refusal before the first provider acknowledgement has no row
        // in the transcript. Keep a quiet hint with the input.
        // An automatic report has its own retry state and must never label
        // an unrelated human draft as refused.
        if outcome == TurnOutcome::Failed
            && !this.turn.reporting
            && transcript.active_turn().is_none()
            && this.settings.usage_limit.is_none()
            && this.status != "Ready"
            && !this.status.is_empty()
        {
            this.composer_draft.refusal = Some(composer_draft::KEPT);
            this.composer_draft.reason = Some(this.status.clone());
        }
        this.close_input(cx);
        this.approvals.clear();
        this.questions.clear();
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

#[cfg(test)]
mod question_tests {
    use super::*;
    use crate::composer::questions::{Answered, KeptOpen};
    use std::sync::{Arc, Mutex, mpsc};
    use vorkspace_core::agent::{Question, QuestionItem, QuestionOption};
    use vorkspace_core::store::Store;
    use vorkui::TestAppContext;

    fn request() -> Question {
        Question {
            id: "reused-id".into(),
            title: "Choose coverage".into(),
            auto_resolve_at: None,
            items: vec![QuestionItem {
                id: "release".into(),
                prompt: "Which release?".into(),
                multiple: false,
                allow_custom: false,
                options: vec![QuestionOption {
                    id: "current".into(),
                    label: "Current".into(),
                    description: String::new(),
                }],
            }],
        }
    }

    fn conversation(cx: &mut TestAppContext) -> (Entity<Conversation>, mpsc::Receiver<Control>) {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/fixture").unwrap();
        let view = cx.new_entity(|cx| Conversation::new(summary, Arc::new(Mutex::new(store)), cx));
        let (tx, rx) = mpsc::channel();
        view.update(cx, |view, cx| {
            view.set_running_for_test(true);
            view.turn.connect_for_test(tx);
            TurnProjection::append_question(view, request(), cx);
        });
        (view, rx)
    }

    #[test]
    fn inspecting_a_rejected_follow_up_does_not_reveal_the_turn_failure() {
        let cx = &mut TestAppContext::new();
        let (view, _rx) = conversation(cx);
        view.update(cx, |view, cx| {
            view.composer_draft.refusal = Some(composer_draft::KEPT);
            view.composer_draft.reason = Some("Follow-up refused".into());
            view.turn.details_scroll = Some(Default::default());
            assert!(view.details_text(cx).is_some());
            view.project_inbox_update(
                Update {
                    status: "Different failure".into(),
                    transition: TurnTransition::settled(TurnOutcome::Failed),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.failure_reason(), Some("Different failure"));
            assert!(view.details_text(cx).is_none());
        });
    }

    #[test]
    fn accepted_bot_message_tracks_live_steers_through_settlement_only() {
        let cx = &mut TestAppContext::new();
        let (view, _rx) = conversation(cx);
        view.update(cx, |view, cx| {
            view.settings.bot = Some(
                vorkspace_core::bot::Bot::default()
                    .launch_context("/tmp".into(), "/fixture/bin".into()),
            );
            view.project_inbox_update(
                Update {
                    transition: TurnTransition::MessageAccepted("initial".into()),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.accepted_bot_message(), Some("initial"));
            let queued = vorkspace_core::bot::RequestOrigin {
                session: view.summary.id,
                message_id: "initial".into(),
            };
            assert!(view.owns_work_request(Some(&queued), cx));
            view.input
                .update(cx, |input, cx| input.set_text("Use ten frames".into(), cx));
            let pending = view.prepare_composer_submission(cx).unwrap();
            assert!(!view.owns_work_request(Some(&queued), cx));
            view.finish_composer_submission(&pending, cx);
            assert!(view.owns_work_request(Some(&queued), cx));
            let replacement = vorkspace_core::bot::RequestOrigin {
                message_id: "steer".into(),
                ..queued.clone()
            };
            for result in [Ok(()), Err("Refused".to_owned())] {
                let id = if result.is_ok() { "steer" } else { "refused" };
                view.project_inbox_update(
                    Update {
                        input_result: Some((id.into(), result)),
                        ..Default::default()
                    },
                    cx,
                );
                assert_eq!(view.accepted_bot_message(), Some("steer"));
                // A queued instruction from before the acknowledgement
                // cannot dispatch, even though it belongs to the same turn.
                assert!(!view.owns_work_request(Some(&queued), cx));
                assert!(view.owns_work_request(Some(&replacement), cx));
            }
            view.project_inbox_update(
                Update {
                    transition: TurnTransition::settled(TurnOutcome::Completed),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.turn_message_id(), None);
            assert_eq!(view.accepted_bot_message(), Some("steer"));
            view.begin_turn(cx);
            assert_eq!(view.accepted_bot_message(), None);
            // A reopened app starts from the runner's snapshot, where a later
            // refusal must not hide the message Chief is working on.
            view.project_inbox_update(
                Update {
                    reconnected: true,
                    transition: TurnTransition::MessageAccepted("initial".into()),
                    input_result: Some(("refused".into(), Err("Refused".into()))),
                    accepted_input: Some("steer".into()),
                    ..Default::default()
                },
                cx,
            );
            assert_eq!(view.accepted_bot_message(), Some("steer"));
            assert!(view.owns_work_request(Some(&replacement), cx));
        });
    }

    fn reconcile(view: &mut Conversation, request: Question, cx: &mut Context<Conversation>) {
        TurnProjection::apply_inputs(
            view,
            Update {
                reconnected: true,
                questions: vec![request],
                ..Default::default()
            },
            false,
            false,
            cx,
        );
    }

    #[test]
    fn reconnect_preserves_identical_form_and_retires_changed_form_before_queued_answers() {
        let cx = &mut TestAppContext::new();
        let (view, rx) = conversation(cx);
        let retired = view.update(cx, |view, cx| {
            let original = view.questions.front().unwrap().0.clone();
            reconcile(view, request(), cx);
            assert_eq!(view.questions.front().unwrap().0, original);
            original.update(cx, |_, cx| {
                cx.emit(Answered {
                    id: "reused-id".into(),
                    answers: Some(vec![vec!["Old answer".into()]]),
                });
                cx.emit(KeptOpen {
                    id: "reused-id".into(),
                });
            });
            let mut changed = request();
            changed.items[0].options[0].label = "Different release".into();
            reconcile(view, changed, cx);
            assert_ne!(view.questions.front().unwrap().0, original);
            original
        });
        cx.run_until_parked();
        retired.update(cx, |_, cx| {
            cx.emit(Answered {
                id: "reused-id".into(),
                answers: None,
            })
        });
        cx.run_until_parked();
        assert!(
            rx.try_recv().is_err(),
            "retired forms cannot send queued or late controls"
        );
        view.update(cx, |view, cx| {
            view.questions
                .front()
                .unwrap()
                .0
                .clone()
                .update(cx, |_, cx| {
                    cx.emit(Answered {
                        id: "reused-id".into(),
                        answers: Some(vec![vec!["Different release".into()]]),
                    });
                });
        });
        cx.run_until_parked();
        let answer = rx.try_recv().unwrap();
        assert!(
            matches!(answer.decision, Decision::Answer(values) if values == vec![vec!["Different release"]])
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_new_turn_rejects_the_old_form_before_replacing_its_reused_id() {
        let cx = &mut TestAppContext::new();
        let (view, rx) = conversation(cx);
        let original = view.update(cx, |view, cx| {
            let original = view.questions.front().unwrap().0.clone();
            view.submission_generation += 1;
            original.update(cx, |_, cx| {
                cx.emit(Answered {
                    id: "reused-id".into(),
                    answers: None,
                });
                cx.emit(KeptOpen {
                    id: "reused-id".into(),
                });
            });
            original
        });
        cx.run_until_parked();
        assert!(rx.try_recv().is_err());
        view.update(cx, |view, cx| {
            reconcile(view, request(), cx);
            assert_ne!(view.questions.front().unwrap().0, original);
        });
    }
}
