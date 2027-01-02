//! Committed Bot state and ordered writes.
mod board;
use super::DocumentSaved;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use vorkspace_core::store::{Database, locked};
use vorkspace_core::{
    agent::{AccessMode, Settings},
    bot::{BotTask, Document, Roster, bridge::Call, home},
    provider::Kind,
    store::{HireDecision, Session, Store, Team, TeamSize},
    work::ExecutionLimits,
};
use vorkspace_ui::preferences::Preferences;
use vorkui::{App, AppContext as _, Context, Entity, Task};

/// An admitted command needs a durable reply even when validation fails.
fn reject_command<T>(db: &Store, call: &Call, error: String) -> Result<T, String> {
    db.finish_app_command(
        call.session,
        &call.request_id,
        &call.action,
        &call.input,
        &Err(error.clone()),
    )?;
    Err(error)
}

pub(crate) fn initial_access(prefs: &Preferences, provider: Kind) -> AccessMode {
    match prefs.default_access.as_deref().map(AccessMode::from_id) {
        Some(AccessMode::FullAccess) | None => AccessMode::Auto,
        Some(mode) => mode,
    }
    .for_provider(provider)
}

type SessionReceipt = (super::host_api::PreparedSession, serde_json::Value);
pub(super) type PreparedChat = (Session, Option<Settings>, Option<String>);

type Documents = HashMap<String, Vec<Document>>;

pub(crate) struct Decision {
    pub(crate) session: i64,
    pub(crate) id: String,
    pub(crate) label: String,
}

/// A report refused before the provider accepted its input. A click belongs
/// to this exact failed attempt, even when the same batch fails again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReportRetry {
    pub(crate) bot: String,
    pub(crate) session: i64,
    pub(crate) id: String,
    pub(crate) attempt: String,
    pub(crate) title: String,
    pub(crate) reason: String,
    /// The provider may already have this report. Only the user can decide.
    pub(crate) unconfirmed: bool,
}

impl ReportRetry {
    pub(super) fn peer_id(request: &str, stage: vorkspace_core::bot::AskState) -> String {
        let phase = if stage == vorkspace_core::bot::AskState::Delegated {
            "started"
        } else {
            "answer"
        };
        format!("peer-{request}-{phase}")
    }

    fn pending(&self, roster: &Roster) -> bool {
        let Some(owner) = roster
            .get(&self.bot)
            .filter(|b| b.session_id == Some(self.session))
        else {
            return false;
        };
        owner.tasks.iter().any(|task| {
            task.result
                .as_ref()
                .is_some_and(|result| !result.delivered && result.batch.as_ref() == Some(&self.id))
        }) || roster.bots.iter().flat_map(|b| &b.asks).any(|ask| {
            ask.from == self.bot
                && ask
                    .pending_answer()
                    .is_some_and(|(stage, _)| Self::peer_id(&ask.id, stage) == self.id)
        })
    }

    /// Receipts are the durable authority. The catalog stores only the
    /// small projection needed by the conversation and Home.
    fn read(store: &Store, roster: &Roster) -> Result<Vec<Self>, String> {
        let mut retries = Vec::new();
        let mut seen = HashSet::new();
        let mut check = |bot: &str, id: &str, title: String| -> Result<(), String> {
            let Some(session) = roster.get(bot).and_then(|owner| owner.session_id) else {
                return Ok(());
            };
            if !seen.insert((session, id.to_owned())) {
                return Ok(());
            }
            let waiting = match super::peers::prior_delivery(store, session, id)? {
                super::peers::Delivery::Refused { attempt, reason } => {
                    Some((attempt, reason, false))
                }
                super::peers::Delivery::Unconfirmed => store
                    .local_submission_by_message(session, id)?
                    .filter(|(receipt, _)| receipt.phase == "uncertain")
                    .map(|(receipt, _)| {
                        let reason = "The provider stopped before confirming this report. Check the chat to see whether it arrived.";
                        (receipt.attempt_id, reason.into(), true)
                    }),
                _ => None,
            };
            if let Some((attempt, reason, unconfirmed)) = waiting {
                retries.push(Self {
                    unconfirmed,
                    bot: bot.to_owned(),
                    session,
                    id: id.to_owned(),
                    attempt,
                    title: vorkspace_core::response::limit(&title, 120),
                    reason,
                });
            }
            Ok(())
        };
        for owner in &roster.bots {
            for task in &owner.tasks {
                if let Some(id) = task
                    .result
                    .as_ref()
                    .filter(|r| !r.delivered)
                    .and_then(|r| r.batch.as_deref())
                {
                    let title = match &task.ticket {
                        Some(ticket) => format!("{ticket} · {}", task.title),
                        None => task.title.clone(),
                    };
                    check(&owner.id, id, title)?;
                }
            }
            for ask in &owner.asks {
                if let Some((stage, _)) = ask.pending_answer() {
                    check(
                        &ask.from,
                        &Self::peer_id(&ask.id, stage),
                        format!("Report from {}", owner.label()),
                    )?;
                }
            }
        }
        Ok(retries)
    }
}

