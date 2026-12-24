//! System pressure and the processes vorkspace owns.
use crate::process::{self, Agent, TurnToken};
use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn mach_host_self() -> u32;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub cpu_percent: Option<f64>,
    pub memory_pressure: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sample {
    pub usage: Usage,
    /// The share of the last interval the UI thread spent late.
    pub stall_share: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Cpu,
    Memory,
    Stalls,
}
impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Reason::Cpu => "High CPU usage",
            Reason::Memory => "Low available memory",
            Reason::Stalls => "Slow response",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pressure {
    pub active: bool,
    high: u32,
    low: u32,
    last_notice: Option<Instant>,
    pub reasons: Vec<Reason>,
}
impl Pressure {
    /// Three high samples to enter, six healthy samples to recover, 60s cooldown.
    pub fn sample(&mut self, sample: Sample, now: Instant) {
        let cpu = sample.usage.cpu_percent.unwrap_or(0.);
        let memory = sample.usage.memory_pressure.unwrap_or(0);
        let reasons: Vec<_> = [
            (cpu >= 85.).then_some(Reason::Cpu),
            (memory >= 2).then_some(Reason::Memory),
            (sample.stall_share >= 0.1).then_some(Reason::Stalls),
        ]
        .into_iter()
        .flatten()
        .collect();
        let healthy = cpu < 65. && memory < 2 && sample.stall_share < 0.03;
        self.high = if reasons.is_empty() { 0 } else { self.high + 1 };
        self.low = if healthy { self.low + 1 } else { 0 };
        let cooled = self
            .last_notice
            .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(60));
        if !self.active && self.high >= 3 && cooled {
            self.active = true;
            self.last_notice = Some(now);
            self.reasons = reasons;
        } else if self.active && self.low >= 6 {
            self.active = false;
            self.high = 0;
            self.reasons.clear();
        } else if self.active && !reasons.is_empty() {
            self.reasons = reasons;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OwnedProcess {
    pub pid: u32,
    pub identity: String,
    pub session: i64,
    pub turn: TurnToken,
    pub name: String,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    /// The provider process itself, rather than a tool it started.
    pub agent: bool,
}

#[derive(Default)]
pub struct ProcessSnapshot {
    pub processes: Vec<OwnedProcess>,
    pub usage_error: Option<String>,
}

#[derive(Clone)]
struct Process {
    pid: u32,
    parent: u32,
    name: String,
    cpu: f64,
    memory: u64,
}

/// Kernel process birth time prevents PID reuse from authorizing a stop.
pub use crate::process::identity;

/// System CPU since the caller's previous sample, and current kernel memory pressure.
pub fn usage(previous: &mut Option<[u32; 4]>) -> Usage {
    unsafe {
        use std::sync::OnceLock;
        static HOST: OnceLock<u32> = OnceLock::new();
        let host = *HOST.get_or_init(|| mach_host_self());
        let mut ticks = [0u32; 4];
        let mut count = 4;
        let mut cpu_percent = None;
        if libc::host_statistics(
            host,
            libc::HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr() as *mut i32,
            &mut count,
        ) == 0
        {
            if let Some(before) = *previous {
                let delta: [u64; 4] =
                    std::array::from_fn(|i| u64::from(ticks[i].wrapping_sub(before[i])));
                let total: u64 = delta.iter().sum();
                if total > 0 {
                    cpu_percent = Some(100.0 * (total - delta[2]) as f64 / total as f64);
                }
            }
            *previous = Some(ticks);
        }
        let mut pressure: u32 = 0;
        let mut length = std::mem::size_of_val(&pressure);
        let ok = libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            &mut pressure as *mut _ as *mut _,
            &mut length,
            std::ptr::null_mut(),
            0,
        ) == 0;
        Usage {
            cpu_percent,
            memory_pressure: ok.then_some(pressure),
        }
    }
}

fn process_snapshot() -> Result<HashMap<u32, Process>, String> {
    let output = Command::new("/bin/ps")
        .env("LC_ALL", "C")
        // Ask macOS for executable names only. Arguments can contain prompts or credentials.
        .args(["-axc", "-o", "pid=,ppid=,%cpu=,rss=,comm="])
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("Could not read process usage".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_process)
        .map(|process| (process.pid, process))
        .collect())
}

fn parse_process(line: &str) -> Option<Process> {
    let mut fields = line.split_whitespace();
    Some(Process {
        pid: fields.next()?.parse().ok()?,
        parent: fields.next()?.parse().ok()?,
        cpu: fields.next()?.parse().ok()?,
        memory: fields.next()?.parse::<u64>().ok()?.saturating_mul(1024),
        name: fields.collect::<Vec<_>>().join(" "),
    })
}

