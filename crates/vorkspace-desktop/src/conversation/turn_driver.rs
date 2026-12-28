//! Optional view projection of turns whose admission belongs to the runtime.
use super::{Conversation, turn_flow::Connection, turn_projection::TurnProjection};
use runtime::{
    runner::{ActiveRun, Channels, Endpoint, ObserveError},
    turns::{self, SessionKey},
};
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::sync::Arc;
use vorkspace_core::bot::bridge;
use vorkspace_core::process::TurnToken;
use vorkspace_core::store::Database;
use vorkspace_runtime::runtime::{self, Update};
use vorkui::{App, Entity, Global, WeakEntity};

struct Active {
    token: TurnToken,
    remote: Option<(String, i64)>,
    message_id: Option<String>,
    updates: Option<async_channel::WeakSender<Update>>,
    view: WeakEntity<Conversation>,
}

#[derive(Default)]
struct RunViews {
    runtime: turns::Runs,
    views: HashMap<SessionKey, Active>,
    endpoint: Option<Endpoint>,
    startup_error: Option<String>,
    rejoining: Vec<ActiveRun>,
    stopping_rejoins: HashSet<String>,
    bot_sender: Option<async_channel::Sender<bridge::Call>>,
    stops: Vec<async_channel::Receiver<()>>,
}
impl Global for RunViews {}

pub(crate) fn install(runner: Result<Endpoint, String>, rejoining: Vec<ActiveRun>, cx: &mut App) {
    let mut views = RunViews {
        rejoining,
        ..Default::default()
    };
    match runner {
        Ok(endpoint) => views.endpoint = Some(endpoint),
        Err(error) => {
            views.startup_error = Some(format!(
                "Couldn’t check active work. Reopen Vorkspace to resume sending and scheduled habits. {error}"
            ))
        }
    }
    cx.set_global(views);
}

pub(crate) fn startup_error(cx: &App) -> Option<&str> {
    cx.try_global::<RunViews>()?.startup_error.as_deref()
}

pub(crate) fn set_accepting(accepting: bool, cx: &App) {
    if let Some(runner) = cx
        .try_global::<RunViews>()
        .and_then(|r| r.endpoint.as_ref())
    {
        runner.set_accepting(accepting);
    }
}

pub(crate) fn set_bot_sender(sender: async_channel::Sender<bridge::Call>, cx: &mut App) {
    cx.default_global::<RunViews>().bot_sender = Some(sender);
}

pub(crate) fn active(cx: &App) -> Vec<ActiveRun> {
    cx.try_global::<RunViews>()
        .map(|runs| runs.rejoining.clone())
        .unwrap_or_default()
}

pub(crate) fn owns_call(call: &bridge::Call, cx: &App) -> bool {
    let Some(id) = call.run_id.as_deref() else {
        return cx.is_test();
    };
    !cx.has_global::<crate::Exit>()
        && cx.try_global::<RunViews>().is_some_and(|runs| {
            runs.views.values().any(|active| {
                active
                    .remote
                    .as_ref()
                    .is_some_and(|(run, session)| run == id && *session == call.session)
            })
        })
}

pub(crate) fn agents(
    cx: &App,
) -> impl FnOnce() -> Result<Vec<vorkspace_core::process::Agent>, String> + Send + 'static + use<> {
    let request = cx.try_global::<RunViews>().and_then(|runs| {
        let endpoint = runs.endpoint.clone()?;
        let owners = runs
            .views
            .values()
            .filter_map(|view| {
                let (id, session) = view.remote.as_ref()?;
                Some((id.clone(), (*session, view.token.clone())))
            })
            .collect::<HashMap<_, _>>();
        Some((endpoint, owners))
    });
    move || {
        if let Some((endpoint, owners)) = request
            && !owners.is_empty()
        {
            return endpoint.agents(&owners);
        }
        Ok(Vec::new())
    }
}

pub(crate) fn remote_tool(turn: &TurnToken, cx: &App) -> Option<(Endpoint, String)> {
    let runs = cx.try_global::<RunViews>()?;
    let view = runs.views.values().find(|view| &view.token == turn)?;
    let (id, _) = view.remote.as_ref()?;
    Some((runs.endpoint.clone()?, id.clone()))
}

