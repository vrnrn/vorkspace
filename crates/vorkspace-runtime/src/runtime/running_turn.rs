use super::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;
use vorkspace_core::{
    agent::LiveInput,
    agent::{Approval, ConfigurationPatch, Handoff, Question, TurnInfo, TurnMetrics},
    context::Usage,
    limit::Limit,
    tool::{ToolCall, ToolState},
    visual_bridge::{Publication, Server},
};
use vorkspace_core::{bot, process};
mod events;
mod habit_edits;
struct RunningTurn {
    input: TurnInput,
    transcript: Transcript,
    reply_end: Option<usize>,
    pending: PendingSave,
    pending_prompt: Option<Box<Settings>>,
    submissions: submissions::Submissions,
    provider_completed: bool,
    prompt_suggestion: Option<String>,
    last_input: Option<(String, Result<(), String>)>,
    binding: ProviderBinding,
    unsaved_session: Option<String>,
    provider_reset: bool,
    base: usize,
    turn_info: Option<(usize, TurnInfo)>,
    // A provider may resolve its default while opening the thread, before
    // accepting the prompt. Keep that identity scoped to this run.
    reported_model: Option<String>,
    bot_context: Option<BotContextReceipt>,
    bot: Option<BotContext>,
    habit_edits: Option<Box<habit_edits::Edits>>,
    discovery: Option<visual_discovery::Discovery>,
    handoff: Option<Handoff>,
    configuration: Option<ProviderConfiguration>,
    handoff_retired: bool,
    context: Usage,
    usage_limit: Option<Limit>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
    tool_rows: HashMap<String, usize>,
    update: Update,
    from: usize,
    context_changed: bool,
    completed_batch: bool,
    boundary: bool,
}
impl RunningTurn {
    fn publish(&self, update: Update) -> Result<(), String> {
        publish(&self.tx, &self.cancel, update)
    }
    fn flush(&mut self, now: Instant) -> Result<(), String> {
        if let Some(settings) = self.pending_prompt.take() {
            let title = self.prompt_title(&settings);
            if let Err(error) = self.save_prompt(&settings, title.as_deref()) {
                self.pending_prompt = Some(settings);
                return Err(error);
            }
            self.update.opening_committed = true;
        }
        self.pending.flush(
            &self.store,
            &self.submissions.source,
            &self.transcript,
            &self.context,
            now,
        )
    }
    fn new(
        mut input: TurnInput,
        store: Database,
        cancel: Arc<AtomicBool>,
        tx: async_channel::Sender<Update>,
    ) -> Self {
        let settings = &mut input.settings;
        Self {
            transcript: Transcript::default(),
            reply_end: None,
            pending: PendingSave::new(Instant::now()),
            pending_prompt: None,
            submissions: submissions::Submissions::new(store.clone(), &input.summary, settings),
            provider_completed: false,
            prompt_suggestion: None,
            last_input: None,
            binding: ProviderBinding::Unchanged,
            unsaved_session: None,
            provider_reset: false,
            base: 0,
            turn_info: None,
            reported_model: None,
            bot_context: None,
            bot: settings.bot.clone(),
            habit_edits: None,
            discovery: None,
            handoff: None,
            configuration: None,
            handoff_retired: false,
            context: Usage::default(),
            usage_limit: None,
            store,
            cancel,
            tx,
            input,
            tool_rows: Default::default(),
            update: Default::default(),
            from: 0,
            context_changed: false,
            completed_batch: false,
            boundary: false,
        }
    }
    fn check_running(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) {
            Err("Stopped".into())
        } else {
            Ok(())
        }
    }
    fn prepare_history(&mut self) -> Result<Kind, String> {
        self.check_running()?;
        let settings = &mut self.input.settings;
        let summary = &self.input.summary;
        let kind = Kind::require(&summary.provider)?;
        self.submissions
            .reserve_initial(&self.input.prompt, settings, &self.input.message_id)?;
        {
            let store = locked(&self.store)?;
            if !store.provider_source_current(&self.submissions.source)? {
                return Err(
                    "The conversation changed before this turn. Reopen it and retry.".into(),
                );
            }
            self.context = store.context_usage(summary.id)?.unwrap_or_default();
            let writer = store.start_turn_history(summary.id)?;
            self.base = writer.offset;
            self.pending.writer = Some(writer);
        }
        if kind == Kind::Claude {
            settings.native_prompt_id = Some(provider::input_uuid(&bot::new_id()));
        }
        Ok(kind)
    }
    fn stage_prompt(&mut self, settings: &Settings) -> (usize, TurnInfo) {
        let summary = &self.input.summary;
        let start = self.transcript.begin(if settings.internal_message {
            "bot-system"
        } else {
            "user"
        });
        if let Some(at) = settings
            .turn_model
            .as_ref()
            .and_then(|turn| turn.started_at)
        {
            self.transcript.rows[start].sent_at = Some(at);
        }
        let started_at = self.transcript.rows[start].sent_at;
        self.transcript.append(&self.input.prompt);
        let turn = self.transcript.rows.len();
        self.transcript.attach_files(&settings.attachments);
        let mut info = settings.turn_model.clone().unwrap_or_else(|| TurnInfo {
            provider: summary.provider.clone(),
            model_id: settings.model.clone(),
            ..Default::default()
        });
        if info.model_id.is_none() {
            info.model_id = settings
                .model
                .clone()
                .or_else(|| self.reported_model.take());
        }
        info.started_at = info.started_at.or(started_at);
        info.habit_output = None;
        if let Some(id) = &settings.native_prompt_id {
            info.provider_turn_id = Some(id.clone());
        }
        (turn, info)
    }

    fn prompt_title(&self, settings: &Settings) -> Option<String> {
        if self.bot.is_some() || settings.internal_message {
            return None;
        }
        self.input.summary.first_prompt_title(&self.input.prompt)
    }

    fn save_prompt(&mut self, settings: &Settings, title: Option<&str>) -> Result<(), String> {
        let (_, receipt) = self.turn_info.as_ref().ok_or("Missing turn details")?;
        self.pending.accept(
            &self.store,
            self.input.summary.id,
            0,
            &self.transcript,
            vorkspace_core::store::Prompt::Initial {
                source: &self.submissions.source,
                attempt: self.submissions.attempt()?,
                title,
                settings,
                receipt,
            },
            Instant::now(),
        )
    }

    fn record_prompt(&mut self, settings: &Settings, session: Option<&str>) -> Result<(), String> {
        self.turn_info = Some(self.stage_prompt(settings));
        self.transcript.begin("assistant");
        self.submissions.accepted();
        let title = self.prompt_title(settings);
        let recorded = self.save_prompt(settings, title.as_deref());
        if recorded.is_err() {
            // A busy database must not lose the acceptance, title or settings
            // on the next successful text checkpoint. Never resend to the CLI.
            self.pending_prompt = Some(Box::new(Settings {
                revision: settings.revision,
                plan: settings.plan,
                usage_limit: settings.usage_limit.clone(),
                internal_message: settings.internal_message,
                ..Default::default()
            }));
            self.pending.changed(0);
        }
        if let Some(id) = session {
            self.session_id(id.to_owned());
        }
        self.handoff = settings.handoff.clone();
        self.input
            .settings
            .pending_provider_switch
            .clone_from(&settings.pending_provider_switch);
        // The accepted opening already carried the recap, even if the CLI
        // exits before Ready. Settlement retries if this save is busy.
        let _ = self.retire_handoff();
        let update = Update {
            handoff_retired: self.handoff_retired,
            opening_committed: recorded.is_ok(),
            transition: TurnTransition::MessageAccepted(std::mem::take(&mut self.input.message_id)),
            transcript: TranscriptPatch::tail(self.base, self.transcript.rows.clone()),
            binding: self.binding.clone(),
            context: self.provider_reset.then_some(self.context),
            title,
            status: recorded
                .err()
                .map(|_| "Local history save pending…".into())
                .unwrap_or_else(|| "Connecting…".into()),
            ..Default::default()
        };
        self.publish(update)
    }
    fn retire_handoff(&mut self) -> Result<(), String> {
        if let Some(prepared) = self.handoff.as_ref().filter(|_| !self.handoff_retired) {
            self.handoff_retired = locked(&self.store)?.settle_local_provider_handoff(
                self.input.summary.id,
                &self.input.summary.provider,
                self.input.settings.pending_provider_switch.as_ref(),
                prepared,
            )?;
        }
        Ok(())
    }

    fn prepare_request(
        &mut self,
        kind: Kind,
        binary: PathBuf,
    ) -> Result<(Request, Option<Server>), String> {
        let settings = &mut self.input.settings;
        let summary = &self.input.summary;
        let folders = locked(&self.store)?.shared_folders()?;
        let folders = folders.available();
        locked(&self.store)?.bind_filesystem(summary, settings, folders)?;
        self.bot.clone_from(&settings.bot);
        if let Some(key) = settings.habit_run_id.as_deref()
            && let Some(bot) = &self.bot
        {
            self.habit_edits = habit_edits::Edits::for_run(bot, summary.id, key);
        }
        // These providers parse slash arguments themselves. App context before
        // the command would turn it into an ordinary message instead.
        let prompt = self.input.prompt.clone();
        let review = kind == Kind::Codex && settings.codex_review;
        let raw_native_command = review || provider::is_native_command(kind, &prompt);
        let prompt = if raw_native_command {
            // The next ordinary message can still carry the pending recap.
            settings.handoff = None;
            if kind == Kind::Claude {
                let habit = settings.habit_run_id.is_some();
                settings.claude_command_context =
                    settings.bot.as_ref().map(|bot| bot.command_context(habit));
            }
            prompt
        } else {
            // A provider can learn its outgoing thread ID between the GUI
            // selection and this send. Use the binding committed by that turn.
            if settings.pending_provider_switch.is_some() || settings.handoff.is_some() {
                let saved = locked(&self.store)?
                    .agent_preferences(summary.id)?
                    .ok_or("No saved provider settings.")?;
                settings.pending_provider_switch = saved.pending_provider_switch;
                settings.handoff = saved.handoff;
            }
            if let Some(source) = settings.pending_provider_switch.as_ref() {
                let page = locked(&self.store)?.indexed_history_page(summary.id, None, 2)?;
                settings.handoff = Some(Handoff {
                    from: source.from.clone(),
                    brief: vorkspace_core::response::handoff(&page.rows),
                });
            }
            turn_prompt(
                prompt,
                settings,
                summary,
                self.submissions.source.provider_id.as_deref(),
                &mut self.bot_context,
                &self.store,
            )?
        };
        let cwd = &summary.cwd;
        let mut prompt = if review {
            prompt
        } else {
            provider::prepare_prompt(kind, &prompt, cwd, &settings.attachments)?
        };
        if kind == Kind::Codex
            && !raw_native_command
            && (settings.bot.is_some() || settings.internal_message)
        {
            // The runner knows the exact original input. Unlike parsing
            // delimiters, this cannot mistake pasted text for app context.
            settings.codex_context_bytes =
                prompt.strip_suffix(&self.input.prompt).map_or(0, str::len);
        }
        // The bridge environment is transport-only and never serialized.
        let visual_bridge = if !raw_native_command {
            Some(Server::start(summary.id)?)
        } else {
            None
        };
        if let Some(visual_bridge) = &visual_bridge {
            let executable = std::env::current_exe().map_err(|e| e.to_string())?;
            settings
                .environment
                .extend(visual_bridge.environment(&executable));
            self.discovery = visual_discovery::Discovery::prepare(
                &*locked(&self.store)?,
                summary.id,
                kind,
                self.submissions.source.provider_id.as_deref(),
                &executable,
            )?;
            if let Some(discovery) = &self.discovery {
                prompt = discovery.prepend(prompt);
            }
        }
        let request = Request {
            kind,
            binary,
            cwd: PathBuf::from(&summary.cwd),
            prompt,
            provider_id: self.submissions.source.provider_id.clone(),
            model: settings.model.clone(),
            settings: std::mem::take(settings),
        };
        Ok((request, visual_bridge))
    }

    fn settle_tools(&mut self, result: &Result<(), String>, cancelled: bool) -> usize {
        // A storage error or cancelled publish can leave this turn's latest rows
        // unseen by the UI. Replay the turn on failure before sending an error or
        // settled tools; starting after those missing rows would abort in patch().
        let mut final_start = if result.is_err() {
            0
        } else {
            self.transcript.rows.len()
        };
        for (ix, row) in self.transcript.rows.iter_mut().enumerate() {
            if row.role != "tool" {
                continue;
            }
            if let Ok(mut tool) = serde_json::from_str::<ToolCall>(&row.text)
                && tool.state == ToolState::Running
            {
                tool.state = if cancelled {
                    ToolState::Cancelled
                } else {
                    ToolState::Failed
                };
                if tool.output.is_empty() {
                    tool.output = if cancelled {
                        "Cancelled".into()
                    } else if result.is_err() {
                        // The transport's diagnostic isn't output from this tool.
                        "Interrupted".into()
                    } else {
                        "No completion result was received before the turn ended.".into()
                    };
                }
                row.text = serde_json::to_string(&tool).unwrap();
                final_start = final_start.min(ix);
            }
        }
        final_start
    }

    fn finish_setup(&mut self, result: &Result<(), String>, cancelled: bool) -> String {
        let mut status = if cancelled {
            "Ready".to_string()
        } else {
            result
                .as_ref()
                .err()
                .cloned()
                .unwrap_or_else(|| "The turn did not start".into())
        };
        if self.binding == ProviderBinding::Set(None) {
            let saved = locked(&self.store).and_then(|store| {
                store.end_missing_session(
                    &self.submissions.source,
                    &mut self.transcript.rows,
                    self.pending
                        .writer
                        .as_mut()
                        .ok_or("No active history writer")?,
                )
            });
            if matches!(saved, Ok(true)) {
                self.context = Usage::default();
                self.provider_reset = true;
                return status;
            }
            self.binding = ProviderBinding::Unchanged;
            if let Err(error) = saved {
                status = format!("Could not record the missing session. {error}");
            }
        }
        self.pending.writer = None;
        status
    }

    fn finish_history(
        &mut self,
        result: &Result<(), String>,
        cancelled: bool,
        final_start: usize,
        outcome: &mut TurnOutcome,
    ) -> (usize, String, Option<String>) {
        if self.turn_info.is_none() {
            let status = self.finish_setup(result, cancelled);
            return (0, status, None);
        }
        let (start, mut status) = if let Err(error) = result.as_ref()
            && !cancelled
        {
            let start = final_start.min(self.transcript.begin("error"));
            self.transcript
                .append(vorkspace_core::transcript::INTERRUPTED_REPLY);
            self.pending.changed(start);
            let error = match self.flush(Instant::now()) {
                Ok(()) => error.clone(),
                Err(storage) => format!("{error} · Saving failed: {storage}"),
            };
            (start, error)
        } else {
            if final_start < self.transcript.rows.len() {
                self.pending.changed(final_start);
            }
            let status = match self.flush(Instant::now()) {
                Ok(()) => "Ready".into(),
                Err(error) => {
                    *outcome = TurnOutcome::Failed;
                    format!("Saving failed: {error}")
                }
            };
            (final_start, status)
        };
        // Settle provenance in storage before notifying the view, including when
        // its window has closed or the provider was cancelled.
        let mut settled_provider_turn_id = None;
        if !self.pending.unsaved_rows()
            && let Some((turn, mut info)) = self.turn_info.take()
        {
            let completed = vorkspace_core::time::now_ms();
            if *outcome == TurnOutcome::Completed
                && let Some(edits) = self.habit_edits.take()
            {
                info.habit_output = edits.output(&self.store, completed).map(Box::new);
            }
            info.duration_ms = info.started_at.map(|at| completed.saturating_sub(at));
            info.completed_at = info.started_at.map(|_| completed);
            settled_provider_turn_id = info.provider_turn_id.clone();
            if let Err(error) = self
                .pending
                .receipt(&self.store, self.input.summary.id, turn, info)
            {
                *outcome = TurnOutcome::Failed;
                status = format!("{status} · Saving turn metadata failed: {error}");
            }
        }
        (start, status, settled_provider_turn_id)
    }

    fn finish(mut self, result: Result<(), String>) {
        let cancelled = self.cancel.load(Ordering::Relaxed)
            || result.as_ref().is_err_and(|error| error == "Stopped");
        let mut outcome = if cancelled {
            TurnOutcome::Cancelled
        } else if result.is_ok() && self.pending.writer.is_some() {
            TurnOutcome::Completed
        } else {
            TurnOutcome::Failed
        };
        let finishing_change = self.habit_edits.is_some() && outcome == TurnOutcome::Completed;
        let final_start = self.settle_tools(&result, cancelled);
        let (start, mut status, settled_provider_turn_id) =
            self.finish_history(&result, cancelled, final_start, &mut outcome);
        if let Some(id) = self.unsaved_session.take() {
            self.session_id(id);
            if self.unsaved_session.is_some() {
                status = format!("{status} · The native session ID could not be saved.");
            }
        }
        if let Err(error) = self.retire_handoff() {
            status = format!("{status} · Could not retire the recap. {error}");
        }
        // Recovery must not advance a file condition when its output failed
        // to persist, even if every transcript row and provider call succeeded.
        let submission_save = if (self.pending.unsaved_rows() && self.provider_completed)
            || (finishing_change && outcome == TurnOutcome::Failed)
        {
            self.submissions.accepted();
            self.submissions.finish(&Err(status.clone()), false)
        } else {
            self.submissions.finish(&result, self.provider_completed)
        };
        if let Err(error) = submission_save {
            outcome = TurnOutcome::Failed;
            status = format!("{status} · Saving local send receipt failed: {error}");
        }
        let settlement = TurnSettlement {
            outcome,
            prompt_suggestion: self
                .prompt_suggestion
                .filter(|_| outcome == TurnOutcome::Completed),
            refresh_history: !self.pending.unsaved_rows()
                && self
                    .pending
                    .writer
                    .as_ref()
                    .is_some_and(|writer| writer.refresh),
            usage_limit: if cancelled {
                None
            } else {
                self.usage_limit.take()
            },
        };
        if let Some(bot) = self.bot.filter(|_| self.pending.writer.is_some()) {
            // Publish the pointer from durable state after the turn settles. A
            // delayed provider event must not restore an old session.
            let saved = (|| {
                let store = locked(&self.store)?;
                let Some(session) = store.session(self.input.summary.id)? else {
                    return Ok(());
                };
                if session.provider == self.input.summary.provider {
                    // Folder assignments can change during a turn. Never restore
                    // an old --add-dir from the launch context on completion.
                    let roster = bot::Roster::load(&store)?;
                    if let Some(current) = roster.get(&bot.id)
                        && current.session_id == Some(self.input.summary.id)
                    {
                        bot::home::refresh_session(&bot.root, current, &session)?;
                    }
                }
                Ok::<_, String>(())
            })();
            if let Err(error) = saved {
                // This is a convenience pointer, not a turn receipt. Marking the
                // turn failed here would requeue work the provider already did.
                eprintln!("Could not update Bot SESSION.md: {error}");
            }
        }
        // Stop may skip a paint, so its final patch covers the whole active turn.
        let start = if cancelled { 0 } else { start };
        let rows = if self.pending.writer.is_none() {
            Vec::new()
        } else if start == 0 {
            self.transcript.rows
        } else {
            self.transcript.rows.split_off(start)
        };
        drop(self.submissions);
        // Final status must still arrive after cancellation. Dropping a window closes
        // the receiver, so the worker never keeps a closed viewport alive.
        let _ = self.tx.send_blocking(Update {
            input_result: self.last_input,
            transcript: TranscriptPatch::tail(self.base + start, rows),
            provider_turn_id: settled_provider_turn_id,
            binding: self.binding,
            configuration: self.configuration,
            context: self.provider_reset.then_some(self.context),
            transition: TurnTransition::Settled(settlement),
            committed_range: self
                .pending
                .writer
                .as_ref()
                .filter(|_| !self.pending.unsaved_rows())
                .and_then(|writer| writer.committed_range()),
            handoff_retired: self.handoff_retired,
            status,
            ..Default::default()
        });
    }
}
pub(super) fn run_turn_using(
    input: TurnInput,
    controls: std::sync::mpsc::Receiver<Control>,
    store: Database,
    cancel: Arc<AtomicBool>,
    tx: async_channel::Sender<Update>,
    resolve_binary: impl FnOnce(Kind) -> Option<PathBuf>,
) {
    let mut turn = RunningTurn::new(input, store, cancel, tx);
    let result = (|| {
        let kind = turn.prepare_history()?;
        turn.check_running()?;
        let binary = resolve_binary(kind).ok_or_else(|| {
            format!(
                "{} CLI not found. Install it and sign in, or set VORKSPACE_{}_BINARY.",
                kind.label(),
                kind.id().to_uppercase()
            )
        })?;
        let (request, visual_bridge) = turn.prepare_request(kind, binary)?;
        let cancel = turn.cancel.clone();
        // The running-work list attributes the provider and its tools to this session.
        let result = process::owned_turn(turn.input.summary.id, &cancel, || {
            provider::run_session(request, cancel.clone(), controls, |step| match step {
                provider::SessionStep::MissingSession => {
                    turn.binding = ProviderBinding::Set(None);
                    Ok(())
                }
                provider::SessionStep::Claim => {
                    turn.check_running()?;
                    turn.submissions.claim()?;
                    locked(&turn.store)?.begin_streaming()
                }
                provider::SessionStep::Rejected => {
                    turn.submissions.rejected();
                    Ok(())
                }
                provider::SessionStep::Written => {
                    turn.submissions.mark_dispatched();
                    Ok(())
                }
                provider::SessionStep::Prompt(settings, session) => {
                    turn.record_prompt(settings, session)
                }
                provider::SessionStep::PromptSuggestion(text) => {
                    turn.prompt_suggestion = Some(text);
                    Ok(())
                }
                provider::SessionStep::Input(input) => {
                    // An opening receipt must be attached to its own prompt before
                    // another user row can be appended to this turn.
                    if turn.pending_prompt.is_some() {
                        turn.flush(Instant::now())?;
                    }
                    turn.last_input = None;
                    turn.submissions.dispatch_input(input)
                }
                provider::SessionStep::HabitTool(tool, cwd, item_at) => {
                    if let Some(edits) = &mut turn.habit_edits {
                        edits.observe(tool, cwd, item_at);
                    }
                    Ok(())
                }
                provider::SessionStep::Events(events) => {
                    turn.events(events, kind, visual_bridge.as_ref())
                }
            })
        });
        locked(&turn.store)?.begin_settlement()?;
        if result.is_ok() {
            turn.provider_completed = true;
        }
        // Provider readiness has different meanings across transports. A
        // confirmed turn proves the prompt was carried, even if the UI closed.
        if result.is_ok()
            && let Some(receipt) = &turn.bot_context
        {
            // Failed context hints can be regenerated on the next turn.
            let _ = locked(&turn.store).and_then(|store| {
                store.save_setting(
                    &format!("bot-context:{}", turn.input.summary.id),
                    &receipt.encode(turn.submissions.source.provider_id.as_deref()),
                )
            });
        }
        if result.is_ok()
            && !turn.cancel.load(Ordering::Relaxed)
            && let Some(discovery) = &turn.discovery
        {
            let _ = locked(&turn.store).and_then(|store| {
                discovery.remember(&store, turn.submissions.source.provider_id.as_deref())
            });
        }
        result
    })();
    turn.finish(result);
}