fn owner<'a>(pid: u32, processes: &HashMap<u32, Process>, roots: &'a [Agent]) -> Option<&'a Agent> {
    let mut seen = HashSet::new();
    let mut current = pid;
    while current > 1 && seen.insert(current) {
        if let Some(root) = roots
            .iter()
            .find(|root| root.pid == current && root.identity.is_some())
        {
            return Some(root);
        }
        current = processes.get(&current)?.parent;
    }
    None
}

fn verified_roots(remote: Vec<Agent>) -> Vec<Agent> {
    process::agents()
        .into_iter()
        .chain(remote)
        .filter(|root| root.identity.is_some() && identity(root.pid) == root.identity)
        .collect()
}

/// Every live provider process and its observed descendants, busiest first.
/// Verified provider roots remain controllable if usage enumeration fails. Blocking.
pub fn processes(remote: Vec<Agent>) -> ProcessSnapshot {
    let roots = verified_roots(remote);
    if roots.is_empty() {
        return ProcessSnapshot::default();
    }
    observe_processes(&roots, process_snapshot())
}

fn observe_processes(
    roots: &[Agent],
    snapshot: Result<HashMap<u32, Process>, String>,
) -> ProcessSnapshot {
    match snapshot {
        Ok(processes) => ProcessSnapshot {
            processes: owned(&processes, roots, identity),
            usage_error: None,
        },
        Err(error) => ProcessSnapshot {
            processes: roots
                .iter()
                .filter_map(|root| {
                    Some(OwnedProcess {
                        pid: root.pid,
                        identity: root.identity.clone()?,
                        session: root.session,
                        turn: root.turn.clone(),
                        name: "Provider process".into(),
                        cpu_percent: None,
                        memory_bytes: None,
                        agent: true,
                    })
                })
                .collect(),
            usage_error: Some(error),
        },
    }
}

fn owned(
    processes: &HashMap<u32, Process>,
    roots: &[Agent],
    identity: impl Fn(u32) -> Option<String>,
) -> Vec<OwnedProcess> {
    let mut owned: Vec<OwnedProcess> = processes
        .values()
        .filter_map(|process| {
            let root = owner(process.pid, processes, roots)?;
            Some(OwnedProcess {
                pid: process.pid,
                identity: identity(process.pid)?,
                session: root.session,
                turn: root.turn.clone(),
                name: process.name.clone(),
                cpu_percent: Some(process.cpu),
                memory_bytes: Some(process.memory),
                agent: process.pid == root.pid,
            })
        })
        .collect();
    owned.sort_by(|a, b| {
        b.cpu_percent
            .unwrap_or_default()
            .total_cmp(&a.cpu_percent.unwrap_or_default())
            .then(b.memory_bytes.cmp(&a.memory_bytes))
    });
    owned
}

fn validate_tool<'a>(
    pid: u32,
    stamp: &str,
    processes: &HashMap<u32, Process>,
    roots: &'a [Agent],
) -> Result<&'a Agent, String> {
    let root =
        owner(pid, processes, roots).ok_or("This process is no longer owned by vorkspace")?;
    if identity(root.pid) != root.identity {
        return Err("The owning agent has exited or changed".into());
    }
    if root.pid == pid {
        return Err("Use the session’s Stop button for the agent process".into());
    }
    if identity(pid).as_deref() != Some(stamp) {
        return Err("This process has exited or changed; refresh the list".into());
    }
    if !live_descendant(pid, root.pid, root.identity.as_deref().unwrap_or_default()) {
        return Err("This process is no longer owned by vorkspace".into());
    }
    Ok(root)
}

// A ps snapshot is for display, not authority to signal a PID. Walk current
// kernel parent links as well, so a reused descendant PID cannot be targeted.
fn live_descendant(pid: u32, ancestor: u32, stamp: &str) -> bool {
    let mut current = pid;
    let mut seen = HashSet::new();
    while current > 1 && seen.insert(current) {
        if current == ancestor {
            return identity(ancestor).as_deref() == Some(stamp);
        }
        unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let size = std::mem::size_of_val(&info) as i32;
            if libc::proc_pidinfo(
                current as i32,
                libc::PROC_PIDTBSDINFO,
                0,
                &mut info as *mut _ as *mut _,
                size,
            ) != size
            {
                return false;
            }
            current = info.pbi_ppid;
        }
    }
    false
}

