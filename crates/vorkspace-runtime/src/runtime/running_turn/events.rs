use super::*;
impl RunningTurn {
    pub(super) fn events(
        &mut self,
        mut events: Vec<Event>,
        kind: Kind,
        visual_bridge: Option<&Server>,
    ) -> Result<(), String> {
        // Cancellation freezes the transcript, even while the native
        // provider drains its interrupt acknowledgement. A provider
        // completion already received in this batch must still be
        // durably recorded if Stop races with its final publication.
        let completion_already_received = events.iter().any(|event| matches!(event, Event::Done));
        let cancelling = self.cancel.load(Ordering::Acquire);
        if cancelling && !completion_already_received {
            events.retain(Event::is_receipt);
        }
        if self.turn_info.is_none() {
            // Never bind an empty provisional thread when setup fails.
            events.retain(|event| {
                !matches!(
                    event,
                    Event::SessionId(_) | Event::TurnId(_) | Event::Done | Event::Ready
                )
            });
        }
        let publications = visual_bridge
            .filter(|_| !cancelling && self.turn_info.is_some())
            .map(|bridge| bridge.drain())
            .unwrap_or_default();
        if events.is_empty() && publications.is_empty() {
            // A long command can stay silent for minutes. Save what came before
            // it on schedule. The next publication reports a failed save.
            let now = Instant::now();
            if !cancelling && self.pending.due(false, now) {
                let _ = self.flush(now);
            }
            // The provider may be waiting for a queued app call and have
            // nothing else to say until the delayed prompt write succeeds.
            if self.update.opening_committed {
                let mut update = std::mem::take(&mut self.update);
                update.status = "Streaming…".into();
                self.publish(update)?;
            }
            return Ok(());
        }
        self.from = self.transcript.rows.len();
        self.update = Update {
            // A live input can flush a deferred opening before its events.
            opening_committed: self.update.opening_committed,
            status: "Streaming…".to_string(),
            ..Default::default()
        };
        self.context_changed = false;
        self.completed_batch = false;
        self.boundary = false;
        for event in events {
            match event {
                Event::Commands(discovered) => self.commands(discovered),
                Event::TurnId(id) => self.turn_id(id),
                Event::Ready => self.ready(),
                Event::InputAccepted(message) => self.input_accepted(message, kind)?,
                Event::InputDuringReply(message) => {
                    self.reply_end.get_or_insert(self.transcript.rows.len());
                    self.input_accepted(message, kind)?;
                }
                Event::InputStarted => self.next_reply(),
                Event::InputFailed {
                    id,
                    error,
                    uncertain,
                } => self.input_failed(id, error, uncertain)?,
                Event::BeginAssistant => self.begin_assistant(),
                Event::Text(text) => self.append_output("assistant", &text),
                Event::Reasoning(text) => self.append_output("reasoning", &text),
                Event::Tool(tool) => self.tool(*tool)?,
                Event::SessionId(id) => self.session_id(id),
                Event::Model(id) => self.model(id),
                Event::ConfigChanged(patch) => {
                    if self.config_changed(patch).is_err() {
                        self.update.status = "The CLI setting could not be saved.".into();
                    }
                }
                Event::Interjection {
                    text,
                    custom_type,
                    severity,
                } => self.interjection(text, custom_type, severity)?,
                Event::RequestUsage(usage) => {
                    if let Some((_, info)) = &mut self.turn_info {
                        info.billing.push(usage);
                    }
                }
                Event::ClaudeUsage { totals, turn } => {
                    if let (Some((_, info)), Some(writer)) =
                        (&mut self.turn_info, &mut self.pending.writer)
                    {
                        let thread = self.unsaved_session.as_deref().or(self
                            .submissions
                            .source
                            .provider_id
                            .as_deref());
                        // A rejected binding must never change another thread’s counters.
                        let mut unbound = None;
                        let previous = match thread {
                            Some(id) => {
                                let resumed = self.input.summary.provider_id.as_deref() == Some(id);
                                locked(&self.store)?.claude_totals(writer, id, resumed)?
                            }
                            None => &mut unbound,
                        };
                        info.record_claude_usage(previous, totals, turn);
                        self.update.metrics = info.metrics;
                    }
                }
                Event::Metrics(reading) => self.metrics(reading),
                Event::Context {
                    used,
                    window,
                    breakdown,
                } => self.context(used, window, breakdown),
                Event::Approval(approval) => self.approval(approval),
                Event::ApprovalResolved(id) => self.approval_resolved(id),
                Event::Question(question) => self.question(question),
                Event::QuestionResolved(id) => self.question_resolved(id),
                Event::Status(text) => self.status(text),
                Event::UsageLimited(limit) => self.usage_limited(limit),
                Event::Done => self.done(),
            }
        }
        if cancelling && !completion_already_received {
            return Ok(());
        }
        self.publish_events(publications)
    }
    fn commands(&mut self, discovered: Vec<provider::NativeCommand>) {
        self.update.commands = Some(discovered);
    }
    fn turn_id(&mut self, id: String) {
        if let Some((_, info)) = &mut self.turn_info {
            info.provider_turn_id = Some(id.clone());
        }
        self.update.provider_turn_id = Some(id);
    }
    fn ready(&mut self) {
        self.update.turn_ready = true;
        self.boundary = true;
    }
    fn input_accepted(&mut self, message: LiveInput, kind: Kind) -> Result<(), String> {
        let input = self
            .submissions
            .input
            .as_ref()
            .filter(|input| input.user_turn_id == message.id)
            .ok_or("Unexpected message acknowledgement")?;
        let authored = message.internal
            && ((self.bot.is_some() && bot::peers::presentation(&message.text).is_some())
                || bot::tasks::assignment_presentation(&message.text).is_some());
        let role = if authored { "bot-system" } else { "user" };
        let at = self.transcript.begin(role);
        self.from = self.from.min(at);
        self.transcript.append(&message.text);
        self.transcript.attach_files(&message.attachments);
        self.transcript.begin("assistant");
        let receipt = self.turn_info.as_ref().map(|(_, root)| TurnInfo {
            provider: root.provider.clone(),
            model: root.model.clone(),
            model_id: root.model_id.clone(),
            provider_turn_id: if kind == Kind::Claude {
                Some(provider::input_uuid(&message.id))
            } else {
                root.provider_turn_id.clone()
            },
            ..Default::default()
        });
        let recorded = self.pending.accept(
            &self.store,
            self.input.summary.id,
            at,
            &self.transcript,
            vorkspace_core::store::Prompt::LiveInput {
                input,
                receipt: receipt.as_ref(),
            },
            std::time::Instant::now(),
        );
        if recorded.is_ok() {
            self.submissions.input = None;
        } else {
            // The CLI acknowledgement is authoritative even if the transcript
            // changed. Settle delivery separately and retry only the display.
            self.pending.changed(at);
            self.submissions.confirm_input();
        }
        self.input_result(message.id, Ok(()));
        Ok(())
    }
    fn input_failed(&mut self, id: String, error: String, uncertain: bool) -> Result<(), String> {
        let _ = self.submissions.fail_input(&id, &error, uncertain);
        self.update.input_refused = !uncertain;
        self.input_result(id, Err(error));
        Ok(())
    }