impl RunViews {
    fn request_stop(
        &mut self,
        id: String,
        updates: Option<async_channel::WeakSender<Update>>,
    ) -> bool {
        let Some(endpoint) = self.endpoint.clone() else {
            return false;
        };
        self.stops.retain(|done| !done.is_closed());
        let (pending, done) = async_channel::bounded(1);
        self.stops.push(done);
        // Independent of the display socket, its decoder and any outstanding save.
        std::thread::spawn(move || {
            let _pending = pending;
            endpoint.request_stop(&id, updates.as_ref());
        });
        true
    }
}

pub(crate) fn pending_stops(cx: &mut App) -> Vec<async_channel::Receiver<()>> {
    std::mem::take(&mut cx.default_global::<RunViews>().stops)
}

pub(crate) fn stop_rejoining_bot(bot: &str, cx: &mut App) {
    let runs = cx.default_global::<RunViews>();
    let deleted = runs
        .rejoining
        .extract_if(.., |run| run.bot.as_deref() == Some(bot))
        .collect::<Vec<_>>();
    for run in deleted {
        runs.stopping_rejoins.remove(&run.id);
        runs.request_stop(run.id, None);
    }
}

/// The runner can own an assignment before its chat is reattached on launch.
/// Keep the same identity through that transition and after a view is released.
pub(crate) fn goal_run(
    store: &Database,
    member: &vorkspace_core::store::BotGoalMember,
    cx: &App,
) -> Option<String> {
    let runs = cx.try_global::<RunViews>()?;
    if let Some(active) = runs.views.get(&SessionKey::new(store, member.session)) {
        if active.message_id.as_deref() != Some(&member.message_id)
            || !runs.runtime.owns(store, member.session, &active.token)
        {
            return None;
        }
        return active.remote.as_ref().map(|(id, _)| id.clone());
    }
    runs.rejoining
        .iter()
        .find(|run| {
            run.session == member.session
                && run.bot.as_deref() == Some(&member.bot_id)
                && run.message_id == member.message_id
        })
        .map(|run| run.id.clone())
}

pub(crate) fn stop_goal_run(
    store: &Database,
    member: &vorkspace_core::store::BotGoalMember,
    expected: &str,
    cx: &mut App,
) -> bool {
    if goal_run(store, member, cx).as_deref() != Some(expected) {
        return false;
    }
    let runs = cx.default_global::<RunViews>();
    if let Some(active) = runs.views.get(&SessionKey::new(store, member.session)) {
        let token = active.token.clone();
        return stop_running(store, member.session, &token, cx);
    }
    // This first attempt has no observer and a short retry window. Preserve the
    // intent until the exact run is observed, even if the socket is still down.
    if runs.stopping_rejoins.insert(expected.to_owned()) {
        runs.request_stop(expected.to_owned(), None);
    }
    true
}

pub(super) fn stop_remote(store: &Database, session: i64, token: &TurnToken, cx: &mut App) -> bool {
    let runs = cx.default_global::<RunViews>();
    let Some(active) = runs.views.get(&SessionKey::new(store, session)) else {
        return false;
    };
    if &active.token == token
        && let Some((id, _)) = active.remote.clone()
    {
        return runs.request_stop(id, active.updates.clone());
    }
    false
}

