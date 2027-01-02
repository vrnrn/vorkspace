//! Loading a session's history into the view and refreshing it when stale.
use super::*;

impl Conversation {
    pub(crate) fn load(&mut self, cx: &mut Context<Self>) {
        self.load_history(false, cx);
    }

    /// Explicit history actions may require older rows. Sending does not.
    pub(crate) fn load_complete(&mut self, cx: &mut Context<Self>) {
        self.load_history(true, cx);
    }

    fn load_history(&mut self, complete: bool, cx: &mut Context<Self>) {
        if self.turn_in_flight() {
            self.complete_history_requested |= complete;
            return;
        }
        if self.history_unloaded {
            self.complete_history_requested |= complete && self.history_loading();
            self.reload_history(complete, cx);
            return;
        }
        if self.history_partial {
            if complete {
                if let Some(search) = self
                    .transcript
                    .update(cx, |view, _| view.take_storage_search())
                {
                    self.pending_search = Some(search);
                }
                self.history_unloaded = true;
                self.reload_history(true, cx);
            } else {
                self.refresh_if_stale(cx);
            }
            return;
        }
        if self.history_loading() {
            self.complete_history_requested |= complete && !self.loaded;
            return;
        }
        if self.loaded {
            self.refresh_if_stale(cx);
            return;
        }
        self.history_read = history::ReadState::Reading;
        let store = self.store.clone();
        let id = self.summary.id;
        let bot = self.settings.bot.is_some();
        let paged = !complete && (!bot || self.allow_storage_paging);
        let recovery_epoch = self.submission_recovery_epoch;
        let work = cx.background_executor().spawn(async move {
            let history::InitialRead {
                rows,
                settings,
                revision,
            } = history::InitialRead::read(&store, id, paged);
            let interrupted = rows.as_ref().is_ok_and(history::InitialRows::interrupted)
                && locked(&store)
                    .and_then(|s| s.last_send_interrupted(id))
                    .unwrap_or(false);
            (
                rows.map(|rows| rows.prepare(None)),
                settings,
                locked(&store).and_then(|s| {
                    if bot && !s.session(id)?.is_some_and(|s| s.provider_id.is_some()) {
                        Ok(None)
                    } else {
                        s.context_usage(id)
                    }
                }),
                locked(&store).and_then(|s| s.session_submission_recovery(id)),
                revision,
                interrupted,
            )
        });
        cx.spawn(async move |this, cx| {
            let (result, settings, context, unconfirmed, rev, interrupted) = work.await;
            let _ = this.update(cx, |this, cx| {
                let complete_requested = std::mem::take(&mut this.complete_history_requested);
                this.history_read = history::ReadState::Idle;
                this.context = context.ok().flatten();
                if this.submission_recovery_epoch == recovery_epoch
                    && let Ok(receipt) = unconfirmed
                {
                    this.unconfirmed_submission = receipt;
                }
                let settings = match settings {
                    Ok(saved) => saved,
                    Err(error) => {
                        this.history_load_failed(error, cx);
                        if !bot {
                            this.reattach_turn(cx);
                        }
                        return;
                    }
                };
                if let Some(settings) = settings
                    && settings.revision >= this.settings.revision
                {
                    this.initial_model = None;
                    let bot = this.settings.bot.take();
                    this.settings = settings;
                    this.settings.bot = bot;
                }
                // The CLI resumes from its verified session. An unreadable display
                // page must not strand Send, the composer or active approvals.
                this.loaded = true;
                match result {
                    Ok(history) => {
                        this.loaded_history_revision = Some(rev);
                        if this.turn.state == TurnState::Idle
                            && this.submission_recovery_epoch == recovery_epoch
                        {
                            this.turn.interrupted_revision = interrupted.then_some(rev);
                        }
                        match history {
                            history::InitialHistory::Complete(history, turns) => {
                                this.transcript.update(cx, |v, cx| {
                                    v.turns = turns;
                                    v.install_prepared_history(history, cx);
                                })
                            }
                            history::InitialHistory::Window(page, prepared) => {
                                this.history_partial = true;
                                this.transcript.update(cx, |v, cx| {
                                    v.install_storage_history(
                                        *page,
                                        prepared,
                                        this.store.clone(),
                                        id,
                                        cx,
                                    )
                                });
                            }
                        }
                        this.status = "Ready".into();
                        this.refresh_catalog(cx);
                        if let Some((row, query)) = this.pending_search.take() {
                            this.reveal_search(row, query, cx);
                        }
                        if this.history_partial && complete_requested {
                            this.load_complete(cx);
                        }
                    }
                    Err(error) => this.history_load_failed(error, cx),
                }
                if !bot {
                    this.reattach_turn(cx);
                }
                this.notify_history_loaded(cx);
            });
        })
        .detach();
    }
    pub(crate) fn refresh_if_stale(&mut self, cx: &mut Context<Self>) {
        self.refresh_history(false, cx);
    }

