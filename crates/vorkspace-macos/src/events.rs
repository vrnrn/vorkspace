//! Cancellable macOS events. Dropping the receiver task retires its dispatch sources.
use dispatch2::{
    _dispatch_source_type_timer, _dispatch_source_type_vnode, DispatchObject, DispatchRetained,
    DispatchSource, DispatchTime, dispatch_source_vnode_flags_t as Event,
};
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

mod file;
pub use file::FileWatch;

/// Writes deeper in the tree do not wake this directory’s reader.
pub struct DirectoryWatch {
    _sources: Vec<Source>,
    folder: (u64, u64),
    rules: Vec<(usize, u64, u64, i64, i64)>,
}
struct Source(DispatchRetained<DispatchSource>);

struct Context {
    _file: Option<File>,
    wake: async_channel::Sender<()>,
}

impl DirectoryWatch {
    pub fn start(path: &Path, names: &[&str], wake: async_channel::Sender<()>) -> io::Result<Self> {
        let dir = File::options()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_DIRECTORY)
            .open(path)?;
        let metadata = dir.metadata()?;
        let mut sources = vec![Source::watch(dir, wake.clone())];
        let mut rules = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let Ok(file) = File::options()
                .read(true)
                .custom_flags(libc::O_EVTONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path.join(name))
            else {
                continue;
            };
            let Ok(info) = file.metadata() else { continue };
            if !info.is_file() {
                continue;
            }
            sources.push(Source::watch(file, wake.clone()));
            rules.push((
                index,
                info.dev(),
                info.ino(),
                info.ctime(),
                info.ctime_nsec(),
            ));
        }
        Ok(Self {
            _sources: sources,
            folder: (metadata.dev(), metadata.ino()),
            rules,
        })
    }

    /// A replacement directory or an edit to inherited rules also affects
    /// already-open descendants. Ordinary sibling changes only need one read.
    pub fn affects_descendants(&self, previous: &Self) -> bool {
        self.folder != previous.folder || self.rules != previous.rules
    }
}
impl Source {
    fn watch(file: File, wake: async_channel::Sender<()>) -> Self {
        let events = Event::DISPATCH_VNODE_WRITE.0
            | Event::DISPATCH_VNODE_EXTEND.0
            | Event::DISPATCH_VNODE_RENAME.0
            | Event::DISPATCH_VNODE_DELETE.0
            | Event::DISPATCH_VNODE_REVOKE.0;
        let source = unsafe {
            DispatchSource::new(
                (&raw const _dispatch_source_type_vnode).cast_mut(),
                file.as_raw_fd() as usize,
                events as usize,
                None,
            )
        };
        Self::start(source, Some(file), wake)
    }

    fn start(
        source: DispatchRetained<DispatchSource>,
        file: Option<File>,
        wake: async_channel::Sender<()>,
    ) -> Self {
        // Dispatch owns the context (including any open file) until the last
        // callback returns. Closing the fd in Drop would race the event handler.
        let context = Box::new(Context { _file: file, wake });
        unsafe {
            source.set_context(Box::into_raw(context).cast());
            source.set_event_handler_f(changed);
            source.set_cancel_handler_f(release);
            source.activate();
        }
        Self(source)
    }
}

/// Wait for a calendar deadline even across sleep or a system clock change.
/// Callers recheck the due time before claiming an occurrence.
pub async fn wait_until(unix_ms: u64) {
    let at = libc::timespec {
        tv_sec: (unix_ms / 1000) as i64,
        tv_nsec: ((unix_ms % 1000) * 1_000_000) as i64,
    };
    // A timer source uses no file descriptor or flags. Dispatch copies the time.
    let source = unsafe {
        DispatchSource::new(
            (&raw const _dispatch_source_type_timer).cast_mut(),
            0,
            0,
            None,
        )
    };
    let start = unsafe { DispatchTime::walltime(&at, 0) };
    source.set_timer(start, DispatchTime::FOREVER.0, 0);
    let (wake, fired) = async_channel::bounded(1);
    let _timer = Source::start(source, None, wake);
    let _ = fired.recv().await;
}

extern "C" fn changed(context: *mut c_void) {
    let context = unsafe { &*context.cast::<Context>() };
    let _ = context.wake.try_send(());
}

extern "C" fn release(context: *mut c_void) {
    // Dispatch runs this once, after all events on this source have finished.
    drop(unsafe { Box::from_raw(context.cast::<Context>()) });
}

impl Drop for Source {
    fn drop(&mut self) {
        self.0.cancel();
    }
}