impl Conversation {
    pub(crate) fn reattach_turn(&mut self, cx: &mut vorkui::Context<Self>) -> bool {
        let runs = cx.default_global::<RunViews>();
        let Some(index) = runs
            .rejoining
            .iter()
            .position(|run| run.session == self.summary.id)
        else {
            return false;
        };
        let run = runs.rejoining.remove(index);
        let Some(admission) = admit(&self.store, self.summary.id, cx.weak_entity(), cx) else {
            cx.default_global::<RunViews>().rejoining.insert(index, run);
            return false;
        };
        let stopping = cx
            .default_global::<RunViews>()
            .stopping_rejoins
            .remove(&run.id);
        if !stopping
            && let Some(bot) = &run.bot
            && vorkspace_core::store::is_bot_goal_message(&run.message_id, bot)
        {
            self.check_rejoined_goal(
                bot.clone(),
                run.message_id.clone(),
                admission.worker.token(),
                cx,
            );
        }
        self.begin_turn(cx);
        if run.bot.is_some()
            && let Some(prompt) = self
                .bot_rows(cx)
                .iter()
                .rfind(|row| row.first && row.is_prompt())
            && prompt.role == "bot-system"
        {
            self.turn.peer = vorkspace_core::bot::peers::origin(&prompt.text);
            self.turn.reporting = vorkspace_core::bot::tasks::is_result(&prompt.text);
        }
        self.summary.updated_at = run.started_at;
        self.transcript.update(cx, |view, _| {
            view.identity(
                &run.provider,
                run.model_label.as_deref().unwrap_or(&run.provider),
            );
            view.resume_clock(run.started_at);
        });
        self.status = "Reconnecting…".into();
        let mut projection = TurnProjection::new(
            self.submission_generation,
            run.provider,
            run.provider_id,
            run.model,
        );
        projection.message_id = Some(run.message_id);
        let connection = admission.observe(run.id, None, projection, None, cx);
        self.connect_turn(connection, Some(run.access), cx);
        if stopping {
            self.stop(cx);
        }
        true
    }
}

pub(super) fn unavailable_reason(cx: &App) -> &str {
    startup_error(cx)
        .unwrap_or("This conversation is still settling an earlier turn. Your input was preserved.")
}

pub(super) fn available(store: &Database, session: i64, cx: &App) -> bool {
    cx.try_global::<RunViews>().is_none_or(|runs| {
        runs.startup_error.is_none()
            && !runs.rejoining.iter().any(|run| run.session == session)
            && runs.runtime.available(store, session)
    })
}

/// Capture the running turn before an asynchronous stop is committed.
/// A prompt still being admitted can be matched by its original message.
pub(crate) fn working_turn(
    store: &Database,
    session: i64,
    message: Option<&str>,
    cx: &App,
) -> Option<TurnToken> {
    let runs = cx.try_global::<RunViews>()?;
    let active = runs.views.get(&SessionKey::new(store, session))?;
    (message.is_none_or(|id| active.message_id.as_deref() == Some(id))
        && runs.runtime.owns(store, session, &active.token))
    .then(|| active.token.clone())
}

pub(crate) fn running_view(
    store: &Database,
    session: i64,
    token: &TurnToken,
    cx: &App,
) -> Option<Entity<Conversation>> {
    let runs = cx.try_global::<RunViews>()?;
    let active = runs.views.get(&SessionKey::new(store, session))?;
    if &active.token == token && runs.runtime.owns(store, session, token) {
        active.view.upgrade()
    } else {
        None
    }
}

pub(super) struct Admission {
    worker: turns::Admission,
    view: WeakEntity<Conversation>,
}

pub(super) struct ProjectionOwner {
    key: SessionKey,
    token: TurnToken,
}

pub(crate) fn stop_running(
    store: &Database,
    session: i64,
    token: &TurnToken,
    cx: &mut App,
) -> bool {
    if let Some(view) = running_view(store, session, token, cx)
        && view.update(cx, |view, cx| view.stop_running_turn(token, cx))
    {
        return true;
    }
    let stopped = cx
        .try_global::<RunViews>()
        .is_some_and(|runs| runs.runtime.stop(store, session, token));
    if stopped {
        stop_remote(store, session, token, cx);
    }
    stopped
}

pub(super) fn admit(
    store: &Database,
    session: i64,
    view: WeakEntity<Conversation>,
    cx: &mut App,
) -> Option<Admission> {
    if cx.has_global::<crate::Exit>() || startup_error(cx).is_some() {
        return None;
    }
    let runs = cx.default_global::<RunViews>();
    if runs.rejoining.iter().any(|run| run.session == session) {
        return None;
    }
    let worker = runs.runtime.admit(store, session)?;
    runs.views.insert(
        worker.key(),
        Active {
            token: worker.token(),
            remote: None,
            message_id: None,
            updates: None,
            view: view.clone(),
        },
    );
    Some(Admission { worker, view })
}

impl Admission {
    pub(super) fn into_worker(self) -> (turns::Admission, ProjectionOwner) {
        let owner = ProjectionOwner {
            key: self.worker.key(),
            token: self.worker.token(),
        };
        (self.worker, owner)
    }

