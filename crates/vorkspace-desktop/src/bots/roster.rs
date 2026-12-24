//! Committed Bot state and ordered writes.
use super::DocumentSaved;
use std::{collections::HashMap, path::PathBuf};
use vorkspace_core::{
    agent::{AccessMode, Settings},
    bot::{Document, Roster, bridge::Call, home},
    provider::Kind,
    store::{Session, Store},
};
use vorkspace_runtime::runtime::{Database, locked};
use vorkspace_ui::preferences::Preferences;
use vorkui::{App, AppContext as _, Context, Entity, Task};

pub(super) type PreparedChat = (Session, Option<Settings>, Option<String>);

type Documents = HashMap<String, Vec<Document>>;

struct Publication {
    roster: Roster,
    document: Option<(String, Document)>,
}
impl From<Roster> for Publication {
    fn from(roster: Roster) -> Self {
        Self {
            roster,
            document: None,
        }
    }
}

pub(crate) struct SharedRoster {
    pub(super) documents: Documents,
    pub(super) store: Database,
    pub(super) root: PathBuf,
    pub(super) snapshot: Result<Roster, String>,
    pub(super) revision: u64,
    // A pending local creation and a committed deletion can both be absent
    // from the snapshot. Keep the deletion revision to distinguish them.
    pub(super) removed: HashMap<String, u64>,
    writes: Option<Task<()>>,
}

pub(crate) struct PreparedRoster {
    snapshot: Result<(Roster, Documents), String>,
    root: PathBuf,
}

impl PreparedRoster {
    pub(crate) fn read(store: &Store) -> Self {
        Self {
            snapshot: Roster::load(store).and_then(|roster| Ok((roster, store.bot_documents()?))),
            root: vorkspace_core::store::bot_root(store),
        }
    }
}

impl SharedRoster {
    pub(crate) fn deleted_bot(&self) -> bool {
        self.removed
            .values()
            .any(|&revision| revision == self.revision)
    }

