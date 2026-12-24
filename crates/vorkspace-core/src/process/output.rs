//! Read a child pipe without waiting for inherited descriptors to close.
use std::{
    io::{self, PipeReader, Read},
    os::fd::AsRawFd,
    sync::Arc,
};

// A tool outside the CLI's group can keep either output pipe open. Both
// readers sleep on a shared shutdown pipe as well, without polling a timer.
pub(crate) struct Output<R> {
    stream: R,
    shutdown: Arc<PipeReader>,
    drain: Option<usize>,
}

impl<R> Output<R> {
    pub(crate) fn new(stream: R, shutdown: Arc<PipeReader>) -> Self {
        Self {
            stream,
            shutdown,
            drain: None,
        }
    }
}

impl<R: AsRawFd> Output<R> {
    /// Wait for normal input or a final, bounded drain of bytes that were
    /// already in the pipe at shutdown. Later writes cannot prolong teardown.
    fn wait(&self) -> io::Result<Option<usize>> {
        let mut fds = [self.stream.as_raw_fd(), self.shutdown.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: both descriptors are borrowed for this blocking wait.
        while unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        if fds[1].revents == 0 {
            return Ok(None);
        }
        let mut buffered: libc::c_int = 0;
        // SAFETY: FIONREAD writes a single int on our owned pipe.
        if unsafe { libc::ioctl(fds[0].fd, libc::FIONREAD, &mut buffered) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Some(buffered.max(0) as usize))
    }
}

impl<R: Read + AsRawFd> Read for Output<R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        if self.drain.is_none() {
            self.drain = self.wait()?;
        }
        let Some(remaining) = &mut self.drain else {
            return self.stream.read(bytes);
        };
        if *remaining == 0 {
            return Ok(0);
        }
        let limit = (*remaining).min(bytes.len());
        let count = self.stream.read(&mut bytes[..limit])?;
        *remaining -= count;
        Ok(count)
    }
}