    pub(super) fn launch(
        self,
        input: runtime::TurnInput,
        mut projection: TurnProjection,
        settings_write: Option<async_channel::Receiver<Result<(), String>>>,
        cx: &mut App,
    ) -> Connection {
        projection.message_id = Some(input.message_id.clone());
        self.observe(
            vorkspace_core::session::new_id(),
            Some(input),
            projection,
            settings_write,
            cx,
        )
    }

    fn observe(
        self,
        id: String,
        input: Option<runtime::TurnInput>,
        projection: TurnProjection,
        settings_write: Option<async_channel::Receiver<Result<(), String>>>,
        cx: &mut App,
    ) -> Connection {
        let view = self.view.clone();
        let runs = cx.default_global::<RunViews>();
        let endpoint = runs.endpoint.clone();
        let bot_sender = runs.bot_sender.clone();
        let (tx, rx) = async_channel::bounded(8);
        if let Some(active) = runs.views.get_mut(&self.worker.key()) {
            active.updates = Some(tx.downgrade());
            active.remote = Some((id.clone(), self.worker.session()));
            active.message_id.clone_from(&projection.message_id);
        }
        let cancel = self.worker.cancel_handle();
        let (worker, projection_owner) = self.into_worker();
        let (controls, control_rx) = std::sync::mpsc::channel();
        let (worker_alive, done) = async_channel::bounded::<()>(1);
        cx.background_executor()
            .spawn(async move {
                let _worker_alive = worker_alive;
                if let Some(pending) = settings_write
                    && let Err(error) = pending
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err("Settings save interrupted.".into()))
                {
                    let _ = tx
                        .send(Update {
                            transition: runtime::TurnTransition::settled(
                                runtime::TurnOutcome::Failed,
                            ),
                            status: format!("Could not save settings: {error}"),
                            ..Default::default()
                        })
                        .await;
                    return;
                }
                #[cfg(test)]
                if endpoint.is_none() {
                    worker.run(input.unwrap(), control_rx, tx, |_| None);
                    return;
                }
                let cancel = worker.cancel_handle();
                let updates = tx.clone();
                std::thread::spawn(move || {
                    let _alive = _worker_alive;
                    let _admission = worker;
                    let result = endpoint
                        .ok_or_else(|| ObserveError::Rejected("The runner is unavailable.".into()))
                        .and_then(|endpoint| {
                            endpoint.observe(
                                id,
                                input,
                                Channels {
                                    cancel,
                                    controls: control_rx,
                                    updates,
                                    bot_sender,
                                },
                            )
                        });
                    // A disconnected observer closes the stream. It is not
                    // evidence that a provider or habit failed.
                    if let Err(ObserveError::Rejected(status)) = result {
                        let _ = tx.send_blocking(Update {
                            transition: runtime::TurnTransition::settled(
                                runtime::TurnOutcome::Failed,
                            ),
                            status,
                            ..Default::default()
                        });
                    }
                });
            })
            .detach();
        let mut connection = Connection::new(controls, cancel);
        connection.message_id.clone_from(&projection.message_id);
        project(view, rx, projection, Some((projection_owner, done)), cx);
        connection
    }
}

impl ProjectionOwner {
    pub(super) fn release(self, cx: &mut App) -> bool {
        let runs = &mut cx.default_global::<RunViews>().views;
        if runs
            .get(&self.key)
            .is_some_and(|run| run.token == self.token)
        {
            runs.remove(&self.key);
            true
        } else {
            false
        }
    }
}

