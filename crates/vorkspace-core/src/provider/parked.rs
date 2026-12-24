//! Bounded, expiring provider processes keyed by conversation and launch options.
use super::transport::Wire;
use super::*;
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::sync::{atomic::AtomicUsize, Condvar, OnceLock};

const RETENTION: Duration = Duration::from_secs(180);
// Default-off optimization. Keep it isolated so it can be removed with the
// idle-agents preference without changing the provider's cold launch path.
static LIMIT: AtomicUsize = AtomicUsize::new(0);
static POOL: OnceLock<IdlePool> = OnceLock::new();

pub(super) struct Parked {
    pub wire: Wire,
    pub continuation: Continuation,
    binding: Binding,
    key: String,
    expires: Instant,
    binary: BinaryStamp,
}

pub(super) struct Continuation {
    previous_turn: Option<String>,
    codex_thread_rpc: u64,
}

impl Continuation {
    pub(super) fn restore(self, protocol: &mut Protocol) {
        protocol.previous_turn = self.previous_turn;
        protocol.codex_thread_rpc = self.codex_thread_rpc + 2;
    }
}

pub(super) fn enabled() -> bool {
    LIMIT.load(Ordering::Relaxed) > 0
}

fn selected_sessions() -> &'static Mutex<std::collections::HashSet<i64>> {
    static SELECTED: OnceLock<Mutex<std::collections::HashSet<i64>>> = OnceLock::new();
    SELECTED.get_or_init(Default::default)
}
#[derive(Default)]
struct IdlePool {
    entries: Mutex<Vec<Parked>>,
    wake: Condvar,
}

fn pool() -> &'static IdlePool {
    POOL.get_or_init(Default::default)
}

#[cfg(test)]
fn idle_pool() -> &'static Mutex<Vec<Parked>> {
    &pool().entries
}

pub(super) fn remaining() -> Option<Duration> {
    if !enabled() {
        return None;
    }
    let now = Instant::now();
    POOL.get()?
        .entries
        .lock()
        .unwrap()
        .iter()
        .filter_map(|entry| entry.expires.checked_duration_since(now))
        .max()
}