struct Publication {
    roster: Roster,
    change: Change,
}
enum Change {
    Roster,
    Execution(ExecutionLimits),
    QueuePaused(bool),
    Question {
        session: i64,
        question: Option<String>,
    },
    Output {
        owner: String,
        session: i64,
        document: Option<Document>,
    },
    Team(Team),
    Reports(Vec<ReportRetry>),
    Reload(Box<Catalog>),
}

#[derive(Default)]
pub(super) struct Catalog {
    limits: ExecutionLimits,
    queue_paused: bool,
    pub(super) documents: Documents,
    pub(super) pending_cards: HashSet<i64>,
    questions: HashMap<i64, String>,
    retries: Vec<ReportRetry>,
    team: Team,
    data_version: i64,
}

impl Catalog {
    fn read(store: &Store, roster: &Roster, data_version: i64) -> Result<Self, String> {
        let mut pending = HashSet::new();
        let mut questions = HashMap::new();
        for session in roster.bots.iter().filter_map(|bot| bot.session_id) {
            if let Some(question) = store.bot_question(session)? {
                questions.insert(session, question);
            }
            if store.has_pending_cards(session)? {
                pending.insert(session);
            }
        }
        Ok(Self {
            limits: store.execution_limits().unwrap_or_default(),
            queue_paused: store.work_queue_paused()?,
            documents: store.bot_documents()?,
            pending_cards: pending,
            questions,
            retries: ReportRetry::read(store, roster)?,
            team: store.team()?,
            data_version,
        })
    }
}

impl From<Roster> for Publication {
    fn from(roster: Roster) -> Self {
        Self {
            roster,
            change: Change::Roster,
        }
    }
}

pub(crate) struct SharedRoster {
    pub(super) catalog: Catalog,
    pub(super) store: Database,
    pub(super) root: PathBuf,
    pub(super) snapshot: Result<Roster, String>,
    pub(super) revision: u64,
    // A pending local creation and a committed deletion can both be absent
    // from the snapshot. Keep the deletion revision to distinguish them.
    pub(super) removed: HashMap<String, u64>,
    pub(super) live_tasks: HashMap<i64, super::LiveTask>,
    writes: Option<Task<()>>,
}

pub(crate) struct PreparedRoster {
    snapshot: Result<(Roster, Catalog), String>,
    root: PathBuf,
}

