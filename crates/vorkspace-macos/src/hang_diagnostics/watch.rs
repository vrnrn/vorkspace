//! A stalled UI can't report on itself. Arm one deadline per burst of work,
//! then let the writer sleep indefinitely as soon as there is nothing to check.
use super::*;
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
};

const CAPACITY: usize = 8;
const SHUTDOWN: Duration = Duration::from_millis(200);

enum Message {
    Wake(Instant),
    Finished(Box<Incident>),
}

#[derive(Default)]
struct Live {
    current: Option<(Work, Instant)>,
    armed: bool,
}

impl Live {
    fn begin(&mut self, work: Work, start: Instant) -> bool {
        self.current = Some((work, start));
        !std::mem::replace(&mut self.armed, true)
    }
    fn inspect(&mut self, now: Instant) -> (Option<Duration>, Option<Span>) {
        if let Some((work, start)) = self.current {
            let elapsed = now.saturating_duration_since(start);
            if elapsed < ACTIVE_THRESHOLD {
                return (Some(ACTIVE_THRESHOLD - elapsed), None);
            }
            self.armed = false;
            self.current = None;
            return (
                None,
                Some(Span {
                    work,
                    start,
                    elapsed,
                    depth: 0,
                }),
            );
        }
        self.armed = false;
        (None, None)
    }
}

pub(super) struct Writer {
    live: Arc<Mutex<Live>>,
    send: Option<SyncSender<Message>>,
    done: Receiver<()>,
    missed: usize,
}
impl Writer {
    pub(super) fn open(path: PathBuf, start: Instant) -> io::Result<Self> {
        let live = Arc::new(Mutex::new(Live::default()));
        let (tx, rx) = mpsc::sync_channel(CAPACITY);
        let (finish, done) = mpsc::channel();
        let shared = live.clone();
        let run = Run::new();
        std::thread::Builder::new()
            .name("diagnostics".into())
            .spawn(move || {
                let mut sink = Sink::new(path);
                let mut deadline = None::<Instant>;
                while !sink.disabled {
                    let message = match deadline {
                        None => rx.recv().ok(),
                        Some(at) => {
                            match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                                Ok(m) => Some(m),
                                Err(RecvTimeoutError::Disconnected) => None,
                                Err(RecvTimeoutError::Timeout) => {
                                    let now = Instant::now();
                                    // Never hold the shared lock across a file operation.
                                    let (wait, candidate) = shared.lock().unwrap().inspect(now);
                                    deadline = wait.map(|d| now + d);
                                    if let Some(span) = candidate {
                                        sink.record(&Active::new(&run, start, span));
                                    }
                                    continue;
                                }
                            }
                        }
                    };
                    match message {
                        Some(Message::Finished(incident)) => {
                            sink.record(&Record::new(&run, start, *incident))
                        }
                        Some(Message::Wake(at)) => deadline = Some(at),
                        None => break,
                    }
                }
                sink.flush();
                drop(sink);
                let _ = finish.send(());
            })?;
        Ok(Self {
            live,
            send: Some(tx),
            done,
            missed: 0,
        })
    }
    pub(super) fn begin(&mut self, work: Work, start: Instant) {
        let mut live = self.live.lock().unwrap();
        if live.begin(work, start)
            && self
                .send
                .as_ref()
                .unwrap()
                .try_send(Message::Wake(start + ACTIVE_THRESHOLD))
                .is_err()
        {
            live.armed = false;
        }
    }
    pub(super) fn finish(&mut self, incident: Option<Incident>) {
        self.live.lock().unwrap().current = None;
        if let Some(mut incident) = incident {
            incident.lost = self.missed;
            if self
                .send
                .as_ref()
                .unwrap()
                .try_send(Message::Finished(Box::new(incident)))
                .is_err()
            {
                self.missed = self.missed.saturating_add(1);
            } else {
                self.missed = 0;
            }
        }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.send.take();
        let _ = self.done.recv_timeout(SHUTDOWN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_burst_reuses_one_deadline_and_checks_only_the_task_still_running() {
        let t = Instant::now();
        let mut live = Live::default();
        assert!(live.begin(Work::Paint, t));
        let later = t + Duration::from_millis(100);
        assert!(!live.begin(Work::Layout, later));
        let (remaining, slow) = live.inspect(t + ACTIVE_THRESHOLD);
        assert_eq!(remaining, Some(Duration::from_millis(100)));
        assert!(slow.is_none());
        let (remaining, slow) = live.inspect(later + ACTIVE_THRESHOLD);
        assert_eq!(remaining, None);
        assert!(matches!(slow.unwrap().work, Work::Layout));
        assert!(live.inspect(later + ACTIVE_THRESHOLD * 4).1.is_none());
        assert!(live.begin(Work::Paint, later + ACTIVE_THRESHOLD * 5));
        live.current = None;
        let (remaining, slow) = live.inspect(later + ACTIVE_THRESHOLD * 6);
        assert!(slow.is_none() && remaining.is_none());
    }
}
