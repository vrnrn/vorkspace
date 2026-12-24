//! Each visible expanded directory owns one cancellable, coalescing reader.
use super::Explorer;
use super::Line;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::Duration,
};
use vorkspace_core::files;
use vorkspace_macos::events::{DirectoryWatch, FileWatch};
use vorkui::{Context, Task};

pub(super) struct Reader {
    refresh: async_channel::Sender<()>,
    _task: Task<()>,
}

impl Reader {
    fn start(project: PathBuf, key: String, cx: &mut Context<Explorer>) -> Self {
        let (refresh, changes) = async_channel::bounded(1);
        let wake = refresh.clone();
        let task = cx.spawn(async move |this, cx| {
            let dir = PathBuf::from(&key);
            let mut watch = (None, None);
            loop {
                let folder = dir.clone();
                let project = project.clone();
                let wake = wake.clone();
                let (next, entries) = cx
                    .background_executor()
                    .spawn(async move {
                        // Reopen by name before every read. The old descriptor can
                        // point to a directory that was replaced at the same path.
                        let open = || {
                            DirectoryWatch::start(&folder, &files::RULE_FILES, wake.clone()).ok()
                        };
                        let next = if let Some(dir) = open() {
                            (Some(dir), None)
                        } else {
                            // Stay subscribed to the closest surviving parent while
                            // the folder is missing. Retry once after arming it.
                            let parent = FileWatch::start(&folder, wake.clone());
                            let dir = open();
                            let parent = dir.is_none().then_some(parent);
                            (dir, parent)
                        };
                        (next, files::list_dir(&project, &folder))
                    })
                    .await;
                let inherited_change = match (&watch.0, &next.0) {
                    (Some(old), Some(new)) => new.affects_descendants(old),
                    (None, None) => false,
                    _ => true,
                };
                watch = next;
                if this
                    .update(cx, |this, cx| {
                        if inherited_change && this.dirs.contains_key(&key) {
                            for (path, reader) in &this.readers {
                                if path != &key && Path::new(path).starts_with(&dir) {
                                    reader.wake();
                                }
                            }
                        }
                        if this.dirs.get(&key) != Some(&entries) {
                            this.dirs.insert(key.clone(), entries);
                            this.rebuild(cx);
                        }
                    })
                    .is_err()
                    || changes.recv().await.is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(70))
                    .await;
                let _ = changes.try_recv();
            }
        });
        Self {
            refresh,
            _task: task,
        }
    }
    fn wake(&self) {
        let _ = self.refresh.try_send(());
    }
}

impl Explorer {
    pub(crate) fn refresh(&self) {
        for reader in self.readers.values() {
            reader.wake();
        }
    }
    // Readers live only for expanded folders reachable in the current tree.
    // Dropping one cancels both the event source and any pending UI update.
    pub(super) fn sync_readers(&mut self, cx: &mut Context<Self>) {
        if !self.enabled || !self.active || self.search.is_some() || !self.available() {
            return;
        }
        let mut shown = HashSet::new();
        if self.expanded.contains(&self.cwd) {
            shown.insert(self.cwd.as_str());
            for row in &self.lines {
                if let Line::Entry {
                    entry, open: true, ..
                } = row
                {
                    shown.insert(&entry.path);
                }
            }
        }
        self.readers.retain(|path, _| shown.contains(path.as_str()));
        self.dirs.retain(|path, _| shown.contains(path.as_str()));
        for path in shown {
            if self.readers.contains_key(path) {
                continue;
            }
            let reader = Reader::start(PathBuf::from(&self.cwd), path.to_owned(), cx);
            self.readers.insert(path.to_owned(), reader);
        }
    }
}
