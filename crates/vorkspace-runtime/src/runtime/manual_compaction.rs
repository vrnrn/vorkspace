//! A manual compaction is a local provider operation without a user turn.
use super::*;
use std::path::PathBuf;
use vorkspace_core::{
    context::Usage,
    tool::{ToolCall, ToolState},
};

pub const ATTEMPT_PREFIX: &str = "manual-compaction-";

pub struct Started {
    pub at: usize,
    pub row: Row,
}

pub struct Finished {
    pub result: Result<(), String>,
    committed_range: Option<(i64, i64)>,
    transcript: TranscriptPatch,
    binding: ProviderBinding,
    pub context: Option<Usage>,
    pub commands: Option<Vec<provider::NativeCommand>>,
}

pub(super) fn run(
    input: TurnInput,
    store: Database,
    cancel: Arc<AtomicBool>,
    updates: async_channel::Sender<Update>,
    resolve: impl FnOnce(Kind) -> Option<PathBuf>,
) {
    let origin = input.message_id.clone();
    let finished = run_using(
        input,
        store,
        cancel,
        |started| {
            let _ = updates.send_blocking(Update {
                transcript: TranscriptPatch::tail(started.at, vec![started.row]),
                status: "Compacting context…".into(),
                ..Default::default()
            });
        },
        resolve,
        |request, cancel, emit| provider::compact(request, cancel, emit),
    );
    let (outcome, status) = match finished.result {
        Ok(()) => {
            let _ = updates.send_blocking(Update {
                transition: TurnTransition::MessageAccepted(origin),
                ..Default::default()
            });
            (TurnOutcome::Completed, "Ready".to_owned())
        }
        Err(error) if error == "Stopped" => (TurnOutcome::Cancelled, "Ready".to_owned()),
        Err(error) => (TurnOutcome::Failed, error),
    };
    let _ = updates.send_blocking(Update {
        transition: TurnTransition::settled(outcome),
        transcript: finished.transcript,
        binding: finished.binding,
        context: finished.context,
        commands: finished.commands,
        committed_range: finished.committed_range,
        status,
        ..Default::default()
    });
}

