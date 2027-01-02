//! Saved conversations for a window that cannot open this database itself.
use super::*;
use protocol::{Feed, SavedSession};
use std::os::fd::AsRawFd;
use vorkspace_core::store::{IndexedHistoryPage, Store};

/// Asking SQLite whether another connection committed costs no query, so a
/// change shows up quickly without a notification from every writer.
const CHECK_EVERY: Duration = Duration::from_millis(150);

pub(super) fn read(database: &Path, query: Query) -> Result<IndexedHistoryPage, String> {
    let store = Store::read_vorkspace(database)?;
    match query {
        Query::History {
            session,
            cursor,
            turns,
        } => store.indexed_history_page(session, cursor.as_ref(), turns),
    }
}

/// Runs until the watcher leaves or stops reading.
pub(super) fn watch(socket: &UnixStream, database: &Path) -> Result<(), String> {
    let store = Store::read_vorkspace(database)?;
    // Read the version first. A commit in between is then noticed twice, never missed.
    let mut version = store.data_version()?;
    let mut known = saved(&store)?;
    write(socket, &Ok::<_, String>(()))?;
    write(socket, &Feed::All(known.values().cloned().collect()))?;
    while !left(socket, CHECK_EVERY) {
        let current = store.data_version()?;
        if current == version {
            continue;
        }
        version = current;
        let next = saved(&store)?;
        if let Some(change) = difference(&known, &next) {
            write(socket, &change)?;
        }
        known = next;
    }
    Ok(())
}

fn saved(store: &Store) -> Result<HashMap<i64, SavedSession>, String> {
    Ok(store
        .session_revisions()?
        .into_iter()
        .map(|(session, revision)| (session.id, SavedSession { session, revision }))
        .collect())
}

fn difference(
    known: &HashMap<i64, SavedSession>,
    next: &HashMap<i64, SavedSession>,
) -> Option<Feed> {
    let saved: Vec<_> = next
        .iter()
        .filter(|(id, session)| known.get(id) != Some(session))
        .map(|(_, session)| session.clone())
        .collect();
    let removed: Vec<_> = known
        .keys()
        .filter(|id| !next.contains_key(id))
        .copied()
        .collect();
    (!saved.is_empty() || !removed.is_empty()).then_some(Feed::Changed { saved, removed })
}

/// A watcher sends nothing more, so anything to read means it hung up.
fn left(socket: &UnixStream, wait: Duration) -> bool {
    let mut poll = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut poll, 1, wait.as_millis() as i32) > 0 }
}