pub(super) fn project(
    view: WeakEntity<Conversation>,
    rx: async_channel::Receiver<Update>,
    mut projection: TurnProjection,
    run: Option<(ProjectionOwner, async_channel::Receiver<()>)>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let mut attached = true;
        let terminal = loop {
            let Ok(update) = rx.recv().await else {
                break None;
            };
            if update.finished() {
                break Some(update);
            }
            if attached
                && view
                    .update(cx, |view, cx| projection.apply(view, update, cx))
                    .is_err()
            {
                attached = false;
                if run.is_none() {
                    break None;
                }
            }
            if attached {
                // A ready channel can refill without yielding to input or paint.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1))
                    .await;
            }
        };
        drop(rx);
        let lease = if let Some((lease, done)) = run {
            let _ = done.recv().await;
            Some(lease)
        } else {
            None
        };
        cx.update(|cx| {
            if !lease.is_none_or(|lease| lease.release(cx)) {
                return;
            }
            let _ = view.update(cx, |view, cx| match terminal {
                Some(update) => projection.apply(view, update, cx),
                None => view.turn_updates_closed(
                    projection.generation,
                    projection.message_id.as_deref(),
                    cx,
                ),
            });
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkui::AppContext as _;

    #[test]
    fn a_detached_view_keeps_the_session_claimed_until_its_worker_exits() {
        let cx = &mut vorkui::TestAppContext::new();
        let store = Arc::new(std::sync::Mutex::new(
            vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap(),
        ));
        let summary = vorkspace_core::store::locked(&store)
            .unwrap()
            .create("codex", "/tmp")
            .unwrap();
        let id = summary.id;
        let view = cx.new_entity(|cx| Conversation::new(summary.clone(), store.clone(), cx));
        let (updates, rx) = async_channel::bounded(1);
        let (alive, done) = async_channel::bounded(1);
        let (worker, token) = cx.update(|cx| {
            let admission = admit(&store, id, view.downgrade(), cx).unwrap();
            let token = admission.worker.token();
            assert_eq!(running_view(&store, id, &token, cx), Some(view.clone()));
            assert!(admit(&store, id, view.downgrade(), cx).is_none());
            let (worker, owner) = admission.into_worker();
            project(
                view.downgrade(),
                rx,
                TurnProjection::new(0, "codex".into(), None, None),
                Some((owner, done)),
                cx,
            );
            (worker, token)
        });
        drop(view);
        updates.try_send(Update::default()).unwrap();
        cx.run_until_parked();
        assert!(
            !updates.is_closed(),
            "the admitted worker keeps its progress receiver"
        );
        cx.update(|cx| {
            assert!(!available(&store, id, cx));
            assert!(stop_running(&store, id, &token, cx));
        });
        assert!(
            worker
                .cancel_handle()
                .load(std::sync::atomic::Ordering::Relaxed)
        );
        drop(updates);
        cx.run_until_parked();
        cx.update(|cx| assert!(!available(&store, id, cx)));
        drop(worker);
        let successor = cx.new_entity(|cx| Conversation::new(summary, store.clone(), cx));
        let (worker, owner, next) = cx.update(|cx| {
            let admission = admit(&store, id, successor.downgrade(), cx).unwrap();
            assert!(running_view(&store, id, &token, cx).is_none());
            let next = admission.worker.token();
            let (worker, owner) = admission.into_worker();
            (worker, owner, next)
        });
        // The earlier projection cleanup reaches the UI after its successor
        // registered. It cannot remove that successor's view or cancellation.
        drop(alive);
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(running_view(&store, id, &next, cx), Some(successor));
            assert!(working_turn(&store, id, Some("previous-run"), cx).is_none());
            assert_eq!(working_turn(&store, id, None, cx).as_ref(), Some(&next));
            assert!(!stop_running(&store, id, &token, cx));
            assert!(!available(&store, id, cx));
            assert!(owner.release(cx));
        });
        assert!(
            !worker
                .cancel_handle()
                .load(std::sync::atomic::Ordering::Relaxed)
        );
        drop(worker);
        cx.update(|cx| assert!(available(&store, id, cx)));
    }

    #[test]
    fn a_detached_observer_retires_without_retaining_a_runtime_run() {
        let cx = &mut vorkui::TestAppContext::new();
        let store = Arc::new(std::sync::Mutex::new(
            vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap(),
        ));
        let summary = vorkspace_core::store::locked(&store)
            .unwrap()
            .create("codex", "/tmp")
            .unwrap();
        let id = summary.id;
        let view = cx.new_entity(|cx| Conversation::new(summary, store.clone(), cx));
        let (updates, rx) = async_channel::bounded(1);
        cx.update(|cx| {
            project(
                view.downgrade(),
                rx,
                TurnProjection::new(0, "codex".into(), None, None),
                None,
                cx,
            )
        });
        drop(view);
        updates.try_send(Update::default()).unwrap();
        cx.run_until_parked();
        assert!(updates.is_closed());
        cx.update(|cx| assert!(available(&store, id, cx)));
    }
}
