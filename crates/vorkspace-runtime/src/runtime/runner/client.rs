use super::*;
use std::{
    io,
    os::{fd::OwnedFd, unix::process::CommandExt},
    process::{Command, Stdio},
};
use vorkspace_core::process::{Agent, TurnToken};

impl Endpoint {
    // Only a new Send may launch a runner. Reconnect, Stop and inspections
    // never launch one and can never cause an old prompt to run again.
    fn start_if_needed(&self) -> Result<UnixStream, String> {
        static START: Mutex<()> = Mutex::new(());
        let _lock = START.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(socket) = self.connect()? {
            return Ok(socket);
        }
        let (parent, child) = UnixStream::pair().map_err(failure)?;
        parent
            .set_read_timeout(Some(Duration::from_secs(8)))
            .map_err(failure)?;
        let mut command = Command::new(std::env::current_exe().map_err(failure)?);
        command
            .arg("--vorkspace-runner")
            .arg(&self.database)
            .stdin(Stdio::from(OwnedFd::from(child)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .current_dir("/");
        // Detach the runner before exec; the app may exit at any point.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut process = command.spawn().map_err(failure)?;
        drop(command);
        std::thread::spawn(move || {
            let _ = process.wait();
        });
        read::<Result<(), String>>(&parent)??;
        self.connect()?
            .ok_or_else(|| "The Vorkspace runner failed to start.".to_string())
    }

    fn query<T: serde::de::DeserializeOwned>(&self, request: Request) -> Result<Option<T>, String> {
        let Some(socket) = self.connect()? else {
            return Ok(None);
        };
        write(&socket, &request)?;
        read::<Result<T, String>>(&socket)?.map(Some)
    }

    pub fn active(&self) -> Result<Vec<ActiveRun>, String> {
        Ok(self.query(Request::List)?.unwrap_or_default())
    }

    pub fn agents(&self, owners: &HashMap<String, (i64, TurnToken)>) -> Result<Vec<Agent>, String> {
        let roots = self
            .query::<Vec<Root>>(Request::Agents)?
            .unwrap_or_default();
        Ok(roots
            .into_iter()
            .filter_map(|root| {
                let (session, turn) = owners.get(&root.run)?;
                Some(Agent {
                    session: *session,
                    turn: turn.clone(),
                    pid: root.pid,
                    identity: Some(root.identity),
                })
            })
            .collect())
    }

    pub fn stop(&self, id: &str) -> Result<bool, String> {
        Ok(self.query(Request::Stop(id.into()))?.unwrap_or(false))
    }

    pub fn stop_tool(&self, run: String, pid: u32, identity: String) -> Result<(), String> {
        self.query(Request::StopTool { run, pid, identity })?
            .ok_or_else(|| "This turn has already ended.".into())
    }

    pub fn request_stop(&self, id: &str, updates: Option<&async_channel::WeakSender<Update>>) {
        // Stop is an explicit decision. Quit closes admission to new work,
        // but must not revoke a Stop already requested for this exact ID.
        let began = std::time::Instant::now();
        let mut delay = Duration::ZERO;
        loop {
            let result = self.query::<bool>(Request::Stop(id.into()));
            if matches!(&result, Ok(Some(_))) {
                return;
            }
            // Stop is scoped to an exact run and is idempotent. A failed
            // control socket must not cancel the user's Stop intent.
            let observing = self.accepting.load(Ordering::Acquire)
                && updates
                    .and_then(|tx| tx.upgrade())
                    .is_some_and(|tx| !tx.is_closed());
            if (observing || began.elapsed() < Duration::from_secs(2))
                && matches!(self.has_owner(), Ok(true))
            {
                delay = next_retry(delay);
                std::thread::sleep(delay);
                continue;
            }
            if let Err(error) = result {
                if observing && let Some(tx) = updates.and_then(|tx| tx.upgrade()) {
                    let _ = tx.send_blocking(Update {
                        transition: crate::runtime::TurnTransition::StopFailed(error),
                        ..Default::default()
                    });
                } else {
                    eprintln!("Stop was not confirmed by the runner: {error}");
                }
            }
            return;
        }
    }

    pub fn configure_idle(&self, idle: Idle) -> Result<(), String> {
        self.query::<()>(Request::Idle(idle)).map(|_| ())
    }

    pub fn set_accepting(&self, accepting: bool) {
        self.accepting.store(accepting, Ordering::SeqCst);
    }

    fn begin(
        &self,
        id: &str,
        input: TurnInput,
        idle: Idle,
        cancel: &AtomicBool,
    ) -> Result<UnixStream, String> {
        use std::io::Write;
        let frame = wire::encode(&Request::Start(Box::new(Start::new(
            id.into(),
            input,
            idle,
        ))))?;
        let mut socket = self.start_if_needed()?;
        // Handoff begins here, after settings, binary lookup, encoding and startup.
        if cancel.load(Ordering::Acquire) || !self.accepting.load(Ordering::SeqCst) {
            return Err("Stopped before sending.".into());
        }
        socket.write_all(&frame).map_err(failure)?;
        Ok(socket)
    }

    // Never replay Start, live input or decisions. Only the attachment is
    // retried while its helper still owns the endpoint.
    fn attach(
        &self,
        id: &str,
        updates: &async_channel::Sender<Update>,
    ) -> Result<UnixStream, ObserveError> {
        let mut delay = Duration::ZERO;
        while self.accepting.load(Ordering::Acquire) && !updates.is_closed() {
            if let Ok(Some(socket)) = self.connect()
                && self.accepting.load(Ordering::Acquire)
                && write(&socket, &Request::Attach(id.into())).is_ok()
            {
                return Ok(socket);
            }
            if !matches!(self.has_owner(), Ok(true)) {
                break;
            }
            delay = next_retry(delay);
            std::thread::sleep(delay);
        }
        Err(ObserveError::Detached)
    }

    pub fn observe(
        &self,
        id: String,
        start: Option<(TurnInput, Idle)>,
        channels: Channels,
    ) -> Result<(), ObserveError> {
        let mut opening = start.is_some();
        let mut socket = match start {
            Some((input, idle)) => self
                .begin(&id, input, idle, &channels.cancel)
                .map_err(ObserveError::Rejected)?,
            None => self.attach(&id, &channels.updates)?,
        };
        let slot = Arc::new(Mutex::new(None));
        let mut controls = Some(channels.controls);
        let mut delay = Duration::ZERO;
        loop {
            let accepted = read::<Result<(), String>>(&socket);
            match accepted {
                Ok(Ok(())) => {
                    if let Some(rx) = controls.take() {
                        if channels.cancel.load(Ordering::Acquire) {
                            let endpoint = self.clone();
                            let id = id.clone();
                            let updates = channels.updates.downgrade();
                            std::thread::spawn(move || endpoint.request_stop(&id, Some(&updates)));
                        }
                        forward_controls(
                            rx,
                            slot.clone(),
                            channels.updates.downgrade(),
                            self.accepting.clone(),
                        );
                    }
                    let started = std::time::Instant::now();
                    let done = receive(
                        &id,
                        &socket,
                        &slot,
                        &channels.updates,
                        channels.bot_sender.as_ref(),
                    )
                    .is_ok();
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    let _ = socket.shutdown(Shutdown::Both);
                    if done {
                        return Ok(());
                    }
                    if started.elapsed() > Duration::from_secs(3) {
                        delay = Duration::ZERO;
                    }
                }
                Ok(Err(error)) if opening => return Err(ObserveError::Rejected(error)),
                Ok(Err(_)) => return Err(ObserveError::Detached),
                Err(_) => {}
            }
            if channels.updates.is_closed() || !self.accepting.load(Ordering::Acquire) {
                return Err(ObserveError::Detached);
            }
            if delay.is_zero() {
                let _ = channels.updates.send_blocking(Update {
                    transition: crate::runtime::TurnTransition::Reconnecting,
                    status: "Reconnecting…".into(),
                    ..Default::default()
                });
            } else {
                std::thread::sleep(delay);
            }
            delay = next_retry(delay);
            opening = false;
            socket = self.attach(&id, &channels.updates)?;
        }
    }
}

fn next_retry(delay: Duration) -> Duration {
    (delay * 2).clamp(Duration::from_millis(150), Duration::from_secs(2))
}

#[derive(Debug)]
pub enum ObserveError {
    Rejected(String),
    Detached,
}

type Writer = Arc<Mutex<Option<Arc<UnixStream>>>>;

fn forward_controls(
    rx: mpsc::Receiver<Control>,
    slot: Writer,
    updates: async_channel::WeakSender<Update>,
    accepting: Arc<AtomicBool>,
) {
    std::thread::spawn(move || {
        while let Ok(control) = rx.recv() {
            if !accepting.load(Ordering::Acquire) {
                break;
            }
            let mut writer = slot.lock().unwrap_or_else(|e| e.into_inner());
            let input = Input::Control(control);
            if let Some(socket) = writer.as_ref() {
                if write(socket, &input).is_ok() {
                    continue;
                }
                let _ = socket.shutdown(Shutdown::Both);
                *writer = None;
            }
            drop(writer);
            if let Some(updates) = updates.upgrade() {
                let status="The runner did not confirm delivery. Check the conversation before trying again.".to_string();
                let input_result = match input {
                    Input::Control(Control {
                        decision: vorkspace_core::agent::Decision::Send(message),
                        ..
                    }) => Some((message.id, Err(status.clone()))),
                    _ => None,
                };
                let _ = updates.send_blocking(Update {
                    status,
                    input_result,
                    ..Default::default()
                });
            }
        }
    });
}

fn receive(
    id: &str,
    socket: &UnixStream,
    slot: &Writer,
    updates: &async_channel::Sender<Update>,
    bot_sender: Option<&async_channel::Sender<bridge::Call>>,
) -> Result<(), String> {
    socket.set_read_timeout(None).map_err(failure)?;
    let outgoing = Arc::new(socket.try_clone().map_err(failure)?);
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(outgoing.clone());
    loop {
        match read::<Output>(socket)? {
            Output::Replaced => return Ok(()),
            Output::Update(update) => {
                let done = update.finished();
                if updates.send_blocking(*update).is_err() || done {
                    return Ok(());
                }
            }
            Output::Operator {
                session,
                request_id,
                action,
                input,
                peer_hop,
            } => {
                let (reply, rx) = mpsc::channel();
                let call = bridge::Call {
                    run_id: Some(id.into()),
                    peer_hop,
                    session,
                    request_id: request_id.clone(),
                    action,
                    input,
                    reply,
                };
                if let Some(sender) = bot_sender {
                    let _ = sender.try_send(call);
                } else {
                    drop(call);
                }
                let target = slot.clone();
                let source = outgoing.clone();
                std::thread::spawn(move || {
                    let value = rx
                        .recv_timeout(Duration::from_secs(55))
                        .unwrap_or_else(|_| {
                            Err("Vorkspace did not confirm the requested action.".into())
                        });
                    let guard = target.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(current) = guard.as_ref().filter(|s| Arc::ptr_eq(&source, s)) {
                        let _ = write(current, &Input::Reply(request_id, value));
                    }
                });
            }
        }
    }
}

pub struct Channels {
    pub cancel: Arc<AtomicBool>,
    pub controls: mpsc::Receiver<Control>,
    pub updates: async_channel::Sender<Update>,
    pub bot_sender: Option<async_channel::Sender<bridge::Call>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{TurnOutcome, TurnTransition};
    use std::{
        fs::File,
        io::{Read, Write},
        os::unix::net::UnixListener,
        time::Instant,
    };
    use vorkspace_core::agent::{Approval, Decision};

    const TIMEOUT: Duration = Duration::from_secs(8);

    fn listener() -> (tempfile::TempDir, Endpoint, File, UnixListener) {
        let dir = tempfile::Builder::new()
            .prefix("vkr-test-")
            .tempdir_in("/private/tmp")
            .unwrap();
        let endpoint = Endpoint {
            database: dir.path().join("db"),
            socket: dir.path().join("runner.sock"),
            accepting: Arc::new(AtomicBool::new(true)),
        };
        let lock = File::create(endpoint.socket.with_extension("lock")).unwrap();
        lock.lock().unwrap();
        let listener = UnixListener::bind(&endpoint.socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        (dir, endpoint, lock, listener)
    }

    fn incoming(listener: &UnixListener) -> UnixStream {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(false).unwrap();
                    wire::authenticate(&socket).unwrap();
                    return socket;
                }
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("Fixture did not receive a connection: {error}"),
            }
        }
    }

