//! Watch a file and its directory entry so both writes and replacement are visible.
use super::*;

pub struct FileWatch {
    _sources: Vec<Source>,
}

impl FileWatch {
    pub fn start(path: &Path, wake: async_channel::Sender<()>) -> Self {
        let mut sources = Vec::new();
        let directory = path.parent();
        if let Some(parent) = directory {
            watch_directory(parent, &wake, &mut sources);
        }
        // Following a symlink's file descriptor detects writes to its target.
        // Its target directory also reports atomic replacements of that target.
        if let Ok(target) = path.canonicalize()
            && let Some(parent) = target.parent()
            && directory != Some(parent)
        {
            watch_directory(parent, &wake, &mut sources);
        }
        if let Ok(file) = File::options()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_NONBLOCK)
            .open(path)
            && file.metadata().is_ok_and(|info| info.is_file())
        {
            sources.push(Source::watch(file, wake));
        }
        Self { _sources: sources }
    }
}

fn watch_directory(path: &Path, wake: &async_channel::Sender<()>, sources: &mut Vec<Source>) {
    // If a parent was removed, the closest surviving ancestor will wake
    // the reader when the missing portion of the path starts to reappear.
    for parent in path
        .ancestors()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        if let Ok(dir) = File::options()
            .read(true)
            .custom_flags(libc::O_EVTONLY | libc::O_DIRECTORY)
            .open(parent)
        {
            sources.push(Source::watch(dir, wake.clone()));
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn await_event(events: &async_channel::Receiver<()>, mut change: impl FnMut()) {
        let until = Instant::now() + Duration::from_secs(2);
        // Registration and delivery happen on Dispatch, outside the Rust
        // test scheduler. Repeat the test mutation until one reaches the source.
        while Instant::now() < until {
            change();
            std::thread::sleep(Duration::from_millis(10));
            if events.try_recv().is_ok() {
                return;
            }
        }
        panic!("no file change event received");
    }

    #[test]
    fn watches_in_place_writes_and_replacements() {
        let test = tempfile::tempdir().unwrap();
        let path = test.path().join("source.txt");
        let temporary = test.path().join("replacement.txt");
        std::fs::write(&path, "original").unwrap();
        let (wake, events) = async_channel::bounded(1);
        let first = FileWatch::start(&path, wake.clone());
        await_event(&events, || std::fs::write(&path, "updated").unwrap());

        // Prepare a replacement before starting the directory observation.
        std::fs::write(&temporary, "replacement").unwrap();
        let next = FileWatch::start(&path, wake);
        drop(first);
        while events.try_recv().is_ok() {}
        await_event(&events, || {
            std::fs::rename(&temporary, &path).unwrap();
            std::fs::write(&temporary, "replacement").unwrap();
        });
        drop(next);
    }
}