    pub(crate) fn internal_session_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.snapshot.iter().flat_map(|roster| {
            roster
                .hidden_sessions
                .iter()
                .copied()
                .chain(roster.bots.iter().flat_map(|bot| {
                    bot.session_id
                        .into_iter()
                        .chain(bot.habit_sessions.iter().copied())
                }))
        })
    }

    pub(crate) fn install(store: Database, cx: &mut App) -> Entity<Self> {
        let prepared = match locked(&store) {
            Ok(db) => PreparedRoster::read(&db),
            Err(error) => PreparedRoster {
                snapshot: Err(error),
                root: std::env::temp_dir().join(vorkspace_core::bot::new_id()),
            },
        };
        Self::install_prepared(store, prepared, cx)
    }

    pub(crate) fn install_prepared(
        store: Database,
        prepared: PreparedRoster,
        cx: &mut App,
    ) -> Entity<Self> {
        let (snapshot, documents) = match prepared.snapshot {
            Ok((roster, documents)) => (Ok(roster), documents),
            Err(error) => (Err(error), HashMap::new()),
        };
        let shared = cx.new_entity(|_| Self {
            store,
            root: prepared.root,
            snapshot,
            documents,
            revision: 0,
            removed: HashMap::new(),
            writes: None,
        });
        let quit = shared.downgrade();
        cx.on_app_quit(move |cx| {
            let writes = quit
                .update(cx, |shared, _| shared.writes.take())
                .ok()
                .flatten();
            async move {
                if let Some(writes) = writes {
                    writes.await;
                }
            }
        })
        .detach();
        shared
    }

    pub(crate) fn committed(&self) -> Option<&Roster> {
        self.snapshot.as_ref().ok()
    }

    pub(crate) fn has_pending_writes(&self) -> bool {
        self.writes.as_ref().is_some_and(|task| !task.is_finished())
    }

    pub(crate) fn write_barrier(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<()>> {
        if !self.has_pending_writes() {
            return None;
        }
        let previous = self.writes.take().expect("pending roster writer");
        let (send, receive) = async_channel::bounded(1);
        self.writes = Some(cx.spawn(async move |_, _| {
            previous.await;
            let _ = send.try_send(());
        }));
        Some(receive)
    }

    pub(super) fn delete_bot(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let mut roster = Roster::load(db)?;
            if roster.get(&id).is_none() {
                return Ok((None, ()));
            }
            roster.bots.retain(|bot| bot.id != id);
            Ok((Some(roster.save_snapshot(db)?.into()), ()))
        })
    }

    pub(super) fn save(
        &mut self,
        roster: Roster,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            Ok((Some(roster.save_snapshot(db)?.into()), ()))
        })
    }

    pub(super) fn publish_output(
        &mut self,
        bot: String,
        mut call: Call,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<serde_json::Value, String>> {
        self.write(cx, move |db| {
            match db.publish_bot_output(
                &bot,
                call.session,
                &call.request_id,
                &call.action,
                &call.input,
            ) {
                Ok((roster, document, mut result)) => {
                    // The exact write request already contains the body. Its receipt only needs metadata.
                    if document.is_some() {
                        result["body"] = call.input["body"].take();
                    }
                    Ok((
                        Some(Publication {
                            roster,
                            document: document.map(|doc| (bot, doc)),
                        }),
                        result,
                    ))
                }
                Err(error) => {
                    db.finish_app_command(
                        call.session,
                        &call.request_id,
                        &call.action,
                        &call.input,
                        &Err(error.clone()),
                    )?;
                    Err(error)
                }
            }
        })
    }

    /// Resolve a backing identity under the same writer that publishes the
    /// roster, including while a previous edit is still pending.
    pub(super) fn prepare_chat(
        &mut self,
        id: String,
        prefs: Preferences,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<PreparedChat, String>> {
        let root = self.root.clone();
        self.write(cx, move |db| {
            let mut roster = Roster::load(db)?;
            let bot = roster.get(&id).ok_or("Bot is no longer available")?;
            if let Some(session) = bot.session_id {
                let summary = db.session(session)?.ok_or(
                    "This Bot's saved conversation is unavailable. Reset explicitly to start a new one."
                )?;
                return Ok((None, (summary, None, None)));
            }
            let bot = bot.clone();
            let home = home::ensure(&root, &bot)?;
            let provider = match &bot.initial_configuration {
                Some(config) => Kind::parse(&config.provider)
                    .ok_or("This Bot's configured provider is unavailable.")?,
                None => prefs
                    .default_provider
                    .as_deref()
                    .and_then(Kind::parse)
                    .unwrap_or(Kind::Codex),
            };
            let settings = bot
                .initial_configuration
                .as_ref()
                .map(|config| config.settings.clone())
                .unwrap_or_else(|| Settings {
                    access: AccessMode::Auto,
                    model: prefs.default_models.get(provider.id()).cloned(),
                    ..Default::default()
                });
            let summary = db.create_configured(
                provider.id(),
                &home.to_string_lossy(),
                Some(&bot.label()),
                &settings,
            )?;
            let committed = {
                let entry = roster.get_mut(&id).expect("loaded Bot");
                entry.session_id = Some(summary.id);
                entry.initial_configuration = None;
                roster.hidden_sessions.push(summary.id);
                roster.save_snapshot(db)
            };
            let snapshot = match committed {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    if let Err(cleanup) = db.delete(summary.id) {
                        return Err(format!(
                            "{error}. Could not clean up the backing conversation: {cleanup}"
                        ));
                    }
                    return Err(error);
                }
            };
            let warning = home::write_session(&root, &bot, &summary).err();
            Ok((
                Some(snapshot.into()),
                (summary, Some(settings), warning),
            ))
        })
    }

    fn write<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Store) -> Result<(Option<Publication>, T), String> + Send + 'static,
    ) -> async_channel::Receiver<Result<T, String>> {
        let store = self.store.clone();
        self.enqueue(cx, move || work(&mut *locked(&store)?))
    }

    // File writes share the quit barrier without holding the session database lock.
    pub(super) fn write_file(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.enqueue(cx, move || Ok((None, work()?)))
    }

    fn enqueue<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<(Option<Publication>, T), String> + Send + 'static,
    ) -> async_channel::Receiver<Result<T, String>> {
        let previous = self.writes.take();
        let (send, receive) = async_channel::bounded(1);
        self.writes = Some(cx.spawn(async move |shared, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let work = cx.background_executor().spawn(async move { work() });
            let result = match work.await {
                Ok((
                    Some(Publication {
                        roster: snapshot,
                        document,
                    }),
                    result,
                )) => {
                    let _ = shared.update(cx, |shared, cx| {
                        shared.revision += 1;
                        if let Ok(previous) = &shared.snapshot {
                            for bot in &previous.bots {
                                if snapshot.get(&bot.id).is_none() {
                                    shared.removed.insert(bot.id.clone(), shared.revision);
                                    shared.documents.remove(&bot.id);
                                }
                            }
                            shared.removed.retain(|id, _| snapshot.get(id).is_none());
                        }
                        shared.snapshot = Ok(snapshot);
                        if let Some((owner, doc)) = document {
                            let saved = DocumentSaved {
                                bot: owner.clone(),
                                id: doc.id.clone(),
                            };
                            let docs = shared.documents.entry(owner).or_default();
                            if let Some(old) = docs.iter_mut().find(|old| old.id == doc.id) {
                                *old = doc;
                            } else {
                                docs.push(doc);
                            }
                            cx.emit(saved);
                        }
                        cx.notify();
                    });
                    Ok(result)
                }
                Ok((None, result)) => Ok(result),
                Err(error) => Err(error),
            };
            let _ = send.try_send(result);
        }));
        receive
    }
}