    fn pending(socket: &UnixStream) {
        assert!(matches!(wire::accept(socket).unwrap(), Request::Attach(run) if run == "held"));
        write(socket, &Ok::<_, String>(())).unwrap();
        write(
            socket,
            &Output::Update(Box::new(Update {
                reconnected: true,
                approvals: vec![Approval {
                    id: "approval".into(),
                    title: "Fixture approval".into(),
                    detail: String::new(),
                    can_remember: false,
                }],
                ..Default::default()
            })),
        )
        .unwrap();
    }

    fn update(out: &async_channel::Receiver<Update>) -> Update {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            match out.try_recv() {
                Ok(update) => return update,
                Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("Fixture did not receive an update: {error}"),
            }
        }
    }

    #[test]
    fn incompatible_live_runner_receives_no_application_data() {
        let (_dir, endpoint, _lock, listener) = listener();
        let task = std::thread::spawn(move || endpoint.connect());
        let mut socket = incoming(&listener);
        socket.write_all(b"VKR1").unwrap();
        assert_eq!(socket.read(&mut [0]).unwrap(), 0);
        let error = task.join().unwrap().unwrap_err();
        assert!(error.contains("Incompatible Vorkspace runner"));
    }

    #[test]
    fn reconnect_restores_a_pending_approval_without_replaying_a_control() {
        let (_dir, endpoint, _lock, listener) = listener();
        let (updates, out) = async_channel::bounded(8);
        let (send, controls) = mpsc::channel();
        let task = std::thread::spawn(move || {
            endpoint.observe(
                "held".into(),
                None,
                Channels {
                    cancel: Arc::new(AtomicBool::new(false)),
                    controls,
                    updates,
                    bot_sender: None,
                },
            )
        });
        let first = incoming(&listener);
        pending(&first);
        assert_eq!(update(&out).approvals[0].id, "approval");
        drop(first);
        assert_eq!(update(&out).status, "Reconnecting…");
        let answer = || Control {
            id: "approval".into(),
            decision: Decision::Allow,
        };
        send.send(answer()).unwrap();
        assert!(update(&out).status.contains("did not confirm"));

        // Keep the service lock, but drop its handshake repeatedly. This
        // includes a failure window longer than the original retry budget.
        for _ in 0..4 {
            drop(incoming(&listener));
        }
        let restored = incoming(&listener);
        pending(&restored);
        assert_eq!(update(&out).approvals[0].id, "approval");
        restored
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert!(
            read::<Input>(&restored).is_err(),
            "Replayed a detached approval"
        );
        restored.set_read_timeout(Some(TIMEOUT)).unwrap();
        send.send(answer()).unwrap();
        assert!(
            matches!(read::<Input>(&restored).unwrap(), Input::Control(Control { id, decision: Decision::Allow }) if id == "approval")
        );
        write(
            &restored,
            &Output::Update(Box::new(Update {
                transition: TurnTransition::settled(TurnOutcome::Completed),
                ..Default::default()
            })),
        )
        .unwrap();
        assert!(task.join().unwrap().is_ok());
    }

    #[test]
    fn stop_keeps_its_run_identity_through_handshake_failures() {
        let (_dir, endpoint, _lock, listener) = listener();
        let (updates, out) = async_channel::bounded(1);
        let weak = updates.downgrade();
        let task = std::thread::spawn(move || endpoint.request_stop("held", Some(&weak)));
        for _ in 0..4 {
            drop(incoming(&listener));
        }
        let socket = incoming(&listener);
        assert!(matches!(wire::accept(&socket).unwrap(), Request::Stop(run) if run == "held"));
        write(&socket, &Ok::<_, String>(true)).unwrap();
        task.join().unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn observer_ends_when_its_helper_retires_or_the_app_quits() {
        for quit in [false, true] {
            let (_dir, endpoint, lock, listener) = listener();
            let owner = endpoint.clone();
            let (updates, _out) = async_channel::bounded(1);
            let (_send, controls) = mpsc::channel();
            let (done, finished) = mpsc::channel();
            let task = std::thread::spawn(move || {
                let result = endpoint.observe(
                    "held".into(),
                    None,
                    Channels {
                        cancel: Arc::new(AtomicBool::new(false)),
                        controls,
                        updates,
                        bot_sender: None,
                    },
                );
                let _ = done.send(result);
            });
            let socket = incoming(&listener);
            if quit {
                owner.set_accepting(false);
            } else {
                drop(listener);
                drop(lock);
            }
            drop(socket);
            assert!(matches!(
                finished.recv_timeout(TIMEOUT).unwrap(),
                Err(ObserveError::Detached)
            ));
            task.join().unwrap();
        }
    }
}