#[test]
fn a_codex_review_does_not_mix_the_handoff_or_file_context_into_its_target() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("parser.rs"), "not a review instruction").unwrap();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store.create("codex", dir.path().to_str().unwrap()).unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let mut turn = RunningTurn::new(
        TurnInput {
            compact: false,
            summary,
            settings: Settings {
                codex_review: true,
                handoff: Some(Handoff {
                    from: "claude".into(),
                    brief: "Previous discussion".into(),
                }),
                ..Default::default()
            },
            prompt: "/review Check @parser.rs".into(),
            message_id: bot::new_id(),
        },
        Arc::new(Mutex::new(store)),
        Arc::new(AtomicBool::new(false)),
        async_channel::unbounded().0,
    );
    let (request, visual) = turn.prepare_request(Kind::Codex, "unused".into()).unwrap();
    assert!(request.settings.codex_review);
    assert!(request.settings.handoff.is_none() && visual.is_none());
    assert_eq!(request.prompt, "/review Check @parser.rs");
}

#[test]
fn a_claude_bot_command_defers_normal_context_and_keeps_user_data_out_of_system_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store
        .create("claude", dir.path().to_str().unwrap())
        .unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let mut roster = bot::Roster::load(&store).unwrap();
    let mut owner = roster.draft();
    owner.name = "Example".into();
    owner.session_id = Some(summary.id);
    let owner = roster.create(owner).unwrap().clone();
    roster.save(&store).unwrap();
    let bot = BotContext {
        initial_soul: Some("User supplied soul".into()),
        ..owner.launch_context(
            vorkspace_core::store::bot_root(&store),
            dir.path().join("Example App"),
        )
    };
    let handoff = Handoff {
        from: "codex".into(),
        brief: "User supplied recap".into(),
    };
    let settings = Settings {
        bot: Some(bot),
        handoff: Some(handoff.clone()),
        ..Default::default()
    };
    store.save_agent_preferences(summary.id, &settings).unwrap();
    let store = Arc::new(Mutex::new(store));
    let make = |text: &str| {
        RunningTurn::new(
            TurnInput {
                compact: false,
                summary: summary.clone(),
                settings: settings.clone(),
                prompt: text.into(),
                message_id: bot::new_id(),
            },
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            async_channel::unbounded().0,
        )
    };
    let mut command = make("  /plugin:review @arg  --test");
    let (request, visual) = command
        .prepare_request(Kind::Claude, "unused".into())
        .unwrap();
    assert_eq!(request.prompt, "/plugin:review @arg  --test");
    let instructions = request.settings.claude_command_context.as_deref().unwrap();
    assert!(instructions.contains(&summary.cwd) && instructions.contains("sessions.start"));
    assert!(!instructions.contains("User supplied"));
    assert!(
        command.bot_context.is_none() && request.settings.handoff.is_none() && visual.is_none()
    );
    let (ordinary, _) = make("Follow up")
        .prepare_request(Kind::Claude, "unused".into())
        .unwrap();
    assert!(ordinary.settings.claude_command_context.is_none());
    assert!(ordinary.prompt.contains("User supplied soul"));
    assert!(ordinary.prompt.contains("User supplied recap"));
    assert_eq!(ordinary.settings.handoff, Some(handoff));
}

