use super::*;
use crate::runtime::{TurnOutcome, TurnTransition, turns};
use std::{
    collections::VecDeque,
    fs::{self, OpenOptions},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd, RawFd},
        net::UnixListener,
    },
    thread,
};
use vorkspace_core::{
    bot::{peers, tasks},
    process,
    store::Store,
};

// Only this loop adds and removes active turns. No socket I/O or provider
// work on this thread: a wedged GUI or provider must never delay Stop.
enum Event {
    Connected(UnixStream),
    Request(UnixStream, Option<Request>),
    Done(String, Option<Box<Update>>),
    ToolStopped,
}

struct Live {
    info: ActiveRun,
    cancel: Arc<AtomicBool>,
    controls: mpsc::Sender<Control>,
    projection: Arc<Mutex<Projection>>,
}

#[derive(Default)]
struct Projection {
    snapshot: Update,
    team_review: bool,
    peer_hop: u8,
    peer_request: Option<String>,
    request_origin: Option<vorkspace_core::bot::RequestOrigin>,
    session: i64,
    pending_hops: HashMap<String, (u8, Option<String>)>,
    pending_origins: HashMap<String, Option<vorkspace_core::bot::RequestOrigin>>,
    subscriber: Option<async_channel::Sender<Message>>,
}

enum Message {
    Replaced,
    Update(Box<Update>),
    Call(bridge::Call),
}

fn request_origin(
    session: i64,
    message_id: &str,
    prompt: &str,
    internal: bool,
) -> Option<vorkspace_core::bot::RequestOrigin> {
    if internal {
        peers::origin(prompt)
            .and_then(|origin| origin.request_origin)
            .or_else(|| tasks::request_origin(prompt))
    } else {
        let origin = vorkspace_core::bot::RequestOrigin {
            session,
            message_id: message_id.to_owned(),
        };
        origin.valid().then_some(origin)
    }
}

impl Projection {
    /// The CLI socket and its stdout arrive on different threads. Keep early
    /// calls in the bridge's bounded channel until the opening transaction
    /// has committed and its update is ahead of those calls in this view.
    fn publish_turn(
        projection: &Arc<Mutex<Self>>,
        update: Update,
        waiting: &mut Option<async_channel::Receiver<bridge::Call>>,
    ) {
        let committed = update.opening_committed;
        let session = {
            let mut view = projection.lock().unwrap_or_else(|e| e.into_inner());
            view.publish(update);
            view.session
        };
        if committed && let Some(calls) = waiting.take() {
            let weak = Arc::downgrade(projection);
            thread::spawn(move || {
                while let Ok(call) = calls.recv_blocking() {
                    let Some(view) = weak.upgrade() else { break };
                    if call.session == session {
                        view.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .app_call(call);
                    }
                }
            });
        }
    }

    fn peer_depth(&self) -> u8 {
        self.pending_hops
            .values()
            .map(|(hop, _)| *hop)
            .fold(self.peer_hop, u8::max)
    }

    fn publish(&mut self, update: Update) {
        if let Some((id, status)) = &update.input_result
            && let Some(origin) = self.pending_origins.remove(id)
            && !update.input_refused
        {
            // Dispatch without confirmation cannot safely transfer ownership.
            self.request_origin = origin.filter(|_| status.is_ok());
        }
        if let Some((id, status)) = &update.input_result
            && let Some((hop, request)) = self.pending_hops.remove(id)
            && !update.input_refused
        {
            // An unconfirmed message may have reached the CLI.
            self.peer_hop = self.peer_hop.max(hop);
            // An unconfirmed change of sender must not assign subsequent
            // work to either sender. An explicit refusal keeps the old one.
            self.peer_request = request.filter(|_| status.is_ok());
        }
        if !update.finished() {
            self.snapshot.observe(&update);
        }
        if let Some(tx) = &self.subscriber
            && tx.try_send(Message::Update(Box::new(update))).is_err()
        {
            // Detach a stalled reader. It can resume from the accumulated tail.
            tx.close();
            self.subscriber = None;
        }
    }

