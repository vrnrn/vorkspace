//! Local stall attribution. Only timings and fixed type or event names cross
//! the boundary from the UI to the bounded file writer.
mod storage;
mod watch;

use serde::Serialize;
use std::{
    io::{self, Write},
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use vorkui::{
    App,
    timing::{Event, Work},
};

const THRESHOLD: Duration = Duration::from_millis(500);
const ACTIVE_THRESHOLD: Duration = Duration::from_secs(5);
const MAX_CONTRIBUTORS: usize = 8;
const MAX_STRING_BYTES: usize = 160;
const MAX_RECORD_BYTES: usize = 32 * 1024;

pub fn start(cx: &mut App, path: PathBuf) {
    let Ok(mut writer) = watch::Writer::open(path, Instant::now()) else {
        return;
    };
    let mut activity = Activity::default();
    cx.observe_foreground(move |event| match event {
        Event::Presented => activity.presented = true,
        Event::Start(work, at) => {
            if activity.stack.is_empty() {
                writer.begin(work, at);
            }
            activity.begin(work, at);
        }
        Event::End(at) => {
            let incident = activity.end(at);
            if activity.stack.is_empty() {
                writer.finish(incident);
            }
        }
    });
}

#[derive(Clone, Copy)]
struct Span {
    work: Work,
    start: Instant,
    elapsed: Duration,
    depth: usize,
}

#[derive(Default)]
struct Activity {
    stack: Vec<(Work, Instant)>,
    longest: Vec<Span>,
    events: usize,
    last_input: Option<Instant>,
    presented: bool,
    steady: bool,
}
struct Incident {
    root: Span,
    longest: Vec<Span>,
    events: usize,
    steady: bool,
    in_use: bool,
    lost: usize,
}
impl Activity {
    fn begin(&mut self, work: Work, at: Instant) {
        if self.stack.is_empty() {
            self.steady = self.presented;
            self.events = 0;
            self.longest.clear();
        }
        if matches!(
            work,
            Work::Input("key_down" | "mouse_down" | "scroll_wheel" | "pinch")
        ) {
            self.last_input = Some(at);
        }
        self.stack.push((work, at));
    }
    fn end(&mut self, at: Instant) -> Option<Incident> {
        let (work, start) = self.stack.pop()?;
        let depth = self.stack.len();
        let elapsed = at.saturating_duration_since(start);
        self.events += 1;
        let span = Span {
            work,
            start,
            elapsed,
            depth,
        };
        if elapsed >= Duration::from_millis(1) {
            let rank = self
                .longest
                .partition_point(|s| (s.elapsed, depth) > (elapsed, s.depth));
            if rank < MAX_CONTRIBUTORS {
                if self.longest.len() == MAX_CONTRIBUTORS {
                    self.longest.pop();
                }
                self.longest.insert(rank, span);
            }
        }
        if depth != 0 || elapsed < THRESHOLD {
            return None;
        }
        Some(Incident {
            root: span,
            longest: std::mem::take(&mut self.longest),
            events: self.events,
            steady: self.steady,
            in_use: self
                .last_input
                .is_some_and(|t| start.saturating_duration_since(t) <= Duration::from_secs(60)),
            lost: 0,
        })
    }
}
#[derive(Serialize)]
struct Run {
    started_unix_ms: u64,
    pid: u32,
    version: &'static str,
}
impl Run {
    fn new() -> Self {
        Self {
            started_unix_ms: unix_ms(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION"),
        }
    }
}
fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[derive(Serialize)]
struct Source {
    file: String,
    line: u32,
    column: u32,
}
#[derive(Serialize)]
struct Contributor {
    kind: &'static str,
    start_ms: f64,
    duration_ms: f64,
    depth: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
}
impl Contributor {
    fn new(origin: Instant, span: Span) -> Self {
        let mut name = None;
        let mut source = None;
        let kind = match span.work {
            Work::Task(loc) => {
                source = Some(Source {
                    file: source_file(loc.file()),
                    line: loc.line(),
                    column: loc.column(),
                });
                "task_poll"
            }
            Work::Input(label) => {
                name = Some(bounded(safe_input_kind(label)));
                "input"
            }
            Work::Action(label) => {
                name = Some(bounded(label));
                "action"
            }
            Work::View(label) => {
                name = Some(bounded(label));
                "view"
            }
            Work::Frame => "frame",
            Work::Layout => "layout",
            Work::Prepaint => "prepaint",
            Work::Paint => "paint",
            Work::Present => "present",
        };
        Self {
            kind,
            name,
            source,
            start_ms: millis(span.start.saturating_duration_since(origin)),
            duration_ms: millis(span.elapsed),
            depth: span.depth,
        }
    }
}
fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

#[derive(Serialize)]
struct Record<'a> {
    run: &'a Run,
    observed_unix_ms: u64,
    threshold_ms: u64,
    phase: &'static str,
    during_active_use: bool,
    start_ms: f64,
    stall_ms: f64,
    event_count: usize,
    incidents_dropped: usize,
    contributors_elided: usize,
    contributors: Vec<Contributor>,
}
impl<'a> Record<'a> {
    fn new(run: &'a Run, origin: Instant, incident: Incident) -> Self {
        Self {
            run,
            observed_unix_ms: unix_ms(),
            threshold_ms: THRESHOLD.as_millis() as u64,
            phase: if incident.steady { "steady" } else { "startup" },
            during_active_use: incident.in_use,
            start_ms: millis(incident.root.start.saturating_duration_since(origin)),
            stall_ms: millis(incident.root.elapsed),
            event_count: incident.events,
            incidents_dropped: incident.lost,
            contributors_elided: incident.events - incident.longest.len(),
            contributors: incident
                .longest
                .into_iter()
                .map(|span| Contributor::new(origin, span))
                .collect(),
        }
    }
}
#[derive(Serialize)]
struct Active<'a> {
    record_kind: &'static str,
    run: &'a Run,
    observed_unix_ms: u64,
    threshold_ms: u64,
    elapsed_ms: f64,
    work: Contributor,
}
impl<'a> Active<'a> {
    fn new(run: &'a Run, origin: Instant, span: Span) -> Self {
        Self {
            record_kind: "active_task",
            run,
            observed_unix_ms: unix_ms(),
            threshold_ms: ACTIVE_THRESHOLD.as_millis() as u64,
            elapsed_ms: millis(span.elapsed),
            work: Contributor::new(origin, span),
        }
    }
}