impl PreparedRoster {
    pub(crate) fn read(store: &Store) -> Self {
        Self {
            snapshot: store.data_version().and_then(|version| {
                let roster = Roster::load(store)?;
                let catalog = Catalog::read(store, &roster, version)?;
                Ok((roster, catalog))
            }),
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
        self.snapshot.iter().flat_map(Roster::internal_session_ids)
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
        let (snapshot, catalog) = match prepared.snapshot {
            Ok((roster, catalog)) => (Ok(roster), catalog),
            Err(error) => (Err(error), Catalog::default()),
        };
        let shared = cx.new_entity(|_| Self {
            store,
            root: prepared.root,
            snapshot,
            catalog,
            revision: 0,
            removed: HashMap::new(),
            live_tasks: HashMap::new(),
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

    /// A writer that never gets to what is queued behind it.
    #[cfg(test)]
    pub(crate) fn stall_writes(&mut self, cx: &mut Context<Self>) {
        self.writes = Some(cx.spawn(async |_, _| std::future::pending().await));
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

    /// On focus or reveal, skip the metadata read unless another connection has
    /// committed. Publish in order with this window's own writes.
    pub(super) fn check_external_changes(
        &mut self,
        loaded: Vec<(i64, i64)>,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Vec<i64>, String>> {
        let known = self.catalog.data_version;
        self.write(cx, move |db| {
            let version = db.data_version()?;
            if version == known {
                return Ok((None, Vec::new()));
            }
            let roster = Roster::load(db)?;
            let catalog = Catalog::read(db, &roster, version)?;
            let mut stale = Vec::new();
            for (session, revision) in loaded {
                // Another app may have already posted the card and cleared its
                // receipt. Only a newer history needs a refresh in this window.
                if roster.of_session(session).is_some()
                    && db.session_history_revision(session)? > revision
                {
                    stale.push(session);
                }
            }
            Ok((
                Some(Publication {
                    roster,
                    change: Change::Reload(Box::new(catalog)),
                }),
                stale,
            ))
        })
    }

    pub(super) fn post_cards(
        &mut self,
        owner: String,
        session: i64,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<vorkspace_core::store::CardDelivery, String>> {
        self.catalog.pending_cards.remove(&session);
        self.write(cx, move |db| {
            Ok((None, db.append_pending_cards(&owner, session)?))
        })
    }

    pub(super) fn archive_bot(
        &mut self,
        id: String,
        name: String,
        session: Option<i64>,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.archive_teammate(&id, &name, session)?;
            let change = Change::Team(db.team()?);
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(crate) fn team(&self) -> &Team {
        &self.catalog.team
    }

    pub(crate) fn report_retries(&self) -> &[ReportRetry] {
        &self.catalog.retries
    }

    pub(super) fn refresh_report_retries(
        &mut self,
        bot: String,
        message: String,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<bool, String>> {
        self.write(cx, move |db| {
            let roster = Roster::load(db)?;
            let retries = ReportRetry::read(db, &roster)?;
            // Only re-enter delivery when the last attempt has a receipt.
            // Otherwise a preflight failure could spin without a durable send.
            let recorded = if retries.iter().any(|r| r.bot == bot && r.id == message) {
                true
            } else if let Some(session) = roster.get(&bot).and_then(|b| b.session_id) {
                db.local_submission_by_message(session, &message)?.is_some()
            } else {
                false
            };
            let change = Change::Reports(retries);
            Ok((Some(Publication { roster, change }), recorded))
        })
    }

    pub(super) fn resolve_report(
        &mut self,
        retry: ReportRetry,
        received: bool,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            db.resolve_unconfirmed(retry.session, &retry.attempt, received)?;
            let roster = Roster::load(db)?;
            let change = Change::Reports(ReportRetry::read(db, &roster)?);
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(crate) fn refresh_team(&mut self, cx: &mut Context<Self>) {
        let saved = self.write(cx, |db| {
            let roster = Roster::load(db)?;
            let change = Change::Team(db.team()?);
            Ok((Some(Publication { roster, change }), ()))
        });
        cx.spawn(async move |_, _| {
            if let Ok(Err(error)) = saved.recv().await {
                eprintln!("Could not refresh team recommendations. {error}");
            }
        })
        .detach();
    }

    /// Everything a Bot chat is waiting for the user to settle. Home, the
    /// Dock badge, notifications and Bot avatars all read this one list.
    pub(crate) fn decisions(&self) -> impl Iterator<Item = Decision> + '_ {
        let questions = self.questions().iter().map(|(&session, text)| Decision {
            session,
            id: format!("question-{text}"),
            label: text.clone(),
        });
        let hires = self.team().proposals.iter().map(|proposal| Decision {
            session: proposal.source.session,
            id: format!("hire-{}", proposal.id),
            label: format!("Hire {}?", proposal.candidate.label()),
        });
        let reports = self.report_retries().iter().map(|retry| Decision {
            session: retry.session,
            id: format!("report-{}-{}", retry.attempt, retry.unconfirmed),
            label: format!("Report waiting: {}", retry.title),
        });
        questions.chain(hires).chain(reports)
    }

    #[cfg(test)]
    pub(crate) fn pending_decisions(&self) -> usize {
        self.decisions().count()
    }

    pub(crate) fn review_hire(
        &mut self,
        id: String,
        decision: HireDecision,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.review_hire(&id, decision)?;
            let change = Change::Team(db.team()?);
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(crate) fn restore_teammate(
        &mut self,
        id: String,
        at: u64,
        size: TeamSize,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.restore_teammate(&id, at, size)?;
            let catalog = Catalog::read(db, &roster, db.data_version()?)?;
            let change = Change::Reload(Box::new(catalog));
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(crate) fn update_roster(
        &mut self,
        edit: impl FnOnce(&mut Roster) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.update_roster_for_request(None, edit, cx)
    }

    pub(super) fn update_roster_for_request(
        &mut self,
        origin: Option<vorkspace_core::bot::RequestOrigin>,
        edit: impl FnOnce(&mut Roster) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            if let Some(request) = origin {
                db.check_main_request(&request)?;
                if db.bot_question(request.session)?.is_some() {
                    return Err(
                        "Wait for the answer in your chat before assigning more work.".into(),
                    );
                }
            }
            let mut roster = Roster::load(db)?;
            edit(&mut roster);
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

    pub(crate) fn execution_limits(&self) -> ExecutionLimits {
        self.catalog.limits
    }

    pub(crate) fn work_queue_paused(&self) -> bool {
        self.catalog.queue_paused
    }

    pub(crate) fn set_work_queue_paused(
        &mut self,
        paused: bool,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = Roster::load(db)?;
            db.set_work_queue_paused(paused)?;
            Ok((
                Some(Publication {
                    roster,
                    change: Change::QueuePaused(paused),
                }),
                (),
            ))
        })
    }

    pub(crate) fn set_execution_limit(
        &mut self,
        per_bot: bool,
        value: usize,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = Roster::load(db)?;
            let mut limits = db.execution_limits()?;
            if per_bot {
                limits.per_bot = value;
            } else {
                limits.global = value;
            }
            db.set_execution_limits(limits)?;
            Ok((
                Some(Publication {
                    roster,
                    change: Change::Execution(limits),
                }),
                (),
            ))
        })
    }

    /// The new team's identity, so its lead can be opened.
    pub(super) fn create_team(
        &mut self,
        team: vorkspace_core::store::NewTeam,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<String, String>> {
        self.write(cx, move |db| {
            let (roster, id) = db.create_team(team)?;
            Ok((Some(roster.into()), id))
        })
    }

    pub(super) fn edit_team(
        &mut self,
        team: Option<String>,
        edit: vorkspace_core::store::TeamEdit,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.edit_team(team.as_deref(), edit)?;
            // A higher limit can let waiting sessions start.
            let change = Change::Execution(db.execution_limits()?);
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(super) fn remove_team(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.remove_team(&id)?;
            let change = Change::Team(db.team()?);
            Ok((Some(Publication { roster, change }), ()))
        })
    }

    pub(crate) fn update_filesystem(
        &mut self,
        team: Option<String>,
        add: Vec<PathBuf>,
        remove: Option<String>,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster = db.update_team_folders(team.as_deref(), add, remove)?;
            Ok((Some(roster.into()), ()))
        })
    }

    pub(crate) fn questions(&self) -> &HashMap<i64, String> {
        &self.catalog.questions
    }

    pub(super) fn publish_main_action(
        &mut self,
        owner: String,
        call: Call,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<serde_json::Value, String>> {
        self.write(cx, move |db| match db.publish_main_action(&owner, &call) {
            Ok((roster, result)) => {
                if call.action == "home.add_item" {
                    return Ok((None, result));
                }
                let change = if call.action == "user.ask" {
                    Change::Question {
                        session: call.session,
                        question: db.bot_question(call.session)?,
                    }
                } else {
                    Change::Team(db.team()?)
                };
                Ok((Some(Publication { roster, change }), result))
            }
            Err(error) => reject_command(db, &call, error),
        })
    }

    pub(super) fn refresh_question(
        &mut self,
        session: i64,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<bool, String>> {
        let known = self.catalog.questions.get(&session).cloned();
        let pending = self.has_pending_writes();
        self.write(cx, move |db| {
            let question = db.bot_question(session)?;
            if !pending && question == known {
                return Ok((None, false));
            }
            let answered = question.is_none();
            let roster = Roster::load(db)?;
            let change = Change::Question { session, question };
            Ok((Some(Publication { roster, change }), answered))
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
                            change: Change::Output {
                                owner: bot,
                                session: call.session,
                                document,
                            },
                        }),
                        result,
                    ))
                }
                Err(error) => reject_command(db, &call, error),
            }
        })
    }

    /// Keep the committed provider row private until the view is installed.
    pub(super) fn record_task(
        &mut self,
        bot: String,
        call: Call,
        provider: Kind,
        settings: Settings,
        mut install: crate::session_install::Install,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<SessionReceipt, String>> {
        self.write(cx, move |db| {
            let (roster, summary, result) =
                match db.start_work_session(&bot, &call, provider.id(), &settings) {
                    Ok(saved) => saved,
                    Err(error) => return reject_command(db, &call, error),
                };
            install.track(summary.id);
            let prepared = super::host_api::PreparedSession {
                summary,
                settings,
                install,
            };
            Ok((
                Some(Publication {
                    roster,
                    change: Change::Output {
                        owner: bot,
                        session: call.session,
                        document: None,
                    },
                }),
                (prepared, result),
            ))
        })
    }

    pub(super) fn record_reply(
        &mut self,
        owner: String,
        request: String,
        batch: Option<String>,
        text: String,
        source: vorkspace_core::work::ReplySource,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            let roster =
                db.record_teammate_reply(&owner, &request, batch.as_deref(), &text, source)?;
            Ok((Some(roster.into()), ()))
        })
    }

    pub(super) fn take_waiting_sessions(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<Vec<vorkspace_core::work::ReadySession>, String>> {
        self.write(cx, move |db| {
            let (roster, ready) = db.take_waiting_sessions()?;
            Ok(((!ready.is_empty()).then(|| roster.into()), ready))
        })
    }

    pub(super) fn prepare_task_message(
        &mut self,
        expected: BotTask,
        call: Call,
        message: String,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(Call, String), String>> {
        self.write(cx, move |db| {
            match db.prepare_work_steer(&expected, &call, &message) {
                Ok((roster, prompt)) => Ok((Some(roster.into()), (call, prompt))),
                Err(error) => reject_command(db, &call, error),
            }
        })
    }

    pub(super) fn restore_task_message(
        &mut self,
        previous: BotTask,
        refused: String,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            Ok((
                db.restore_work_message(&previous, &refused)?
                    .map(Into::into),
                (),
            ))
        })
    }

    pub(super) fn revise_task(
        &mut self,
        owner: String,
        expected: BotTask,
        call: Call,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<serde_json::Value, String>> {
        self.write(cx, move |db| {
            match db.revise_work_session(&owner, &expected, &call) {
                Ok((roster, value)) => Ok((Some(roster.into()), value)),
                Err(error) => reject_command(db, &call, error),
            }
        })
    }

    pub(super) fn edit_ticket(
        &mut self,
        owner: String,
        call: Call,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<serde_json::Value, String>> {
        self.write(cx, move |db| match db.run_work_command(&owner, &call) {
            Ok(value) => Ok((Self::after_edit(db, &call.input)?, value)),
            Err(error) => reject_command(db, &call, error),
        })
    }

    /// Closing a task can cancel its queued sessions, which the roster owns.
    fn after_edit(db: &Store, input: &serde_json::Value) -> Result<Option<Publication>, String> {
        matches!(input["status"].as_str(), Some("done" | "cancelled"))
            .then(|| Roster::load(db).map(Into::into))
            .transpose()
    }

    pub(crate) fn edit_board(
        &mut self,
        action: &'static str,
        input: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(vorkspace_core::work::Board, String), String>> {
        self.write(cx, move |db| {
            let saved = db.edit_work_item(action, &input)?;
            Ok((Self::after_edit(db, &input)?, saved))
        })
    }

    pub(crate) fn cancel_queued_session(
        &mut self,
        session: i64,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.write(cx, move |db| {
            Ok((Some(db.cancel_queued_session(session)?.into()), ()))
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
                    access: initial_access(&prefs, provider),
                    model: prefs.default_models.get(provider.id()).cloned(),
                    effort: prefs.provider_efforts.get(provider.id()).cloned(),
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

    fn apply_change(&mut self, change: Change, roster: &Roster, cx: &mut Context<Self>) {
        let old_execution = (self.catalog.limits, self.catalog.queue_paused);
        self.catalog.retries.retain(|retry| retry.pending(roster));
        self.catalog
            .questions
            .retain(|session, _| roster.of_session(*session).is_some());
        match change {
            Change::Roster => {
                // The roster writer retires a recommendation with its chat.
                let count = self.catalog.team.proposals.len();
                self.catalog.team.proposals.retain(|proposal| {
                    proposal
                        .candidate
                        .created_by
                        .as_deref()
                        .and_then(|id| roster.get(id))
                        .and_then(|bot| bot.session_id)
                        == Some(proposal.source.session)
                });
                if self.catalog.team.proposals.len() != count {
                    self.refresh_team(cx);
                }
            }
            Change::Team(team) => self.catalog.team = team,
            Change::Reports(retries) => self.catalog.retries = retries,
            Change::Execution(limits) => self.catalog.limits = limits,
            Change::QueuePaused(paused) => self.catalog.queue_paused = paused,
            Change::Question { session, question } => {
                cx.emit(super::WorkChanged);
                if let Some(question) = question.filter(|_| roster.of_session(session).is_some()) {
                    self.catalog.questions.insert(session, question);
                } else {
                    self.catalog.questions.remove(&session);
                }
            }
            Change::Output {
                owner,
                session,
                document,
            } => {
                if roster
                    .get(&owner)
                    .is_some_and(|bot| bot.session_id == Some(session))
                {
                    self.catalog.pending_cards.insert(session);
                }
                let Some(doc) = document else { return };
                let saved = DocumentSaved {
                    bot: owner.clone(),
                    id: doc.id.clone(),
                };
                let docs = self.catalog.documents.entry(owner).or_default();
                if let Some(old) = docs.iter_mut().find(|old| old.id == doc.id) {
                    *old = doc;
                } else {
                    docs.push(doc);
                }
                cx.emit(saved);
            }
            Change::Reload(catalog) => {
                // The catalog is ordered by creation. Only a Bot deletion
                // removes documents, so unchanged entries keep their slot.
                for (owner, docs) in &catalog.documents {
                    let old = self.catalog.documents.get(owner);
                    for (index, doc) in docs.iter().enumerate() {
                        if old.and_then(|docs| docs.get(index)) != Some(doc) {
                            cx.emit(DocumentSaved {
                                bot: owner.clone(),
                                id: doc.id.clone(),
                            });
                        }
                    }
                }
                self.catalog = *catalog;
            }
        }
        if old_execution != (self.catalog.limits, self.catalog.queue_paused) {
            cx.emit(super::ExecutionChanged);
        }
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
                        change,
                    }),
                    result,
                )) => {
                    let _ = shared.update(cx, |shared, cx| {
                        shared.revision += 1;
                        if let Ok(previous) = &shared.snapshot {
                            for bot in &previous.bots {
                                if snapshot.get(&bot.id).is_none() {
                                    shared.removed.insert(bot.id.clone(), shared.revision);
                                    shared.catalog.documents.remove(&bot.id);
                                    if let Some(session) = bot.session_id {
                                        shared.catalog.pending_cards.remove(&session);
                                    }
                                }
                            }
                            shared.removed.retain(|id, _| snapshot.get(id).is_none());
                        }
                        let board_changed = board::changed(shared.committed(), &snapshot, &change);
                        shared.apply_change(change, &snapshot, cx);
                        shared.snapshot = Ok(snapshot);
                        if board_changed {
                            cx.emit(super::BoardChanged);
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