    fn app_call(&self, mut call: bridge::Call) {
        // The call handler and transcript projection can run independently in the UI.
        call.peer_hop = self.peer_depth();
        // Depth is conservative before acceptance, but ownership must be
        // certain. A task from the original turn may race a new live input.
        if matches!(
            call.action.as_str(),
            "tasks.start"
                | "tasks.send"
                | "sessions.start"
                | "sessions.send"
                | "tasks.create"
                | "tasks.update"
                | "tasks.log"
                | "epics.create"
                | "epics.update"
                | "bots.send"
                | "bots.create"
                | "user.ask"
        ) && (self
            .pending_hops
            .values()
            .any(|(_, request)| request != &self.peer_request)
            || self
                .pending_origins
                .values()
                .any(|origin| origin != &self.request_origin))
        {
            let _ = call.reply.send(Err(
                "Wait for the new message to be confirmed before delegating work.".into(),
            ));
            return;
        }
        call.peer_request = self.peer_request.clone();
        call.request_origin = self
            .pending_origins
            .values()
            .all(|origin| origin == &self.request_origin)
            .then(|| self.request_origin.clone())
            .flatten();
        let failed = if let Some(tx) = &self.subscriber {
            match tx.try_send(Message::Call(call)) {
                Ok(()) => return,
                Err(error) => error.into_inner(),
            }
        } else {
            Message::Call(call)
        };
        if let Message::Call(call) = failed {
            let _ = call.reply.send(Err(
                "Open Vorkspace to use this app action. It was not sent.".into(),
            ));
        }
    }
}

impl Live {
    fn subscribe(&self, socket: UnixStream, restore: bool) {
        let mut view = self.projection.lock().unwrap_or_else(|e| e.into_inner());
        let (tx, rx) = async_channel::bounded(16);
        if restore {
            let mut snapshot = view.snapshot.clone();
            snapshot.reconnected = true;
            let _ = tx.try_send(Message::Update(Box::new(snapshot)));
        }
        if let Some(old) = view.subscriber.replace(tx.clone()) {
            let _ = old.try_send(Message::Replaced);
            old.close();
        }
        let controls = self.controls.clone();
        let backing = Arc::downgrade(&self.projection);
        thread::spawn(move || {
            let _ = serve(&socket, tx, rx, controls, backing);
            let _ = socket.shutdown(Shutdown::Both);
        });
    }
}

fn serve(
    socket: &UnixStream,
    tx: async_channel::Sender<Message>,
    rx: async_channel::Receiver<Message>,
    controls: mpsc::Sender<Control>,
    backing: std::sync::Weak<Mutex<Projection>>,
) -> Result<(), String> {
    write(socket, &Ok::<_, String>(()))?;
    let reader = socket.try_clone().map_err(failure)?;
    reader.set_read_timeout(None).map_err(failure)?;
    type Replies = HashMap<String, mpsc::Sender<Result<serde_json::Value, String>>>;
    let replies = Arc::new(Mutex::new(Replies::new()));
    let pending = replies.clone();
    thread::spawn(move || {
        while let Ok(input) = read::<Input>(&reader) {
            if tx.is_closed() {
                break;
            }
            match input {
                Input::Control(control) => {
                    let Some(view) = backing.upgrade() else { break };
                    let mut state = view.lock().unwrap_or_else(|e| e.into_inner());
                    if tx.is_closed() {
                        break;
                    }
                    if let vorkspace_core::agent::Decision::Send(message) = &control.decision {
                        if state.team_review {
                            // The accepted goal message must remain the sole
                            // source of this turn's result after a reconnect too.
                            state.publish(Update {
                                input_result: Some((
                                    message.id.clone(),
                                    Err("Wait until the team review finishes.".into()),
                                )),
                                input_refused: true,
                                ..Default::default()
                            });
                            continue;
                        }
                        let origin = request_origin(
                            state.session,
                            &message.id,
                            &message.text,
                            message.internal,
                        );
                        state.pending_origins.insert(message.id.clone(), origin);
                        // An Operator call may arrive before the input receipt.
                        let request = message
                            .internal
                            .then(|| peers::origin(&message.text))
                            .flatten()
                            .and_then(|o| o.request);
                        state
                            .pending_hops
                            .insert(message.id.clone(), (message.peer_hop, request));
                    }
                    if controls.send(control).is_err() {
                        break;
                    }
                }
                Input::Reply(id, value) => {
                    if let Some(reply) = pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                    {
                        let _ = reply.send(value);
                    }
                }
            }
        }
        tx.close();
        let _ = reader.shutdown(Shutdown::Both);
    });
    while let Ok(message) = rx.recv_blocking() {
        let output = match message {
            Message::Replaced => Output::Replaced,
            Message::Update(update) => Output::Update(update),
            Message::Call(call) => {
                let mut replies = replies.lock().unwrap_or_else(|e| e.into_inner());
                if replies.len() >= 32 || replies.contains_key(&call.request_id) {
                    let _ = call.reply.send(Err(
                        "This app request is already pending or the app is busy.".into(),
                    ));
                    continue;
                }
                replies.insert(call.request_id.clone(), call.reply);
                Output::Operator {
                    session: call.session,
                    request_id: call.request_id,
                    action: call.action,
                    input: call.input,
                    peer_hop: call.peer_hop,
                    peer_request: call.peer_request,
                    request_origin: call.request_origin,
                }
            }
        };
        write(socket, &output)?;
        if matches!(output,Output::Update(ref update) if update.finished()) {
            break;
        }
    }
    Ok(())
}