/// Removing a lease transfers its ownership to the caller. Reaping a child
/// and joining its I/O threads must happen after the pool lock is released.
fn remove_matching<T>(pool: &Mutex<Vec<T>>, remove: impl FnMut(&mut T) -> bool) -> Vec<T> {
    pool.lock().unwrap().extract_if(.., remove).collect()
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct Binding {
    owner: Option<i64>,
    kind: Kind,
    session: Option<String>,
    cwd: PathBuf,
}
impl Binding {
    fn request(request: &Request) -> Self {
        Self {
            owner: process::owner(),
            kind: request.kind,
            session: request.provider_id.clone(),
            cwd: request.cwd.clone(),
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct BinaryStamp {
    device: u64,
    inode: u64,
    modified: std::time::SystemTime,
}

impl BinaryStamp {
    pub(super) fn read(path: &std::path::Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        Some(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            modified: metadata.modified().ok()?,
        })
    }
}

pub(crate) fn configure(limit: usize, visible: std::collections::HashSet<i64>) {
    let limit = limit.min(5);
    if limit > 0 {
        *selected_sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = visible;
    }
    if LIMIT.swap(limit, Ordering::Relaxed) > limit {
        if let Some(pool) = POOL.get() {
            let retired = trim(&mut pool.entries.lock().unwrap(), limit);
            pool.wake.notify_one();
            if !retired.is_empty() {
                thread::spawn(move || drop(retired));
            }
        }
    }
}

/// Prefer visible chats, then the most recent idle processes.
fn trim(entries: &mut Vec<Parked>, limit: usize) -> Vec<Parked> {
    let excess = entries.len().saturating_sub(limit);
    if excess == 0 {
        return Vec::new();
    }
    if limit > 0 {
        let selected = selected_sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        entries.sort_by_key(|entry| {
            (
                entry.binding.owner.is_some_and(|id| selected.contains(&id)),
                entry.expires,
            )
        });
    }
    entries.drain(..excess).collect()
}
pub(super) fn key(request: &Request) -> String {
    let settings = &request.settings;
    // Only launch and turn options belong to the warm key. A provider's
    // transcript, draft, and transient turn inputs can be arbitrarily large.
    let config = json!({
        "usage_limit": settings.usage_limit,
        "model": settings.model,
        "effort": settings.effort,
        "access": settings.access,
        "fast": settings.fast,
        "service_tier": settings.service_tier,
        "thinking": settings.thinking,
        "long_context": settings.long_context,
        "plan": settings.plan,
    });
    json!([
        process::owner(),
        request.kind.id(),
        request.binary,
        request.cwd,
        request.provider_id,
        request.model,
        config,
        settings.environment.iter().collect::<BTreeMap<_, _>>(),
        request.settings.disable_claude_hooks
    ])
    .to_string()
}
pub(super) fn take(request: &Request, binary: BinaryStamp) -> Option<Parked> {
    let pool = POOL.get()?;
    let key = key(request);
    let parked = {
        let mut entries = pool.entries.lock().unwrap();
        if !enabled() {
            return None;
        }
        let ix = entries.iter().position(|entry| entry.key == key)?;
        entries.remove(ix)
    };
    pool.wake.notify_one();
    if parked.expires <= Instant::now()
        || parked.binary != binary
        || process::exited(&parked.wire.child)
    {
        return None;
    }
    parked.wire.registration.mark_idle(false);
    Some(parked)
}
pub(super) fn put(wire: Wire, protocol: Protocol, binary: BinaryStamp) {
    if !enabled() || protocol.request.provider_id.is_none() {
        return;
    }
    let key = key(&protocol.request);
    let binding = Binding::request(&protocol.request);
    let continuation = Continuation {
        previous_turn: protocol.active_turn,
        codex_thread_rpc: protocol.codex_thread_rpc,
    };
    let pool = pool();
    let retired = {
        let mut entries = pool.entries.lock().unwrap();
        let limit = LIMIT.load(Ordering::Relaxed);
        if limit == 0 {
            return;
        }
        wire.registration.mark_idle(true);
        entries.push(Parked {
            wire,
            continuation,
            binding,
            key,
            expires: Instant::now() + RETENTION,
            binary,
        });
        trim(&mut entries, limit)
    };
    pool.wake.notify_one();
    static WATCH: OnceLock<()> = OnceLock::new();
    WATCH.get_or_init(|| {
        thread::spawn(move || reap_expired(pool));
    });
    drop(retired);
}

fn reap_expired(pool: &IdlePool) {
    loop {
        let mut entries = pool.entries.lock().unwrap();
        let retired = loop {
            let now = Instant::now();
            match entries.iter().map(|entry| entry.expires).min() {
                Some(deadline) if deadline <= now => {
                    break entries
                        .extract_if(.., |entry| entry.expires <= now)
                        .collect::<Vec<_>>();
                }
                Some(deadline) => {
                    (entries, _) = pool.wake.wait_timeout(entries, deadline - now).unwrap();
                }
                None => entries = pool.wake.wait(entries).unwrap(),
            }
        };
        drop(entries);
        drop(retired);
    }
}

/// Evict every warm configuration for the same conversation, including an
/// older provider binding or access mode.
pub(super) fn discard_session(request: &Request) {
    let Some(pool) = POOL.get() else {
        return;
    };
    let binding = Binding::request(request);
    let retired = remove_matching(&pool.entries, |entry| {
        if let Some(owner) = binding.owner {
            entry.binding.owner == Some(owner)
        } else {
            entry.binding == binding
        }
    });
    pool.wake.notify_one();
    drop(retired);
}

#[cfg(test)]
mod tests;