#[test]
fn interrupted_turn_keeps_diagnostics_in_the_result_and_out_of_history() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store.create("claude", "/demo").unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    let db = Arc::new(Mutex::new(store));
    let (tx, rx) = async_channel::unbounded();
    let mut turn = RunningTurn::new(
        TurnInput {
            compact: false,
            summary,
            settings: Settings::default(),
            prompt: "Run the checks".into(),
            message_id: "work".into(),
        },
        db.clone(),
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    turn.prepare_history().unwrap();
    turn.submissions.claim().unwrap();
    turn.record_prompt(&Settings::default(), None).unwrap();
    for (name, output) in [("empty", ""), ("partial", "12 checks passed")] {
        let mut tool = ToolCall::new(name, "run");
        tool.output = output.into();
        turn.transcript.begin("tool");
        turn.transcript
            .append(&serde_json::to_string(&tool).unwrap());
    }
    let reason = "Traceback (most recent call last):\n  File /private/provider";
    turn.finish(Err(reason.into()));
    let update = std::iter::from_fn(|| rx.try_recv().ok()).last().unwrap();
    assert_eq!(update.status, reason);
    assert!(
        matches!(update.transition, TurnTransition::Settled(ref result) if result.outcome == TurnOutcome::Failed)
    );
    let saved = locked(&db).unwrap().load(id).unwrap().rows;
    assert!(
        saved
            .iter()
            .all(|row| !row.text.contains("/private/provider"))
    );
    let label = saved.last().unwrap();
    assert_eq!(label.role, "error");
    assert_eq!(label.text, "Reply interrupted");
    let tools: Vec<ToolCall> = saved
        .iter()
        .filter(|row| row.role == "tool")
        .map(|row| serde_json::from_str(&row.text).unwrap())
        .collect();
    assert_eq!(tools.len(), 2);
    assert!(tools.iter().all(|tool| tool.state == ToolState::Failed));
    assert_eq!(tools[1].output, "12 checks passed");
}