fn reply<T: Serialize + Send + 'static>(socket: UnixStream, value: Result<T, String>) {
    thread::spawn(move || {
        let _ = write(&socket, &value);
    });
}

struct Service {
    endpoint: Endpoint,
    active: HashMap<String, Live>,
    events: mpsc::Sender<Event>,
    stopping_tools: usize,
    // Connections remain open until their decoder returns, so the fd identifies
    // its slot. Reads can finish out of order without blocking the service loop.
    decoding: VecDeque<(RawFd, Option<(UnixStream, Request)>)>,
}

/// Bridge clients await replies on their own threads. A refused opening
/// must release them immediately, even if a client still holds a sender.
fn close_waiting_calls(waiting: Option<async_channel::Receiver<bridge::Call>>) {
    if let Some(calls) = waiting {
        calls.close();
        while let Ok(call) = calls.try_recv() {
            let _ = call.reply.send(Err(
                "The turn ended before the message was saved. The app action did not run.".into(),
            ));
        }
    }
}

impl Service {
    fn start(&mut self, socket: UnixStream, start: Start) {
        let (info, mut input, binary) = start.unpack();
        let session = info.session;
        if self.active.contains_key(&info.id)
            || self.active.values().any(|v| v.info.session == session)
        {
            reply::<()>(
                socket,
                Err("This conversation already has an active turn.".into()),
            );
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (controls, rx) = mpsc::channel();
        let projection = Arc::new(Mutex::new(Projection {
            team_review: input.team_review(),
            session,
            request_origin: request_origin(
                session,
                &input.message_id,
                &input.prompt,
                input.settings.internal_message && input.settings.habit_run_id.is_none(),
            ),
            peer_hop: input.settings.peer_hop,
            peer_request: if input.settings.internal_message && input.settings.peer_hop > 0 {
                peers::origin(&input.prompt)
                    .and_then(|o| o.request)
                    .or_else(|| tasks::report(&input.prompt).map(|(id, _)| id.to_owned()))
            } else {
                None
            },
            ..Default::default()
        }));
        // A review can return evidence but cannot use the app to fan out,
        // edit its own permissions, or contact another Bot.
        let (server, mut waiting) = if info.bot.is_some() && !input.compact && !input.team_review()
        {
            let (server, calls) = match bridge::Server::start() {
                Ok(pair) => pair,
                Err(error) => {
                    reply::<()>(socket, Err(error));
                    return;
                }
            };
            input.settings.environment = server.environment(session);
            (Some(server), Some(calls))
        } else {
            (None, None)
        };
        let id = info.id.clone();
        let live = Live {
            info,
            cancel: cancel.clone(),
            controls,
            projection: projection.clone(),
        };
        live.subscribe(socket, false);
        self.active.insert(id.clone(), live);
        let events = self.events.clone();
        let (updates, output) = async_channel::bounded(8);
        let endpoint = self.endpoint.clone();
        let task = thread::spawn(move || {
            let _server = server;
            // Each live turn has its own connection. One slow final commit
            // must not hold the mutex needed to interrupt a different CLI.
            let store = Store::open_existing(&endpoint.database).and_then(|store| {
                if Endpoint::for_database(store.database_path())?.socket != endpoint.socket {
                    return Err("The conversation database moved. Reopen Vorkspace.".into());
                }
                Ok(Arc::new(Mutex::new(store)))
            });
            match store {
                Ok(store) => turns::run(input, rx, store, cancel, updates, |_| binary),
                Err(status) => {
                    let _ = updates.send_blocking(Update {
                        transition: TurnTransition::settled(TurnOutcome::Failed),
                        status,
                        ..Default::default()
                    });
                }
            }
        });
        thread::spawn(move || {
            let mut terminal = None;
            while let Ok(update) = output.recv_blocking() {
                if update.finished() {
                    terminal = Some(Box::new(update));
                    break;
                }
                Projection::publish_turn(&projection, update, &mut waiting);
            }
            close_waiting_calls(waiting);
            let _ = task.join();
            let _ = events.send(Event::Done(id, terminal));
        });
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::ToolStopped => {
                self.stopping_tools -= 1;
            }
            Event::Done(id, terminal) => {
                if let Some(live) = self.active.remove(&id) {
                    let mut view = live.projection.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(update) = terminal {
                        view.publish(*update);
                    }
                    if let Some(tx) = view.subscriber.take() {
                        tx.close();
                    }
                }
            }
            Event::Connected(socket) => {
                // Pin a retiring runner before allowing the peer to send a
                // command. Never wait for a request or a slow writer on this loop.
                self.decoding.push_back((socket.as_raw_fd(), None));
                let events = self.events.clone();
                thread::spawn(move || {
                    let request = wire::accept(&socket).ok();
                    let _ = events.send(Event::Request(socket, request));
                });
            }
            Event::Request(socket, request) => {
                let index = self
                    .decoding
                    .iter()
                    .position(|(fd, _)| *fd == socket.as_raw_fd())
                    .expect("each decoder returns exactly once");
                if let Some(request) = request {
                    // A reopened GUI must see any Start sent before it connected.
                    // Never delay an interrupt for a known run behind another reader.
                    let ordered = match &request {
                        Request::List => true,
                        Request::Stop(id) | Request::Attach(id) => !self.active.contains_key(id),
                        _ => false,
                    };
                    if ordered && index != 0 {
                        self.decoding[index].1 = Some((socket, request));
                        return;
                    }
                    self.request(socket, request);
                }
                self.decoding.remove(index);
                while let Some((socket, request)) = self
                    .decoding
                    .front_mut()
                    .and_then(|(_, ready)| ready.take())
                {
                    self.decoding.pop_front();
                    self.request(socket, request);
                }
            }
        }
    }

