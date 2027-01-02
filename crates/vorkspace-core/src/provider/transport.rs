//! One provider child and its three pipes. The turn owns input and receives
//! complete frames and reaps the process when the operation ends.
use super::*;
use std::{
    io::{self, PipeWriter},
    os::fd::AsRawFd,
    process::ChildStdin,
};

pub(super) struct Wire {
    pub child: std::process::Child,
    pub stdin: Input,
    last_exit_check: Instant,
    rx: frames::Receiver<Result<frames::Frame, String>>,
    shutdown: Option<PipeWriter>,
    reader: Option<thread::JoinHandle<()>>,
    stderr_reader: Option<thread::JoinHandle<Vec<u8>>>,
    stop_targets: Option<Vec<(u32, String)>>,
    registration: process::Registration,
    _cli: Option<std::fs::File>,
}
impl Wire {
    pub(super) fn recv_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Result<frames::Frame, String>, mpsc::RecvTimeoutError> {
        const CHECK_EXIT: Duration = Duration::from_millis(500);
        let until = Instant::now() + timeout;
        loop {
            if self.last_exit_check.elapsed() >= CHECK_EXIT {
                self.last_exit_check = Instant::now();
                if self.shutdown.is_some() && process::exited(&self.child) {
                    self.shutdown.take();
                }
            }
            let remaining = until.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(remaining.min(CHECK_EXIT)) {
                Err(mpsc::RecvTimeoutError::Timeout) if remaining > CHECK_EXIT => continue,
                result => return result,
            }
        }
    }

    pub(super) fn spawn(command: &mut Command, request: &Request) -> Result<Self, String> {
        Self::spawn_with_budget(command, request, frames::Budget::new())
    }
    fn spawn_with_budget(
        command: &mut Command,
        request: &Request,
        budget: frames::Budget,
    ) -> Result<Self, String> {
        let cli = crate::cli::in_use(request.kind)?;
        let (closed, shutdown) =
            io::pipe().map_err(|e| format!("Cannot open provider pipes: {e}"))?;
        let closed = Arc::new(closed);
        let mut child = command.spawn().map_err(|e| {
            format!(
                "Cannot start {} at {}: {e}",
                request.kind.label(),
                request.binary.display()
            )
        })?;
        let registration = process::register(child.id());
        let stdout = process::Output::new(child.stdout.take().unwrap(), closed.clone());
        let stderr = process::Output::new(child.stderr.take().unwrap(), closed);
        let stdin =
            Input::open(child.stdin.take().expect("piped provider stdin")).map_err(|error| {
                let _ = process::terminate(&mut child, &registration);
                format!("Could not open provider input: {error}")
            })?;
        let (tx, rx) = frames::channel(budget.clone());
        let reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match frames::read_line(&mut reader, &budget) {
                    Ok(None) => break,
                    Ok(Some(bytes)) => {
                        if tx.send(Ok(bytes)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error));
                        break;
                    }
                }
            }
        });
        let stderr_reader = thread::spawn(move || {
            let mut tail = Vec::new();
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0; 4096];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&chunk[..n]);
                let excess = tail.len().saturating_sub(8192);
                tail.drain(..excess);
            }
            tail
        });
        Ok(Self {
            child,
            stdin,
            rx,
            last_exit_check: Instant::now(),
            shutdown: Some(shutdown),
            reader: Some(reader),
            stderr_reader: Some(stderr_reader),
            stop_targets: None,
            registration,
            _cli: cli,
        })
    }

    pub(super) fn exit_diagnostic(&mut self) -> String {
        // stdout and stderr reach EOF independently. Wake the stderr reader
        // after exit so tools inheriting the descriptor cannot hold it open.
        process::wait_for_exit(&self.child, Duration::from_millis(100));
        self.shutdown.take();
        let bytes = self
            .stderr_reader
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    // Let the CLI flush its session on stdin EOF. Drain RPC output while
    // it closes. Drop still enforces teardown if it gets stuck.
    pub(super) fn close_input(
        &mut self,
        timeout: Duration,
        mut on_frame: impl FnMut(&[u8]),
    ) -> bool {
        self.stdin.pipe.take();
        let until = Instant::now() + timeout;
        // A fast exit can leave complete frames in the reader's queue.
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if self.stdin.cancelled() || left.is_zero() {
                return process::exited(&self.child);
            }
            let wait = left.min(Duration::from_millis(50));
            match self.rx.recv_timeout(wait) {
                Ok(Ok(line)) => on_frame(&line),
                Ok(Err(_)) => {}
                Err(_) if process::exited(&self.child) => return true,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    process::wait_for_exit(&self.child, wait);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub(super) fn finish_omp(&mut self) -> Result<(), String> {
        if !self.close_input(Duration::from_secs(2), |_| {}) {
            if self.stdin.cancelled() {
                return Err("Stopped".into());
            }
            return Err("omp did not confirm saving its session before exit.".into());
        }
        let diagnostic = self.exit_diagnostic();
        let status =
            process::terminate(&mut self.child, &self.registration).map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "omp could not confirm its saved session ({status}). {diagnostic}"
            ));
        }
        Ok(())
    }

    fn capture_stop_targets(&self) -> Vec<(u32, String)> {
        let pid = self.child.id();
        self.registration
            .birth_stamp()
            .and_then(|stamp| crate::resources::descendant_targets(pid, stamp).ok())
            .unwrap_or_default()
    }

    pub(super) fn begin_stop(&mut self) {
        // The provider can exit after acknowledging the interrupt, leaving
        // separately grouped tools reparented by the time the wire drops.
        if self.stop_targets.is_none() {
            self.stop_targets = Some(self.capture_stop_targets());
        }
        self.stdin.begin_stop();
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        // Wake both byte-admission and count-admission waiters before joining.
        self.rx.close();
        self.shutdown.take();
        if self.stop_targets.is_some() || self.stdin.cancelled() {
            let mut targets = self.stop_targets.take().unwrap_or_default();
            targets.extend(self.capture_stop_targets());
            targets.sort_unstable();
            targets.dedup();
            process::signal_verified(&targets, libc::SIGKILL);
        }
        let _ = process::terminate(&mut self.child, &self.registration);
        if let Some(t) = self.reader.take() {
            let _ = t.join();
        }
        if let Some(t) = self.stderr_reader.take() {
            let _ = t.join();
        }
    }
}