#[test]
fn delivered_input_stays_after_the_reply_it_interrupted_across_storage_rows() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store.create("claude", "/demo").unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    let db = Arc::new(Mutex::new(store));
    let (tx, rx) = async_channel::unbounded();
    let mut turn = RunningTurn::new(
        TurnInput {
            compact: false,
            summary,
            settings: Settings::default(),
            prompt: "First".into(),
            message_id: "a".into(),
        },
        db.clone(),
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let kind = turn.prepare_history().unwrap();
    turn.submissions.claim().unwrap();
    turn.record_prompt(&Settings::default(), None).unwrap();
    let input = LiveInput {
        id: "b".into(),
        text: "Second".into(),
        ..Default::default()
    };
    turn.submissions.dispatch_input(&input).unwrap();
    turn.events(
        vec![Event::Text("Start".into()), Event::InputDuringReply(input)],
        kind,
        None,
    )
    .unwrap();
    let extra = "x".repeat(5000);
    turn.events(
        vec![
            Event::Text(extra.clone()),
            Event::Reasoning("Checking".into()),
            Event::BeginAssistant,
            Event::Text("Finished".into()),
            Event::InputStarted,
            Event::BeginAssistant,
            Event::Text("End".into()),
            Event::Done,
        ],
        kind,
        None,
    )
    .unwrap();
    turn.finish(Ok(()));
    let last = std::iter::from_fn(|| rx.try_recv().ok()).last().unwrap();
    assert_eq!(last.status, "Ready");
    let db = locked(&db).unwrap();
    let rows = db.load(id).unwrap().rows;
    let live = rows.iter().position(|r| r.text == "Second").unwrap();
    let receipts = db.turn_receipts(id).unwrap();
    assert_eq!(
        receipts[&(live + 1)].provider_turn_id,
        Some(provider::input_uuid("b"))
    );
    let mut messages: Vec<String> = Vec::new();
    for row in rows {
        if row.first {
            messages.push(row.role + ":");
        }
        messages.last_mut().unwrap().push_str(&row.text);
    }
    assert_eq!(
        messages,
        [
            "user:First",
            &format!("assistant:Start{extra}"),
            "reasoning:Checking",
            "assistant:Finished",
            "user:Second",
            "assistant:End"
        ]
    );
}

