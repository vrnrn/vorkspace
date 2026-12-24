//! Child process policy: group isolation and termination.
mod output;
pub(crate) use output::Output;

use std::{
    os::unix::process::CommandExt,
    process::Command,
    time::{Duration, Instant},
};

/// Apply scheduling hints before exec so descendants inherit them.
/// Best effort: a refused hint must not prevent a provider from launching.
pub fn configure_child(command: &mut Command) {
    // Only system calls here: the post-fork child must not allocate or lock.
    unsafe {
        command.pre_exec(|| {
            // A GUI executor's worker may block signals. exec preserves
            // that mask; Tokio-based provider children then never receive
            // SIGCHLD and their command sessions never finish. Give the
            // provider the ordinary process mask before it starts.
            let mut signals = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            if libc::sigprocmask(libc::SIG_SETMASK, &signals, std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            let priority = libc::getpriority(libc::PRIO_PROCESS, 0).max(10);
            libc::setpriority(libc::PRIO_PROCESS, 0, priority);
            setiopolicy_np(0, 0, 3); // DISK, PROCESS, THROTTLE
            Ok(())
        });
    }
}

unsafe extern "C" {
    fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
}

/// New native provider processes use a separate group for cancellation.
pub(crate) fn isolate(command: &mut Command) {
    configure_child(command);
    command.process_group(0);
}

/// Keep the PID reserved until group termination. Reaping it during a health
/// check could later send the group signal to a recycled PID.
pub(crate) fn exited(child: &std::process::Child) -> bool {
    // SAFETY: waitid writes one siginfo_t. WNOHANG leaves si_pid zero when
    // the child has not exited, WNOWAIT leaves the exit for Child::wait.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PID,
            child.id() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) == 0
            && info.si_pid != 0
    }
}

pub(crate) fn wait_for_exit(child: &std::process::Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if exited(child) {
            return true;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

/// Terminate an isolated process group and reap the immediate child.
pub(crate) fn terminate(
    child: &mut std::process::Child,
    registration: &Registration,
) -> std::io::Result<std::process::ExitStatus> {
    debug_assert_eq!(child.id(), registration.pid);
    {
        let mut processes = active().lock().unwrap_or_else(|e| e.into_inner());
        if child.id() == registration.pid && registration.matches(&processes) {
            signal_group(registration.pid, registration.identity.as_deref());
            // This Child retains the immediate process until wait, even
            // when group signalling is unavailable.
            let _ = child.kill();
            // Remove eligibility for a global group signal before releasing
            // the PID in wait. Registration::drop remains safe after reuse.
            processes.remove(&registration.pid);
        }
    }
    child.wait()
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{atomic::AtomicBool, Arc, Mutex, OnceLock};

/// Identifies the admitted turn even when its warm provider PID is reused.
#[derive(Clone, Debug)]
pub struct TurnToken(Arc<AtomicBool>);

impl TurnToken {
    pub fn matches(&self, cancel: &Arc<AtomicBool>) -> bool {
        Arc::ptr_eq(&self.0, cancel)
    }
}

impl PartialEq for TurnToken {
    fn eq(&self, other: &Self) -> bool {
        self.matches(&other.0)
    }
}
impl Eq for TurnToken {}

impl From<&Arc<AtomicBool>> for TurnToken {
    fn from(cancel: &Arc<AtomicBool>) -> Self {
        Self(cancel.clone())
    }
}

/// A provider child that belongs to a session, for the running-work list.
#[derive(Clone, Debug)]
pub struct Agent {
    pub session: i64,
    pub turn: TurnToken,
    pub pid: u32,
    /// Birth stamp at spawn; a reused PID no longer matches it.
    pub identity: Option<String>,
}
struct Registered {
    identity: Option<String>,
    owner: Option<Attribution>,
}
fn active() -> &'static Mutex<HashMap<u32, Registered>> {
    static ACTIVE: OnceLock<Mutex<HashMap<u32, Registered>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashMap::new()))
}
#[derive(Clone)]
struct Attribution {
    session: i64,
    turn: TurnToken,
}

thread_local! {
    static OWNER: RefCell<Option<Attribution>> = const { RefCell::new(None) };
}

/// Attribute work to the exact cancellation capability created at admission.
pub fn owned_turn<T>(session: i64, cancel: &Arc<AtomicBool>, run: impl FnOnce() -> T) -> T {
    let owner = Attribution {
        session,
        turn: cancel.into(),
    };
    struct Restore(Option<Attribution>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = OWNER.replace(self.0.take());
        }
    }
    let _restore = Restore(OWNER.replace(Some(owner)));
    run()
}
/// Live provider children that belong to a session.
pub fn agents() -> Vec<Agent> {
    active()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(|(&pid, process)| {
            let owner = process.owner.as_ref()?;
            Some(Agent {
                session: owner.session,
                turn: owner.turn.clone(),
                pid,
                identity: process.identity.clone(),
            })
        })
        .collect()
}

