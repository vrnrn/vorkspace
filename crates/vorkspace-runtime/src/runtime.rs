use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use vorkspace_core::agent::{Control, Settings};
use vorkspace_core::{
    provider::{self, Event, Kind, Request},
    store::{Session, Store},
    transcript::{Row, Transcript},
};
pub mod card_persistence;
#[cfg(test)]
mod compaction_tests;
pub mod manual_compaction;
mod persistence;
pub mod runner;
mod running_turn;
#[cfg(test)]
mod send_tests;
mod submissions;
pub mod turns;
mod updates;
pub use updates::{
    ProviderBinding, ProviderConfiguration, TranscriptPatch, TurnOutcome, TurnSettlement,
    TurnTransition, Update,
};
mod visual_discovery;
#[cfg(test)]
mod visual_tests;
use persistence::PendingSave;
pub type Database = Arc<Mutex<Store>>;
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TurnInput {
    pub compact: bool,
    pub summary: Session,
    pub prompt: String,
    pub settings: Settings,
    pub message_id: String,
}

fn publish(
    tx: &async_channel::Sender<Update>,
    cancel: &AtomicBool,
    mut update: Update,
) -> Result<(), String> {
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        match tx.try_send(update) {
            Ok(()) => return Ok(()),
            Err(async_channel::TrySendError::Closed(_)) => return Err("Window closed".into()),
            Err(async_channel::TrySendError::Full(value)) => update = value,
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}
pub fn locked(store: &Database) -> Result<std::sync::MutexGuard<'_, Store>, String> {
    store
        .lock()
        .map_err(|_| "Native session store unavailable".into())
}

use running_turn::run_turn_using;

/// Records context delivery against the compaction visible BEFORE the turn.
/// A compaction during the turn must leave the next turn due for a refresh.
struct BotContextReceipt {
    hash: String,
    compaction: Option<String>,
}

impl BotContextReceipt {
    fn new(context: &str, compaction: Option<String>) -> Self {
        Self {
            hash: vorkspace_core::bot::files::content_hash(context),
            compaction,
        }
    }

    fn encode(&self, provider_id: Option<&str>) -> String {
        serde_json::json!({
            "provider": provider_id,
            "hash": self.hash,
            "compaction": self.compaction,
        })
        .to_string()
    }
}

/// Prefixes a turn with the Bot context the provider hasn't seen yet.
/// Providers own compaction; app-owned instructions and memory are reintroduced
/// after a recorded compaction without discarding the provider's session.
fn turn_prompt(
    prompt: String,
    settings: &Settings,
    summary: &Session,
    provider_id: Option<&str>,
    bot_context: &mut Option<BotContextReceipt>,
    store: &Database,
) -> Result<String, String> {
    let added = if let Some(bot) = &settings.bot {
        let files = vorkspace_core::bot::load_files(&bot.root, &bot.bot)?;
        Some(vorkspace_core::bot::context(
            &bot.bot,
            &files,
            &bot.executable,
        ))
    } else {
        None
    };
    let prompt = if let Some(handoff) = &settings.handoff {
        vorkspace_core::response::wrap_handoff_prompt(&handoff.from, &handoff.brief, &prompt)
    } else {
        prompt
    };
    let Some(added) = added else {
        return Ok(prompt);
    };
    let store = locked(store)?;
    let receipt = BotContextReceipt::new(&added, store.last_compaction(summary.id)?);
    let previous = store.setting(&format!("bot-context:{}", summary.id))?;
    let refresh =
        provider_id.is_none() || previous.as_deref() != Some(receipt.encode(provider_id).as_str());
    *bot_context = Some(receipt);
    if refresh {
        Ok(format!("{added}\n\n{prompt}"))
    } else {
        Ok(prompt)
    }
}

fn shlex_quote(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('\"', "\\\"")
            .replace('$', "\\$")
            .replace('`', "\\`")
    )
}