// Stop must be able to interrupt a stalled pipe. A partially written frame
// permanently closes this input to further protocol commands.
pub(super) struct Input {
    pipe: Option<ChildStdin>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    stop_at: Option<Instant>,
    broken: bool,
    pub(super) wrote_bytes: bool,
}
impl Input {
    fn open(pipe: ChildStdin) -> io::Result<Self> {
        let fd = pipe.as_raw_fd();
        // SAFETY: the owned pipe keeps fd open. Preserve its existing status flags.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self {
            pipe: Some(pipe),
            cancel: None,
            stop_at: None,
            broken: false,
            wrote_bytes: false,
        })
    }
    fn cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|cancel| cancel.load(Ordering::Acquire))
    }

    fn begin_stop(&mut self) {
        self.cancel = None;
        self.stop_at = Some(Instant::now() + Duration::from_secs(1));
    }
    pub(super) fn reply_deadline(&self) -> Instant {
        self.stop_at
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(1))
    }
    pub(super) fn expired(&self) -> bool {
        self.stop_at
            .is_some_and(|deadline| Instant::now() >= deadline)
    }
    pub(super) fn broken(&self) -> bool {
        self.broken
    }

    /// A small last request must not hold up completion behind a full pipe.
    /// This pipe is nonblocking and there are no subsequent writes.
    pub(super) fn try_final_request(&mut self, request: Value) -> bool {
        if self.broken || self.cancelled() {
            return false;
        }
        let Ok(bytes) = encode_frame(&request) else {
            return false;
        };
        self.pipe
            .as_mut()
            .is_some_and(|pipe| pipe.write(&bytes).ok() == Some(bytes.len()))
    }

    fn frame(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        let deadline = self
            .stop_at
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(15));
        while !bytes.is_empty() {
            if self.cancelled() {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "Stopped"));
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Provider stdin write timed out",
                ));
            }
            let pipe = self.pipe.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
            match pipe.write(bytes) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.wrote_bytes = true;
                    bytes = &bytes[count..];
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    // Wait only when the CLI actually fills the pipe.
                    let mut pipe = libc::pollfd {
                        fd: pipe.as_raw_fd(),
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    // SAFETY: poll has a single live descriptor and writes only to revents.
                    if unsafe { libc::poll(&mut pipe, 1, 25) } < 0 {
                        let error = io::Error::last_os_error();
                        if error.kind() != io::ErrorKind::Interrupted {
                            return Err(error);
                        }
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
impl Write for Input {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.wrote_bytes = false;
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if let Err(error) = self.frame(bytes) {
            self.broken = true;
            if error.kind() == io::ErrorKind::BrokenPipe {
                return Err(io::Error::new(
                    error.kind(),
                    "The provider closed its input stream.",
                ));
            }
            return Err(error);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