/// Keep a verified agent bound to its current turn through an action.
pub(crate) fn with_agent<T>(expected: &Agent, action: impl FnOnce() -> T) -> Option<T> {
    let processes = active().lock().unwrap_or_else(|e| e.into_inner());
    let current = processes.get(&expected.pid)?;
    (current.owner.as_ref()?.turn == expected.turn
        && current.identity == expected.identity
        && current.identity.is_some()
        && identity(expected.pid) == current.identity)
        .then(action)
}

pub(crate) fn signal_verified(targets: &[(u32, String)], signal: i32) {
    for (pid, stamp) in targets {
        if identity(*pid).as_ref() == Some(stamp) {
            unsafe { libc::kill(*pid as i32, signal) };
        }
    }
}

pub(crate) fn owner() -> Option<i64> {
    OWNER.with_borrow(|owner| owner.as_ref().map(|owner| owner.session))
}

pub(crate) struct Registration {
    pid: u32,
    identity: Option<String>,
}
impl Registration {
    fn matches(&self, processes: &HashMap<u32, Registered>) -> bool {
        processes
            .get(&self.pid)
            .is_some_and(|entry| entry.identity == self.identity)
    }

    pub(crate) fn birth_stamp(&self) -> Option<&str> {
        self.identity.as_deref()
    }

    pub(crate) fn mark_idle(&self, idle: bool) {
        let mut processes = active().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = processes
            .get_mut(&self.pid)
            .filter(|entry| entry.identity == self.identity)
        {
            entry.owner = if idle {
                None
            } else {
                OWNER.with_borrow(Clone::clone)
            };
        }
    }
}
pub(crate) fn register(pid: u32) -> Registration {
    let identity = identity(pid);
    let owner = OWNER.with_borrow(Clone::clone);
    active().lock().unwrap_or_else(|e| e.into_inner()).insert(
        pid,
        Registered {
            identity: identity.clone(),
            owner,
        },
    );
    Registration { pid, identity }
}
impl Drop for Registration {
    fn drop(&mut self) {
        let mut processes = active().lock().unwrap_or_else(|e| e.into_inner());
        if self.matches(&processes) {
            processes.remove(&self.pid);
        }
    }
}

fn signal_group(pid: u32, stamp: Option<&str>) -> bool {
    if stamp.is_none() || identity(pid).as_deref() != stamp {
        return false;
    }
    unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
    true
}

/// Explicit native-app quit hook. Run off the UI thread and wait briefly for the
/// workers to reap their children, rather than leaving isolated provider groups.
pub fn shutdown_all() {
    {
        let processes = active().lock().unwrap_or_else(|e| e.into_inner());
        for (&pid, entry) in processes.iter() {
            signal_group(pid, entry.identity.as_deref());
        }
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while !active()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_empty()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub fn identity(pid: u32) -> Option<String> {
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of_val(&info) as i32;
        if libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            &mut info as *mut _ as *mut _,
            size,
        ) != size
        {
            return None;
        }
        Some(format!(
            "{}:{}:{}",
            pid, info.pbi_start_tvsec, info.pbi_start_tvusec
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn parked_child_signals_and_registry_removal_require_its_birth_stamp() {
        let mut command = Command::new("/bin/sleep");
        command.arg("30");
        isolate(&mut command);
        let mut child = command.spawn().unwrap();
        let registration = register(child.id());
        registration.mark_idle(true);

        let stale = Registration {
            pid: child.id(),
            identity: Some("different process".into()),
        };
        assert!(!signal_group(stale.pid, stale.birth_stamp()));
        assert!(!exited(&child));
        drop(stale);
        assert!(registration.matches(&active().lock().unwrap()));

        let status = terminate(&mut child, &registration).unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert!(!registration.matches(&active().lock().unwrap()));
    }

    #[test]
    fn provider_child_does_not_inherit_executor_signal_mask() {
        const CHILD: &str = "VORKSPACE_SIGNAL_REGRESSION_CHILD";
        unsafe {
            let mut mask = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut mask);
            if std::env::var_os(CHILD).is_some() {
                assert_eq!(libc::sigismember(&mask, libc::SIGCHLD), 0);
                return;
            }
            let mut blocked = std::mem::zeroed();
            libc::sigemptyset(&mut blocked);
            libc::sigaddset(&mut blocked, libc::SIGCHLD);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &blocked, std::ptr::null_mut()),
                0
            );
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "process::tests::provider_child_does_not_inherit_executor_signal_mask",
                    "--nocapture",
                ])
                .env(CHILD, "1");
            isolate(&mut command);
            let result = command.output();
            libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut());
            let output = result.unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
        }
    }
}