/// Called only by the user's Stop action for a build or tool, never by
/// pressure detection. The agent keeps running. Blocking.
pub fn stop_tool(pid: u32, stamp: &str, turn: &process::TurnToken) -> Result<(), String> {
    let roots: Vec<_> = process::agents()
        .into_iter()
        .filter(|root| &root.turn == turn)
        .collect();
    if roots.is_empty() {
        return Err("This turn has already ended.".into());
    }
    let processes = process_snapshot()?;
    let root = validate_tool(pid, stamp, &processes, &roots)?;
    let targets = subtree_targets(pid, stamp, &processes);
    process::with_agent(root, || {
        if !live_descendant(pid, root.pid, root.identity.as_deref().unwrap_or_default()) {
            return Err("This process is no longer owned by vorkspace".into());
        }
        process::signal_verified(&targets, libc::SIGTERM);
        Ok(targets)
    })
    .unwrap_or_else(|| Err("This turn has already ended.".into()))
    .map(escalate_tool_stop)
}

pub(crate) fn descendant_targets(pid: u32, stamp: &str) -> Result<Vec<(u32, String)>, String> {
    let snapshot = process_snapshot()?;
    let mut targets = subtree_targets(pid, stamp, &snapshot);
    targets.retain(|(candidate, _)| *candidate != pid);
    Ok(targets)
}

fn subtree_targets(pid: u32, stamp: &str, processes: &HashMap<u32, Process>) -> Vec<(u32, String)> {
    let mut subtree = HashSet::from([pid]);
    loop {
        let before = subtree.len();
        for process in processes.values() {
            if subtree.contains(&process.parent) {
                subtree.insert(process.pid);
            }
        }
        if before == subtree.len() {
            break;
        }
    }
    subtree
        .into_iter()
        .filter_map(|candidate| {
            let birth = identity(candidate)?;
            if !live_descendant(candidate, pid, stamp)
                || identity(candidate).as_ref() != Some(&birth)
            {
                return None;
            }
            Some((candidate, birth))
        })
        .collect()
}