    fn request(&mut self, socket: UnixStream, request: Request) {
        match request {
            Request::Start(start) => self.start(socket, *start),
            Request::List => reply(
                socket,
                Ok(self
                    .active
                    .values()
                    .map(|r| r.info.clone())
                    .collect::<Vec<_>>()),
            ),
            Request::Attach(id) => {
                if let Some(live) = self.active.get(&id) {
                    live.subscribe(socket, true);
                } else {
                    reply::<()>(
                        socket,
                        Err("This run has ended. Reloading the saved reply.".into()),
                    );
                }
            }
            Request::Stop(id) => {
                let found = self.active.get(&id);
                if let Some(run) = found {
                    run.cancel.store(true, Ordering::Relaxed);
                }
                reply(socket, Ok(found.is_some()));
            }
            Request::StopTool { run, pid, identity } => {
                let Some(run) = self.active.get(&run) else {
                    reply::<()>(socket, Err("This turn has already ended.".into()));
                    return;
                };
                let turn = process::TurnToken::from(&run.cancel);
                let events = self.events.clone();
                // A requested escalation must finish even if the GUI or turn exits.
                self.stopping_tools += 1;
                thread::spawn(move || {
                    let result = vorkspace_core::resources::stop_tool(pid, &identity, &turn);
                    reply(socket, result);
                    let _ = events.send(Event::ToolStopped);
                });
            }
            Request::Agents => {
                let mut roots = Vec::new();
                for agent in process::agents() {
                    if let Some(live) = self.active.values().find(|v| agent.turn.matches(&v.cancel))
                        && let Some(identity) = agent.identity
                    {
                        roots.push(Root {
                            run: live.info.id.clone(),
                            pid: agent.pid,
                            identity,
                        });
                    }
                }
                reply(socket, Ok(roots));
            }
        }
    }
}