    // If the last frame was lost, resolve this exact message from its
    // durable outcome. Another message in the same chat proves nothing.
    pub(super) fn check_detached_result(
        &mut self,
        message: Option<String>,
        follow_up: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let id = self.summary.id;
        let generation = self.submission_generation;
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store).ok()?;
            let session = store.session(id).ok()??;
            let receipt = |message: String| {
                store
                    .local_submission_by_message(id, &message)
                    .ok()
                    .flatten()
                    .map(|(row, _)| row)
            };
            Some((
                session,
                message.and_then(receipt),
                follow_up.and_then(receipt),
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.submission_generation != generation
                    || this.turn.state != TurnState::CheckingOutcome
                {
                    return;
                }
                this.turn.state = TurnState::Unconfirmed;
                this.status = UNCONFIRMED_TURN.into();
                if let Some((session, receipt, follow_up)) = result {
                    if this.summary.provider == session.provider && this.summary.cwd == session.cwd
                    {
                        if this.summary.provider_id != session.provider_id {
                            this.context = None;
                        }
                        this.summary.provider_id = session.provider_id;
                        this.summary.has_messages = session.has_messages;
                        if this.summary.has_default_title() {
                            this.summary.title = session.title;
                        }
                    }
                    if let Some(input) = follow_up
                        && matches!(input.outcome.as_deref(), Some("completed" | "interrupted"))
                    {
                        this.accept_composer_submission(&input.user_turn_id, cx);
                    }
                    if let Some(receipt) = receipt {
                        this.apply_detached_receipt(receipt, cx);
                    }
                }
                cx.emit(SessionChanged::Settled);
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_detached_receipt(
        &mut self,
        receipt: vorkspace_core::store::SubmissionReceipt,
        cx: &mut Context<Self>,
    ) {
        let outcome = match receipt.outcome.as_deref() {
            Some("completed") => TurnOutcome::Completed,
            Some("interrupted" | "failed") if receipt.error.as_deref() == Some("Stopped") => {
                TurnOutcome::Cancelled
            }
            Some("interrupted" | "failed") => TurnOutcome::Failed,
            _ => return,
        };
        if receipt.outcome.as_deref() != Some("failed") {
            self.accept_composer_submission(&receipt.user_turn_id, cx);
        }
        // A live follow-up may have been refused after the previous
        // window closed and before this observer could attach.
        self.load_composer(cx);
        self.turn.state = TurnState::Settled(outcome);
        self.status = receipt.error.unwrap_or_else(|| "Ready".into());
        self.clear_sign_in();
        if outcome == TurnOutcome::Failed && self.settings.pending_provider_switch.is_none() {
            self.detect_sign_in(cx);
            self.detect_usage_limit(cx);
        }
        self.recover_history_in_place(cx);
    }

    pub(super) fn recover_history_in_place(&mut self, cx: &mut Context<Self>) {
        self.refresh_history(true, cx);
    }

    fn refresh_history(&mut self, recovering: bool, cx: &mut Context<Self>) {
        if !self.loaded {
            self.load_history(recovering, cx);
            return;
        }
        if self.history_loading()
            || self.turn_in_flight()
            || self.turn.state == TurnState::Unconfirmed
        {
            return;
        }
        // A Bot's window is refreshed when a cursor or mutation guard detects a
        // change. Its cards and reports arrive through their own path.
        if self.history_partial && !recovering && self.settings.bot.is_some() {
            return;
        }
        if self.history_unloaded {
            self.reload_history(false, cx);
            return;
        }

        if recovering {
            self.history_read = history::ReadState::Reading;
        }
        let id = self.summary.id;
        let store = self.store.clone();
        let current_rev = self.loaded_history_revision;
        let submission = self.submission_generation;
        let partial = self.history_partial;
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store)?;
            let rev = store.session_history_revision(id).unwrap_or(0);
            if !recovering && current_rev == Some(rev) {
                return Ok::<_, String>(None);
            }
            let history = store.load_local_history(id)?;
            let binding = history
                .binding
                .filter(|_| recovering)
                .map(|binding| (binding.provider, binding.provider_id));
            drop(store);
            Ok(Some((
                crate::transcript::PreparedHistory::new(history.transcript.rows),
                history.turns,
                history.revision,
                binding,
            )))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                // Focus can start this read just before another turn, history
                // restore or refresh takes ownership of the visible transcript.
                if this.submission_generation != submission
                    || this.loaded_history_revision != current_rev
                    || (this.history_loading() && !recovering)
                    || this.history_unloaded
                    || this.history_partial != partial
                    || this.turn_in_flight()
                {
                    return;
                }
                if recovering {
                    this.history_read = history::ReadState::Idle;
                    if let Err(error) = &result {
                        this.status = format!("Could not refresh saved history: {error}");
                        cx.notify();
                    }
                }
                if let Ok(Some((history, turns, rev, binding))) = result {
                    if let Some((provider, binding)) = binding
                        && this.summary.provider == provider
                    {
                        this.summary.provider_id = binding;
                    }
                    this.transcript.update(cx, |view, cx| {
                        view.turns = turns;
                        // Keep the existing rows, reading anchor and opened
                        // pages while applying the authoritative snapshot.
                        if partial {
                            view.complete_storage_history(history, cx);
                        } else {
                            view.install_prepared_history(history, cx);
                        }
                    });
                    this.history_partial = false;
                    this.loaded_history_revision = Some(rev);
                    this.history_status_ready();
                    this.notify_history_loaded(cx);
                }
            });
        })
        .detach();
    }
}