    // Only one composer offer may be outstanding. Carry the most recent
    // outcome to the final update if Stop suppresses a streaming publication.
    fn input_result(&mut self, id: String, result: Result<(), String>) {
        self.last_input = Some((id, result));
        self.update.input_result = self.last_input.clone();
    }
    // Live prompts are already delivered and visible. The native start event
    // moves the output cursor past one of them. Nothing here dispatches work.
    fn next_reply(&mut self) {
        if let Some(at) = self.reply_end {
            self.reply_end = self
                .transcript
                .rows
                .iter()
                .enumerate()
                .skip(at + 1)
                .find(|(_, row)| row.first && row.is_prompt())
                .map(|(ix, _)| ix);
        }
    }

    fn output_end(&self) -> usize {
        self.reply_end.unwrap_or(self.transcript.rows.len())
    }

    fn begin_output(&mut self, role: &str) -> usize {
        let at = self.transcript.begin_at(self.output_end(), role);
        if let Some(end) = &mut self.reply_end {
            *end += 1;
        }
        self.from = self.from.min(at);
        self.pending.changed(at);
        at
    }

    fn begin_assistant(&mut self) {
        if self.transcript.rows[..self.output_end()]
            .last()
            .is_none_or(|r| r.role != "assistant" || !r.text.is_empty())
        {
            self.begin_output("assistant");
        }
    }