fn listen(endpoint: &Endpoint) -> Result<(std::fs::File, UnixListener), String> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(endpoint.socket.with_extension("lock"))
        .map_err(failure)?;
    lock.try_lock().map_err(failure)?;
    if let Ok(stat) = fs::symlink_metadata(&endpoint.socket) {
        if !stat.file_type().is_socket() {
            return Err("Unexpected file at the runner socket.".into());
        }
        fs::remove_file(&endpoint.socket).map_err(failure)?;
    }
    let listener = UnixListener::bind(&endpoint.socket).map_err(failure)?;
    Ok((lock, listener))
}

pub fn serve_database(path: &Path) -> Result<(), String> {
    // The launching app passed one end of a private socket as standard input.
    let parent = unsafe { UnixStream::from_raw_fd(0) };
    let endpoint = Endpoint::for_database(path)?;
    let (_lock, listener) = match listen(&endpoint) {
        Ok(parts) => parts,
        Err(error) => {
            let _ = write(&parent, &Err::<(), _>(&error));
            return Err(error);
        }
    };
    let (events, rx) = mpsc::channel();
    let mut service = Service {
        endpoint,
        active: HashMap::new(),
        events: events.clone(),
        stopping_tools: 0,
        decoding: VecDeque::new(),
    };
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            if wire::authenticate(&socket).is_err() {
                continue;
            }
            if events.send(Event::Connected(socket)).is_err() {
                break;
            }
        }
    });
    write(&parent, &Ok::<_, String>(()))?;
    let _ = parent.shutdown(Shutdown::Both);
    loop {
        let event = if service.active.is_empty()
            && service.stopping_tools == 0
            && service.decoding.is_empty()
        {
            rx.recv_timeout(Duration::from_secs(3)).ok()
        } else {
            rx.recv().ok()
        };
        let Some(event) = event else { break };
        service.handle(event);
    }
    process::shutdown_all();
    let _ = fs::remove_file(&service.endpoint.socket);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkspace_core::agent::{Decision, LiveInput};

    fn origin(message: &str) -> vorkspace_core::bot::RequestOrigin {
        vorkspace_core::bot::RequestOrigin {
            session: 7,
            message_id: message.into(),
        }
    }

    fn queue_task_read(
        calls: &async_channel::Sender<bridge::Call>,
    ) -> mpsc::Receiver<Result<serde_json::Value, String>> {
        let (reply, result) = mpsc::channel();
        assert!(
            calls
                .try_send(bridge::Call {
                    request_origin: None,
                    run_id: None,
                    peer_hop: 0,
                    peer_request: None,
                    session: 7,
                    action: "tasks.read".into(),
                    request_id: "signed-build".into(),
                    input: serde_json::json!({"id":"T-1"}),
                    reply,
                })
                .is_ok()
        );
        result
    }

    #[test]
    fn stopping_before_acceptance_releases_the_queued_caller_without_dispatch() {
        let (calls, inbox) = async_channel::bounded(1);
        let result = queue_task_read(&calls);
        close_waiting_calls(Some(inbox));
        assert!(calls.is_closed());
        assert!(
            result
                .try_recv()
                .unwrap()
                .unwrap_err()
                .contains("did not run")
        );
    }

    #[test]
    fn early_bot_calls_follow_the_committed_opener_even_when_its_first_write_was_deferred() {
        let (messages, outgoing) = async_channel::bounded(8);
        let view = Arc::new(Mutex::new(Projection {
            session: 7,
            request_origin: Some(origin("answer")),
            subscriber: Some(messages),
            ..Default::default()
        }));
        let (calls, inbox) = async_channel::bounded(1);
        let mut waiting = Some(inbox);
        let result = queue_task_read(&calls);
        Projection::publish_turn(
            &view,
            Update {
                transition: TurnTransition::MessageAccepted("answer".into()),
                ..Default::default()
            },
            &mut waiting,
        );
        assert_eq!(waiting.as_ref().unwrap().len(), 1);
        assert!(
            matches!(outgoing.try_recv().unwrap(), Message::Update(update)
            if matches!(&update.transition, TurnTransition::MessageAccepted(id) if id == "answer"))
        );
        assert!(outgoing.is_empty());

        Projection::publish_turn(
            &view,
            Update {
                opening_committed: true,
                ..Default::default()
            },
            &mut waiting,
        );
        assert!(waiting.is_none());
        assert!(
            matches!(outgoing.try_recv().unwrap(), Message::Update(update) if update.opening_committed)
        );
        let reader = thread::spawn(move || {
            let Message::Call(call) = outgoing.recv_blocking().unwrap() else {
                panic!("expected the queued tool call after the opening commit");
            };
            assert_eq!(call.action, "tasks.read");
            assert_eq!(call.request_origin, Some(origin("answer")));
            call.reply.send(Ok(serde_json::Value::Null)).unwrap();
        });
        assert_eq!(
            result
                .recv_timeout(Duration::from_secs(3))
                .unwrap()
                .unwrap(),
            serde_json::Value::Null
        );
        drop(calls);
        reader.join().unwrap();
    }

    #[test]
    fn only_confirmed_live_input_transfers_the_origin_and_uncertainty_clears_it() {
        let (sender, receiver) = async_channel::bounded(2);
        let mut projection = Projection {
            request_origin: Some(origin("first")),
            subscriber: Some(sender),
            ..Default::default()
        };
        projection
            .pending_origins
            .insert("next".into(), Some(origin("second")));
        let (reply, result) = mpsc::channel();
        projection.app_call(bridge::Call {
            run_id: None,
            request_origin: None,
            peer_hop: 0,
            peer_request: None,
            session: 7,
            request_id: "task".into(),
            action: "tasks.start".into(),
            input: serde_json::json!({}),
            reply,
        });
        assert!(
            result
                .try_recv()
                .unwrap()
                .unwrap_err()
                .contains("confirmed")
        );
        projection.publish(Update {
            input_result: Some(("next".into(), Err("refused".into()))),
            input_refused: true,
            ..Default::default()
        });
        assert_eq!(projection.request_origin, Some(origin("first")));
        let _ = receiver.try_recv();
        projection
            .pending_origins
            .insert("next".into(), Some(origin("second")));
        projection.publish(Update {
            input_result: Some(("next".into(), Ok(()))),
            ..Default::default()
        });
        assert_eq!(projection.request_origin, Some(origin("second")));
        let _ = receiver.try_recv();
        projection
            .pending_origins
            .insert("lost".into(), Some(origin("third")));
        projection.publish(Update {
            input_result: Some(("lost".into(), Err("acknowledgement lost".into()))),
            ..Default::default()
        });
        assert_eq!(projection.request_origin, None);
    }

    #[test]
    fn peer_roots_are_explicit_and_legacy_or_user_text_cannot_supply_them() {
        let bot = vorkspace_core::bot::Bot::default();
        let prompt = peers::request_for(&bot, "Check", 0, "peer".into(), Some(origin("original")))
            .unwrap()
            .0;
        assert_eq!(
            request_origin(9, "accepted", &prompt, true),
            Some(origin("original"))
        );
        assert_eq!(
            request_origin(9, "accepted", &prompt, false),
            Some(vorkspace_core::bot::RequestOrigin {
                session: 9,
                message_id: "accepted".into()
            })
        );
        let legacy = peers::request(&bot, "Check", 0, "peer".into()).unwrap().0;
        assert_eq!(request_origin(9, "accepted", &legacy, true), None);
        assert_eq!(
            request_origin(9, "accepted", "ordinary internal message", true),
            None
        );
    }

    #[test]
    fn a_forward_during_pending_input_waits_for_its_confirmed_root() {
        for action in ["bots.send", "bots.create", "user.ask"] {
            let (sender, receiver) = async_channel::bounded(1);
            let mut projection = Projection {
                request_origin: Some(origin("first")),
                subscriber: Some(sender),
                ..Default::default()
            };
            projection
                .pending_origins
                .insert("next".into(), Some(origin("second")));
            let (reply, result) = mpsc::channel();
            projection.app_call(bridge::Call {
                run_id: None,
                request_origin: None,
                peer_hop: 0,
                peer_request: None,
                session: 7,
                request_id: "forward".into(),
                action: action.into(),
                input: serde_json::json!({}),
                reply,
            });
            assert!(
                result
                    .try_recv()
                    .unwrap()
                    .unwrap_err()
                    .contains("confirmed")
            );
            assert!(receiver.try_recv().is_err());
        }
    }

    #[test]
    fn live_work_changes_request_only_on_confirmed_delivery() {
        let mut view = Projection::default();
        view.pending_hops
            .insert("peer".into(), (2, Some("id".into())));
        let (reply, result) = mpsc::channel();
        view.app_call(bridge::Call {
            request_origin: None,
            run_id: None,
            peer_hop: 0,
            peer_request: None,
            session: 7,
            action: "tasks.start".into(),
            request_id: "early".into(),
            input: serde_json::json!({}),
            reply,
        });
        assert!(
            result
                .try_recv()
                .unwrap()
                .unwrap_err()
                .contains("confirmed")
        );
        view.publish(Update {
            input_result: Some(("peer".into(), Ok(()))),
            ..Default::default()
        });
        assert_eq!(view.peer_request.as_deref(), Some("id"));
        view.pending_hops.insert("user".into(), (0, None));
        view.publish(Update {
            input_result: Some(("user".into(), Ok(()))),
            ..Default::default()
        });
        assert_eq!(view.peer_request, None);
        assert_eq!(view.peer_depth(), 2);
    }

    #[test]
    fn a_team_review_refuses_new_prompts_but_keeps_answers_after_attach() {
        let (client, socket) = UnixStream::pair().unwrap();
        let timeout = Duration::from_secs(3);
        client.set_read_timeout(Some(timeout)).unwrap();
        let (messages, outgoing) = async_channel::bounded(2);
        let view = Arc::new(Mutex::new(Projection {
            team_review: true,
            request_origin: Some(origin("original")),
            subscriber: Some(messages.clone()),
            ..Default::default()
        }));
        let (controls, provider) = mpsc::channel();
        let backing = Arc::downgrade(&view);
        let runner = thread::spawn(move || {
            serve(&socket, messages, outgoing, controls, backing).unwrap();
        });
        read::<Result<(), String>>(&client).unwrap().unwrap();
        for (id, internal) in [("user", false), ("peer", true)] {
            write(
                &client,
                &Input::Control(Control {
                    id: id.into(),
                    decision: Decision::Send(LiveInput {
                        id: id.into(),
                        text: "new scope".into(),
                        attachments: vec![],
                        internal,
                        peer_hop: u8::from(internal),
                    }),
                }),
            )
            .unwrap();
            let Output::Update(update) = read::<Output>(&client).unwrap() else {
                panic!("expected a refusal")
            };
            // The refusal-vs-uncertainty bit belongs only to the runner.
            // The observer receives the exact error and originating input ID.
            assert_eq!(
                update.input_result,
                Some((
                    id.into(),
                    Err("Wait until the team review finishes.".into())
                ))
            );
            let state = view.lock().unwrap();
            assert_eq!(state.request_origin, Some(origin("original")));
            assert!(state.pending_origins.is_empty() && state.pending_hops.is_empty());
        }
        write(
            &client,
            &Input::Control(Control {
                id: "question".into(),
                decision: Decision::Answer(vec![vec!["Yes".into()]]),
            }),
        )
        .unwrap();
        // The first control to reach the provider must be the answer.
        let control = provider.recv_timeout(timeout).unwrap();
        assert_eq!(control.id, "question");
        assert!(matches!(control.decision, Decision::Answer(_)));
        assert!(provider.try_recv().is_err());
        drop(client);
        runner.join().unwrap();
    }

    #[test]
    fn operator_frame_carries_the_runner_hop_without_a_prior_update() {
        let (client, socket) = UnixStream::pair().unwrap();
        let timeout = Duration::from_secs(3);
        client.set_read_timeout(Some(timeout)).unwrap();
        let (messages, outgoing) = async_channel::bounded(2);
        let view = Arc::new(Mutex::new(Projection {
            peer_hop: 2,
            subscriber: Some(messages.clone()),
            ..Default::default()
        }));
        let (controls, provider) = mpsc::channel();
        let backing = Arc::downgrade(&view);
        let runner = thread::spawn(move || {
            serve(&socket, messages, outgoing, controls, backing).unwrap();
        });
        read::<Result<(), String>>(&client).unwrap().unwrap();

        let header = peers::request(
            &vorkspace_core::bot::Bot::default(),
            "Continue",
            3,
            "asked".into(),
        )
        .unwrap()
        .0;
        for (id, hop) in [("peer", 4), ("user", 0)] {
            write(
                &client,
                &Input::Control(Control {
                    id: id.into(),
                    decision: Decision::Send(LiveInput {
                        id: id.into(),
                        text: header.clone(),
                        attachments: Vec::new(),
                        internal: hop != 0,
                        peer_hop: hop,
                    }),
                }),
            )
            .unwrap();
            assert_eq!(provider.recv_timeout(timeout).unwrap().id, id);
        }

        let (reply, result) = mpsc::channel();
        view.lock().unwrap().app_call(bridge::Call {
            request_origin: None,
            run_id: None,
            peer_hop: 0,
            peer_request: None,
            session: 1,
            action: "bots.list".into(),
            request_id: "forward".into(),
            input: serde_json::json!({}),
            reply,
        });
        let Output::Operator {
            request_id,
            peer_hop,
            peer_request,
            ..
        } = read::<Output>(&client).unwrap()
        else {
            panic!("expected the Operator request ahead of any view update");
        };
        assert_eq!(peer_hop, 4);
        assert_eq!(peer_request, None, "pending input cannot own a call");
        write(
            &client,
            &Input::Reply(request_id, Ok(serde_json::Value::Null)),
        )
        .unwrap();
        assert_eq!(
            result.recv_timeout(timeout).unwrap(),
            Ok(serde_json::Value::Null)
        );

        {
            let mut view = view.lock().unwrap();
            view.publish(Update {
                input_result: Some(("peer".into(), Err("Refused".into()))),
                input_refused: true,
                ..Default::default()
            });
            assert_eq!(view.peer_depth(), 2);
            assert_eq!(view.peer_request, None);
            view.pending_hops.insert("unconfirmed".into(), (4, None));
            view.publish(Update {
                input_result: Some(("unconfirmed".into(), Err("Lost acknowledgement".into()))),
                ..Default::default()
            });
            view.pending_hops.insert("nearer".into(), (1, None));
            assert_eq!(view.peer_depth(), 4);
        }
        for _ in 0..2 {
            assert!(matches!(
                read::<Output>(&client).unwrap(),
                Output::Update(_)
            ));
        }
        drop(client);
        assert!(matches!(
            provider.recv_timeout(timeout),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        runner.join().unwrap();
    }
}