pub(super) fn run_using(
    input: TurnInput,
    store: Database,
    cancel: Arc<AtomicBool>,
    started: impl FnOnce(Started),
    resolve: impl FnOnce(Kind) -> Option<PathBuf>,
    compact: impl FnOnce(
        Request,
        Arc<AtomicBool>,
        &mut dyn FnMut(provider::SessionStep<'_>) -> Result<(), String>,
    ) -> Result<(), String>,
) -> Finished {
    let TurnInput {
        summary,
        mut settings,
        message_id,
        ..
    } = input;
    let id = summary.id;
    let attempt = format!("{ATTEMPT_PREFIX}{}", vorkspace_core::bot::new_id());
    let mut tool = ToolCall::new(&attempt, "contextCompaction");
    let mut submissions = submissions::Submissions::new(store.clone(), &summary, &settings);
    let mut saved = None;
    let mut context = Usage::default();
    let mut commands = None;
    let mut binding = ProviderBinding::Unchanged;
    let mut missing = false;
    let result = (|| {
        let (kind, thread) = prepare(&summary)?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        submissions.reserve_compaction(&attempt, &message_id)?;
        let history = {
            let owner = locked(&store)?;
            if !owner.provider_source_current(&submissions.source)? {
                return Err(
                    "The conversation changed before compaction. Retry with its current settings."
                        .into(),
                );
            }
            let mut writer = owner.start_turn_history(id)?;
            context = owner.context_usage(id)?.unwrap_or_default();
            let at = writer.offset;
            let row = Row {
                role: "tool".into(),
                text: serde_json::to_string(&tool).map_err(|error| error.to_string())?,
                first: true,
                sent_at: Some(vorkspace_core::time::now_ms()),
            };
            owner.write_turn_rows(id, 0, std::slice::from_ref(&row), None, &mut writer)?;
            saved = Some((at, row.clone(), writer));
            Started { at, row }
        };
        started(history);
        let binary = resolve(kind).ok_or_else(|| format!("{} CLI not found.", kind.label()))?;
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        let folders = locked(&store)?.shared_folders()?;
        let folders = folders.available();
        locked(&store)?.bind_filesystem(&summary, &mut settings, folders)?;
        let request = Request {
            kind,
            binary,
            cwd: PathBuf::from(&summary.cwd),
            prompt: String::new(),
            provider_id: Some(thread.into()),
            model: settings.model.clone(),
            settings,
        };
        vorkspace_core::process::owned_turn(id, &cancel, || {
            compact(request, cancel.clone(), &mut |step| {
                let events = match step {
                    provider::SessionStep::Claim => return submissions.claim(),
                    provider::SessionStep::Written => {
                        submissions.mark_dispatched();
                        return Ok(());
                    }
                    provider::SessionStep::Rejected => {
                        submissions.rejected();
                        return Ok(());
                    }
                    provider::SessionStep::Events(events) => events,
                    provider::SessionStep::MissingSession => {
                        submissions.rejected();
                        missing = true;
                        return Ok(());
                    }
                    _ => return Ok(()),
                };
                for event in events {
                    match event {
                        Event::SessionId(id) if id != thread => {
                            return Err("The provider changed sessions during compaction.".into());
                        }
                        Event::Context { used, window, .. } => context.merge(used, window),
                        Event::Commands(discovered) => commands = Some(discovered),
                        _ => {}
                    }
                }
                Ok(())
            })
        })
    })();
    let mut transcript = TranscriptPatch::Unchanged;
    let mut context_saved = false;
    let mut committed_range = None;
    let save = (|| {
        let Some((at, mut current_row, mut writer)) = saved else {
            return Ok(());
        };
        tool.state = match &result {
            Ok(()) => ToolState::Completed,
            Err(error) if error == "Stopped" || cancel.load(Ordering::Relaxed) => {
                ToolState::Cancelled
            }
            Err(_) => ToolState::Failed,
        };
        // The provider error stays in Finished, away from saved tool output.
        tool.output = match tool.state {
            ToolState::Failed => "Compaction interrupted".into(),
            ToolState::Cancelled => "Cancelled".into(),
            _ => String::new(),
        };
        current_row.text = serde_json::to_string(&tool).map_err(|error| error.to_string())?;
        let owner = locked(&store)?;
        owner.begin_settlement()?;
        let mut rows = vec![current_row];
        let write = if missing {
            owner
                .end_missing_session(&submissions.source, &mut rows, &mut writer)
                .map(|changed| {
                    if changed {
                        binding = ProviderBinding::Set(None);
                    }
                })
        } else {
            owner.write_turn_rows(id, 0, &rows, None, &mut writer)
        };
        transcript = TranscriptPatch::tail(at, rows);
        write?;
        committed_range = writer.committed_range();
        if result.is_ok() {
            context_saved = owner.save_context_usage_if_owner(&submissions.source, &context)?;
            if !context_saved {
                return Err("The conversation changed during compaction.".into());
            }
        }
        Ok(())
    })();
    let confirmed = result.is_ok() && !matches!(transcript, TranscriptPatch::Unchanged);
    let result = combine(result, save);
    let receipt = submissions.finish(&result, confirmed);
    Finished {
        result: combine(result, receipt),
        committed_range,
        transcript,
        context: if binding == ProviderBinding::Set(None) {
            Some(Usage::default())
        } else {
            context_saved.then_some(context)
        },
        binding,
        commands: commands.filter(|_| context_saved),
    }
}

fn prepare(summary: &Session) -> Result<(Kind, &str), String> {
    let kind = Kind::from_id(&summary.provider);
    if !provider::supports_compact(kind) {
        return Err(format!(
            "Context compaction is not supported by the native {} transport.",
            kind.label()
        ));
    }
    let thread = summary
        .provider_id
        .as_deref()
        .ok_or("Send a message before compacting this chat.")?;
    Ok((kind, thread))
}

fn combine(result: Result<(), String>, save: Result<(), String>) -> Result<(), String> {
    match (result, save) {
        (Err(error), Err(save)) => Err(format!("{error} · Saving compaction failed: {save}")),
        (result, save) => result.and(save),
    }
}