#[test]
fn opening_commit_is_signalled_after_the_receipt_even_on_a_silent_retry() {
    for quiet in [false, true] {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/demo").unwrap();
        store.share_for_test(&[&summary.cwd]).unwrap();
        let id = summary.id;
        let db = Arc::new(Mutex::new(store));
        let (tx, rx) = async_channel::unbounded();
        let mut turn = RunningTurn::new(
            TurnInput {
                compact: false,
                summary,
                settings: Settings::default(),
                prompt: "Use stable for signed builds.".into(),
                message_id: "answer".into(),
            },
            db.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let kind = turn.prepare_history().unwrap();
        turn.submissions.claim().unwrap();
        // Deterministically fail the first write, without a timed lock race.
        let writer = turn.pending.writer.take();
        turn.record_prompt(&Settings::default(), None).unwrap();
        let accepted = rx.try_recv().unwrap();
        assert!(matches!(
            accepted.transition,
            TurnTransition::MessageAccepted(_)
        ));
        assert!(!accepted.opening_committed);
        let phase = || {
            locked(&db)
                .unwrap()
                .local_submission_by_message(id, "answer")
                .unwrap()
                .unwrap()
                .0
                .phase
        };
        assert_eq!(phase(), "dispatching");

        turn.pending = PendingSave::new(Instant::now() - Duration::from_secs(60));
        turn.pending.writer = writer;
        turn.pending.changed(0);
        let events = if quiet {
            Vec::new()
        } else {
            vec![Event::Ready]
        };
        turn.events(events, kind, None).unwrap();
        assert!(rx.try_recv().unwrap().opening_committed);
        assert_eq!(phase(), "accepted");
        turn.events(Vec::new(), kind, None).unwrap();
        assert!(rx.is_empty(), "no extra updates after the one commit");
        turn.finish(Ok(()));
    }
}

#[test]
fn output_before_a_silent_command_is_saved_on_schedule() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let summary = store.create("codex", "/demo").unwrap();
    store.share_for_test(&[&summary.cwd]).unwrap();
    let id = summary.id;
    let db = Arc::new(Mutex::new(store));
    let (tx, rx) = async_channel::unbounded();
    let mut turn = RunningTurn::new(
        TurnInput {
            compact: false,
            summary,
            settings: Settings::default(),
            prompt: "Build it".into(),
            message_id: "a".into(),
        },
        db.clone(),
        Arc::new(AtomicBool::new(false)),
        tx,
    );
    let kind = turn.prepare_history().unwrap();
    turn.submissions.claim().unwrap();
    turn.record_prompt(&Settings::default(), None).unwrap();
    assert!(rx.try_recv().unwrap().opening_committed);
    let saved = || locked(&db).unwrap().load(id).unwrap().rows[1].text.clone();
    turn.events(vec![Event::Text("Building now".into())], kind, None)
        .unwrap();
    turn.events(Vec::new(), kind, None).unwrap();
    assert_eq!(saved(), "", "a quiet tick does not save early");

    // The same unsaved text, long after the last save.
    let writer = turn.pending.writer.take();
    turn.pending = PendingSave::new(Instant::now() - Duration::from_secs(60));
    turn.pending.writer = writer;
    turn.pending.changed(1);
    turn.events(Vec::new(), kind, None).unwrap();
    assert_eq!(saved(), "Building now");
}