fn source_file(file: &str) -> String {
    let relative = file
        .strip_prefix("crates/")
        .or_else(|| file.strip_prefix("vendor/"))
        .or_else(|| file.rsplit_once("/crates/").map(|(_, tail)| tail))
        .or_else(|| file.rsplit_once("/vendor/").map(|(_, tail)| tail))
        .unwrap_or_else(|| file.rsplit('/').next().unwrap_or("unknown"));
    bounded(relative)
}
fn safe_input_kind(kind: &str) -> &'static str {
    match kind {
        "key_down" => "key_down",
        "key_up" => "key_up",
        "mouse_down" => "mouse_down",
        "mouse_up" => "mouse_up",
        "mouse_move" => "mouse_move",
        "mouse_exited" => "mouse_exited",
        "scroll_wheel" => "scroll_wheel",
        "pinch" => "pinch",
        "file_drop_exit" => "file_drop_exit",
        _ => "other",
    }
}
fn bounded(value: &str) -> String {
    let mut end = value.len().min(MAX_STRING_BYTES);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

struct BoundedBuffer(Vec<u8>);
impl Write for BoundedBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.0.len().saturating_add(bytes.len()) > MAX_RECORD_BYTES - 1 {
            return Err(io::Error::other("diagnostic record cap"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn encode(record: &impl Serialize) -> io::Result<Vec<u8>> {
    let mut buffer = BoundedBuffer(Vec::with_capacity(MAX_RECORD_BYTES));
    serde_json::to_writer(&mut buffer, record)?;
    buffer.0.push(b'\n');
    Ok(buffer.0)
}

struct Sink {
    path: PathBuf,
    writer: Option<storage::Log>,
    disabled: bool,
}
impl Sink {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            writer: None,
            disabled: false,
        }
    }
    fn record(&mut self, record: &impl Serialize) {
        if self.disabled {
            return;
        }
        if self.write(record).is_err() {
            self.disable();
        }
    }
    fn write(&mut self, record: &impl Serialize) -> io::Result<()> {
        let bytes = encode(record)?;
        if self.writer.is_none() {
            self.writer = Some(storage::Log::open(&self.path)?);
        }
        if let Some(writer) = self.writer.as_mut() {
            writer.append(&bytes)?;
        }
        Ok(())
    }
    fn flush(&mut self) {
        if self
            .writer
            .as_mut()
            .is_some_and(|writer| writer.flush().is_err())
        {
            self.disable();
        }
    }
    fn disable(&mut self) {
        self.disabled = true;
        self.writer = None;
    }
}

#[cfg(test)]
mod tests;