    fn append_output(&mut self, role: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let end = self.output_end();
        let at = if self.transcript.rows[..end]
            .last()
            .is_some_and(|row| row.role == role)
        {
            end - 1
        } else {
            self.begin_output(role)
        };
        let last = self.transcript.append_at(at, text);
        if let Some(end) = &mut self.reply_end {
            *end = last + 1;
        }
        self.from = self.from.min(at);
        self.pending.changed(at);
    }

    fn tool(&mut self, tool: ToolCall) -> Result<(), String> {
        if tool.is_compaction() {
            self.update.status = if tool.state == ToolState::Running {
                "Compacting context…"
            } else {
                "Working…"
            }
            .into();
        }
        let ix = if let Some(&ix) = self.tool_rows.get(&tool.id) {
            ix
        } else {
            let ix = self.begin_output("tool");
            self.tool_rows.insert(tool.id.clone(), ix);
            ix
        };
        self.transcript.rows[ix].text = serde_json::to_string(&tool).map_err(|e| e.to_string())?;
        self.from = self.from.min(ix);
        self.pending.changed(ix);
        Ok(())
    }
    pub(super) fn session_id(&mut self, id: String) {
        if self.submissions.source.provider_id.as_ref() == Some(&id) {
            return;
        }
        let saved = locked(&self.store).and_then(|store| {
            store.record_provider_session(&self.submissions.source, &id, self.bot.is_some())
        });
        self.unsaved_session = None;
        match saved {
            Ok(true) => {
                self.binding = ProviderBinding::Set(Some(id.clone()));
                self.update.binding = self.binding.clone();
                if self.bot.is_some() {
                    self.context = Usage::default();
                    self.context_changed = true;
                    self.provider_reset = true;
                }
                self.submissions.source.provider_id = Some(id);
            }
            // The user selected a different owner. Late feedback cannot replace it.
            Ok(false) => {}
            Err(_) => self.unsaved_session = Some(id),
        }
    }
    fn model(&mut self, id: String) {
        if !id.trim().is_empty() {
            if let Some((_, info)) = &mut self.turn_info {
                if info.model_id.is_none() {
                    info.model_id = Some(id.clone());
                }
            } else {
                self.reported_model = Some(id.clone());
            }
        }
        self.update.model = Some(id);
    }
    fn config_changed(&mut self, patch: ConfigurationPatch) -> Result<(), String> {
        if patch.model.is_some() {
            self.update.model = patch.model.clone();
        }
        let source = &self.submissions.source;
        if locked(&self.store)?.record_provider_configuration(source, &patch)? {
            let saved = ProviderConfiguration {
                revision: self.submissions.source.revision,
                provider_id: self.submissions.source.provider_id.clone(),
                patch,
            };
            saved.clone().merge_into(&mut self.configuration);
            saved.merge_into(&mut self.update.configuration);
        }
        Ok(())
    }
    fn interjection(
        &mut self,
        text: String,
        custom_type: String,
        severity: Option<String>,
    ) -> Result<(), String> {
        let note = vorkspace_core::transcript::Interjection {
            text,
            custom_type,
            severity,
        };
        self.begin_output("interjection");
        self.append_output(
            "interjection",
            &serde_json::to_string(&note).map_err(|e| e.to_string())?,
        );
        self.boundary = true;
        Ok(())
    }
    fn metrics(&mut self, reading: TurnMetrics) {
        if let Some((_, info)) = &mut self.turn_info {
            info.metrics = Some(reading);
        }
        self.update.metrics = Some(reading);
    }
    fn context(
        &mut self,
        used: Option<u64>,
        window: Option<u64>,
        breakdown: Option<Box<vorkspace_core::context::Breakdown>>,
    ) {
        self.context.merge(used, window);
        if let Some((_, info)) = &mut self.turn_info {
            // A window-only event completes the preceding message reading.
            if used.is_some() {
                info.context_breakdown = breakdown;
            }
            self.update
                .context_breakdown
                .clone_from(&info.context_breakdown);
        }
        self.context_changed = true;
        self.pending.context_changed();
    }
    fn approval(&mut self, approval: Approval) {
        self.update.status = "Waiting for approval".into();
        self.update
            .approvals_resolved
            .retain(|id| id != &approval.id);
        self.update.approvals.retain(|a| a.id != approval.id);
        self.update.approvals.push(approval);
        self.boundary = true;
    }
    fn approval_resolved(&mut self, id: String) {
        self.update.approvals.retain(|a| a.id != id);
        if self.update.approvals.is_empty() && self.update.status == "Waiting for approval" {
            self.update.status = "Streaming…".into();
        }
        self.update.approvals_resolved.push(id);
        self.boundary = true;
    }
    fn question(&mut self, question: Question) {
        self.update.status = "Waiting for your answer".into();
        self.update
            .questions_resolved
            .retain(|id| id != &question.id);
        self.update.questions.retain(|q| q.id != question.id);
        self.update.questions.push(question);
        self.boundary = true;
    }
    fn question_resolved(&mut self, id: String) {
        self.update.questions.retain(|q| q.id != id);
        if self.update.questions.is_empty() && self.update.status == "Waiting for your answer" {
            self.update.status = "Streaming…".into();
        }
        self.update.questions_resolved.push(id);
        self.boundary = true;
    }
    fn status(&mut self, text: String) {
        self.update.status = text;
    }
    fn usage_limited(&mut self, limit: Limit) {
        self.usage_limit = Some(limit);
    }
    fn done(&mut self) {
        self.completed_batch = true;
        self.update.status = "Ready".into();
        self.boundary = true;
    }
    fn publish_events(&mut self, publications: Vec<Publication>) -> Result<(), String> {
        for publication in &publications {
            let document =
                serde_json::to_string(&publication.document).map_err(|e| e.to_string())?;
            self.begin_output("visual");
            self.append_output("visual", &document);
            self.boundary = true;
        }
        let now = Instant::now();
        let saved = if self.pending.due(self.boundary, now) {
            self.flush(now)
        } else {
            Ok(())
        };
        if self.completed_batch {
            self.provider_completed = true;
        }
        let mut update = std::mem::take(&mut self.update);
        if saved.is_err() {
            update.status = "Local history save pending…".into();
        }
        update.transcript = TranscriptPatch::tail(
            self.base + self.from,
            self.transcript.rows[self.from..].to_vec(),
        );
        update.context = self.context_changed.then_some(self.context);
        let publication_result = publish(&self.tx, &self.cancel, update);
        // A tool succeeds only after both durable storage and the live
        // transcript update have accepted the visual.
        for publication in publications {
            let result = saved.as_ref().and(publication_result.as_ref()).map(|_| {
                serde_json::json!({"id":publication.document.id,"title":publication.document.title,"saved":true})
            }).map_err(Clone::clone);
            let _ = publication.reply.send(result);
        }
        publication_result
    }
}