#[test]
fn resolved_default_and_request_usage_reach_the_original_prompt() {
    use vorkspace_core::agent::{TurnMetrics, usage::Meter};

    for (early, explicit) in [(true, false), (false, false), (true, true)] {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/demo").unwrap();
        store.share_for_test(&[&summary.cwd]).unwrap();
        let id = summary.id;
        let db = Arc::new(Mutex::new(store));
        let (tx, _rx) = async_channel::unbounded();
        let settings = Settings {
            model: explicit.then(|| "gpt-6.1-sol".to_owned()),
            ..Default::default()
        };
        let mut turn = RunningTurn::new(
            TurnInput {
                compact: false,
                summary,
                settings: settings.clone(),
                prompt: "Check the build".into(),
                message_id: "check".into(),
            },
            db.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let kind = turn.prepare_history().unwrap();
        turn.submissions.claim().unwrap();
        let model = || Event::Model("gpt-6.3-astra".into());
        if early {
            turn.events(vec![model()], kind, None).unwrap();
        }
        turn.record_prompt(&settings, None).unwrap();
        if !early {
            turn.events(vec![model()], kind, None).unwrap();
        }
        let parts = [[60, 40, 0, 3], [10, 90, 0, 2]].map(|tokens| Meter {
            tokens,
            ..Default::default()
        });
        turn.events(
            vec![
                Event::RequestUsage(parts[0].clone()),
                Event::RequestUsage(parts[1].clone()),
                Event::Metrics(TurnMetrics {
                    input_tokens: 200,
                    cache_read_tokens: 130,
                    output_tokens: 5,
                    ..Default::default()
                }),
                Event::Text("All clear".into()),
                Event::Done,
            ],
            kind,
            None,
        )
        .unwrap();
        turn.finish(Ok(()));
        let db = locked(&db).unwrap();
        let saved = db.turn_receipts(id).unwrap();
        assert_eq!(saved[&1].billing, parts);
        let expected = if explicit {
            "gpt-6.1-sol"
        } else {
            "gpt-6.3-astra"
        };
        assert_eq!(saved[&1].model_id.as_deref(), Some(expected));
        let (usage, _) = db.usage_history(&Default::default()).unwrap();
        let rows = usage.iter().collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1.model, expected);
        assert_eq!(rows[0].2.tokens, [70, 130, 0, 5]);
        assert_eq!(rows[0].2.unpriced, 0);
        assert!(rows[0].2.usd() > 0.);
    }
}