fn escalate_tool_stop(targets: Vec<(u32, String)>) {
    // Escalation belongs to this explicit stop request; recheck birth times.
    std::thread::sleep(Duration::from_secs(2));
    process::signal_verified(&targets, libc::SIGKILL);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicBool, Arc};

    fn high() -> Sample {
        Sample {
            usage: Usage {
                cpu_percent: Some(95.),
                memory_pressure: Some(1),
            },
            stall_share: 0.,
        }
    }

    #[test]
    fn pressure_needs_three_high_samples_six_healthy_and_a_cooldown() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut pressure = Pressure::default();
        pressure.sample(high(), at(0));
        pressure.sample(high(), at(3));
        assert!(!pressure.active);
        pressure.sample(high(), at(6));
        assert!(pressure.active);
        assert_eq!(pressure.reasons, [Reason::Cpu]);
        // In between, neither high nor healthy: the notice stays.
        let middling = Sample {
            usage: Usage {
                cpu_percent: Some(70.),
                memory_pressure: None,
            },
            stall_share: 0.,
        };
        pressure.sample(middling, at(9));
        assert!(pressure.active);
        for s in 0..6 {
            pressure.sample(Sample::default(), at(12 + s * 3));
        }
        assert!(!pressure.active);
        assert!(pressure.reasons.is_empty());
        // Within the 60s cooldown, saturation does not raise it again.
        for s in 0..3 {
            pressure.sample(high(), at(30 + s * 3));
        }
        assert!(!pressure.active);
        pressure.sample(high(), at(66));
        assert!(pressure.active);
    }

    #[test]
    fn ancestry_never_includes_unrelated_or_ancestor_processes() {
        let rows = [
            "10 1 0.0 100 agent",
            "11 10 120.0 2048 cargo",
            "12 11 100.0 4096 rustc",
            "20 1 10.0 100 unrelated",
        ];
        let processes = rows
            .iter()
            .filter_map(|row| parse_process(row))
            .map(|row| (row.pid, row))
            .collect();
        let roots = [Agent {
            session: 7,
            turn: (&Arc::new(AtomicBool::new(false))).into(),
            pid: 10,
            identity: Some("10:1:1".into()),
        }];
        assert_eq!(owner(12, &processes, &roots).unwrap().session, 7);
        assert!(owner(20, &processes, &roots).is_none());
        assert!(owner(1, &processes, &roots).is_none());
        assert!(validate_tool(10, "10:1:1", &processes, &roots).is_err());
        assert!(validate_tool(12, "stale", &processes, &roots).is_err());
        let listed = owned(&processes, &roots, |pid| Some(pid.to_string()));
        assert_eq!(
            listed.iter().map(|p| (p.pid, p.agent)).collect::<Vec<_>>(),
            [(11, false), (12, false), (10, true)]
        );
    }

    #[test]
    fn usage_failure_preserves_verified_turn_controls_without_fabricated_statistics() {
        let cancel = Arc::new(AtomicBool::new(false));
        let pid = std::process::id();
        let root = Agent {
            session: 42,
            turn: (&cancel).into(),
            pid,
            identity: identity(pid),
        };
        let unavailable = || {
            let snapshot = observe_processes(std::slice::from_ref(&root), Err("ps failed".into()));
            assert_eq!(snapshot.usage_error.as_deref(), Some("ps failed"));
            assert_eq!(snapshot.processes.len(), 1);
            let process = &snapshot.processes[0];
            assert_eq!(process.pid, pid);
            assert_eq!(Some(&process.identity), root.identity.as_ref());
            assert_eq!(process.session, 42);
            assert!(process.turn.matches(&cancel));
            assert!(process.agent);
            assert_eq!(process.cpu_percent, None);
            assert_eq!(process.memory_bytes, None);
        };
        unavailable();
        let process = parse_process(&format!("{pid} 1 27.5 2048 fixture-provider")).unwrap();
        let snapshot = observe_processes(std::slice::from_ref(&root), Ok([(pid, process)].into()));
        assert_eq!(snapshot.usage_error, None);
        assert_eq!(snapshot.processes.len(), 1);
        assert_eq!(snapshot.processes[0].turn, root.turn);
        assert_eq!(snapshot.processes[0].cpu_percent, Some(27.5));
        assert_eq!(snapshot.processes[0].memory_bytes, Some(2048 * 1024));
        unavailable();
    }

    #[test]
    fn stopping_a_tool_preserves_its_agent_and_sibling() {
        struct Child(std::process::Child);
        impl Drop for Child {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let root_pid = std::process::id();
        let root = Agent {
            session: 1,
            turn: (&Arc::new(AtomicBool::new(false))).into(),
            pid: root_pid,
            identity: identity(root_pid),
        };
        let mut tool = Child(Command::new("/bin/sleep").arg("30").spawn().unwrap());
        let mut sibling = Child(Command::new("/bin/sleep").arg("30").spawn().unwrap());
        let pid = tool.0.id();
        let stamp = identity(pid).unwrap();
        let processes = process_snapshot().unwrap();
        assert_eq!(
            processes[&pid].name, "sleep",
            "omit command paths and arguments"
        );
        assert!(validate_tool(
            pid,
            "stale identity",
            &processes,
            std::slice::from_ref(&root)
        )
        .is_err());
        assert!(tool.0.try_wait().unwrap().is_none());
        validate_tool(pid, &stamp, &processes, std::slice::from_ref(&root)).unwrap();
        process::signal_verified(&subtree_targets(pid, &stamp, &processes), libc::SIGTERM);
        let deadline = Instant::now() + Duration::from_secs(3);
        while tool.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(tool.0.try_wait().unwrap().is_some());
        assert!(sibling.0.try_wait().unwrap().is_none());
        assert_eq!(identity(root_pid), root.identity);
    }

    #[test]
    fn owned_children_are_listed_under_their_exact_turn_even_when_the_pid_stays_warm() {
        let mut child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let before = Arc::new(AtomicBool::new(false));
        let after = Arc::new(AtomicBool::new(false));
        let registration = process::owned_turn(42, &before, || process::register(child.id()));
        let agents = process::agents();
        let mine = agents.iter().find(|a| a.pid == child.id()).unwrap();
        assert_eq!(mine.session, 42);
        assert!(mine.turn.matches(&before));
        registration.mark_idle(true);
        assert!(process::agents().iter().all(|a| a.pid != child.id()));
        process::owned_turn(42, &after, || registration.mark_idle(false));
        let agents = process::agents();
        let successor = agents.iter().find(|a| a.pid == child.id()).unwrap();
        assert_eq!(mine.identity, successor.identity);
        assert_ne!(mine.turn, successor.turn);
        assert!(successor.turn.matches(&after));
        drop(registration);
        assert!(process::agents().iter().all(|a| a.pid != child.id()));
        let _ = child.kill();
        let _ = child.wait();
    }
}
