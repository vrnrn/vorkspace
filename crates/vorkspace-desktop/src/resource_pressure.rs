//! On-demand details for system pressure and running work owned by the app.
use crate::{notifications::delivery::Target, panel_kit::spinner};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use vorkspace_core::{
    process::TurnToken,
    resources::{self, OwnedProcess, Pressure, Sample},
};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, Context, EventEmitter, FontWeight, Role, SharedString, Task, div, prelude::*, px,
};
const POLL: Duration = Duration::from_secs(3);

/// What the monitor shows for a session that owns running work.
pub(crate) struct SessionInfo {
    pub(crate) title: SharedString,
    pub(crate) source: Option<SharedString>,
    pub(crate) provider: Option<String>,
}

/// A request names the exact turn observed when the control was rendered.
#[derive(Clone)]
pub(crate) struct StopSession {
    pub(crate) session: i64,
    pub(crate) turn: TurnToken,
    sequence: u64,
}

enum StopTarget {
    Session { id: i64, turn: TurnToken },
    Tool(String),
}

impl StopTarget {
    fn still_running(&self, rows: &[OwnedProcess]) -> bool {
        rows.iter().any(|row| match self {
            Self::Session { id, turn } => row.session == *id && &row.turn == turn,
            Self::Tool(stamp) => row.identity == *stamp,
        })
    }
}

struct PendingStop {
    sequence: u64,
    target: StopTarget,
}

pub(crate) struct ResourceMonitor {
    pressure: Pressure,
    sample: resources::Usage,
    open: bool,
    pressure_seen: bool,
    processes: Vec<OwnedProcess>,
    loading: bool,
    error: Option<String>,
    stop_error: Option<String>,
    stop_sequence: u64,
    stopping: Option<PendingStop>,
    expanded: HashSet<i64>,
    refresh: Option<Task<()>>,
}
impl EventEmitter<StopSession> for ResourceMonitor {}
impl EventEmitter<Target> for ResourceMonitor {}
impl ResourceMonitor {
    pub(crate) fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            pressure: Pressure::default(),
            sample: Default::default(),
            open: false,
            pressure_seen: false,
            processes: Vec::new(),
            loading: false,
            error: None,
            stop_error: None,
            stop_sequence: 0,
            stopping: None,
            expanded: HashSet::new(),
            refresh: None,
        }
    }
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
    pub(crate) fn displayed_sessions(&self) -> impl Iterator<Item = i64> + '_ {
        self.groups().map(|group| group[0].session)
    }
    fn groups(&self) -> impl Iterator<Item = &[OwnedProcess]> {
        self.processes.chunk_by(|a, b| a.session == b.session)
    }
    fn reasons(&self) -> String {
        self.pressure
            .reasons
            .iter()
            .map(|r| r.label())
            .collect::<Vec<_>>()
            .join(" · ")
    }
    /// Shell owns visibility, including when the window is occluded or
    /// Settings covers Analytics. Sampling never runs behind another page.
    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.open == active {
            return;
        }
        self.open = active;
        self.refresh = None;
        self.stopping = None;
        self.processes.clear();
        self.expanded.clear();
        self.sample = Default::default();
        self.pressure = Pressure::default();
        self.pressure_seen = false;
        self.loading = active;
        self.error = None;
        self.stop_error = None;
        if active {
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(crate) fn system_usage(&self) -> resources::Usage {
        self.sample
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        cx.foreground_executor().take_stall_time();
        self.refresh = Some(cx.spawn(async move |this, cx| {
            let mut prior_cpu = None;
            let mut stall_share = 0.;
            loop {
                let agents = cx.update(|cx| crate::conversation::turn_driver::agents(cx));
                let (usage, rows, cpu) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut cpu = prior_cpu;
                        let usage = resources::usage(&mut cpu);
                        let rows = match agents() {
                            Ok(remote) => resources::processes(remote),
                            Err(error) => resources::ProcessSnapshot {
                                usage_error: Some(error),
                                ..Default::default()
                            },
                        };
                        (usage, rows, cpu)
                    })
                    .await;
                prior_cpu = cpu;
                if this
                    .update(cx, |this, cx| {
                        this.sample = usage;
                        this.pressure
                            .sample(Sample { usage, stall_share }, Instant::now());
                        this.pressure_seen |= this.pressure.active;
                        this.loading = false;
                        if this
                            .stopping
                            .as_ref()
                            .is_some_and(|stop| !stop.target.still_running(&rows.processes))
                        {
                            this.stopping = None;
                        }
                        this.processes = stable_order(&this.processes, rows.processes);
                        this.error = rows.usage_error;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }

                let start = Instant::now();
                cx.background_executor().timer(POLL).await;
                let elapsed = start.elapsed();
                let stalls = cx
                    .foreground_executor()
                    .take_stall_time()
                    .max(elapsed.saturating_sub(POLL));
                stall_share = (stalls.as_secs_f64() / elapsed.as_secs_f64()).min(1.);
            }
        }));
    }
    fn begin_stop(&mut self, target: StopTarget, cx: &mut Context<Self>) -> Option<u64> {
        if !self.open || self.stopping.is_some() {
            return None;
        }
        self.stop_error = None;
        self.refresh = None;
        self.stop_sequence = self.stop_sequence.wrapping_add(1);
        let sequence = self.stop_sequence;
        self.stopping = Some(PendingStop { sequence, target });
        cx.notify();
        Some(sequence)
    }

    fn stop_session(&mut self, session: i64, turn: TurnToken, cx: &mut Context<Self>) {
        if let Some(sequence) = self.begin_stop(
            StopTarget::Session {
                id: session,
                turn: turn.clone(),
            },
            cx,
        ) {
            cx.emit(StopSession {
                session,
                turn,
                sequence,
            });
        }
    }

    pub(crate) fn finish_session_stop(
        &mut self,
        request: &StopSession,
        stopped: bool,
        cx: &mut Context<Self>,
    ) {
        let result = if stopped {
            Ok(())
        } else {
            Err("This turn has already ended.".into())
        };
        self.finish_stop(request.sequence, result, cx);
    }

    fn finish_stop(&mut self, sequence: u64, result: Result<(), String>, cx: &mut Context<Self>) {
        if !self.open
            || self
                .stopping
                .as_ref()
                .is_none_or(|stop| stop.sequence != sequence)
        {
            return;
        }
        if let Err(error) = result {
            self.stopping = None;
            self.stop_error = Some(error);
        }
        self.refresh(cx);
        cx.notify();
    }

    fn stop_tool(&mut self, pid: u32, identity: String, turn: TurnToken, cx: &mut Context<Self>) {
        let Some(sequence) = self.begin_stop(StopTarget::Tool(identity.clone()), cx) else {
            return;
        };
        let remote = crate::conversation::turn_driver::remote_tool(&turn, cx);
        let work = cx.background_executor().spawn(async move {
            if let Some((endpoint, run)) = remote {
                endpoint.stop_tool(run, pid, identity)
            } else {
                resources::stop_tool(pid, &identity, &turn)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| this.finish_stop(sequence, result, cx));
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn panel(
        &mut self,
        sessions: &HashMap<i64, SessionInfo>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.pressure.active;
        let reasons = self.reasons();
        let count = self.groups().count();
        let busy = self.stopping.is_some();
        let error_line = |id: &'static str, text: SharedString| {
            div()
                .id(id)
                .role(Role::Alert)
                .aria_label(text.clone())
                .mt_3()
                .text_size(px(12.))
                .text_color(status(StatusColor::Danger, 1.))
                .child(text)
        };
        div()
            .id("execution-monitor")
            .debug_selector(|| "execution-monitor".into())
            .role(Role::Group)
            .aria_label("Running work")
            .relative()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .pt_3()
                    .child(
                        div()
                            .text_size(px(16.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Running work"),
                    )
                    .child(
                        div().min_w_0().flex_1().text_size(px(12.)).text_color(content(0.6))
                            .when(count > 0, |d| {
                                d.child(format!("{count} {}", if count == 1 { "session" } else { "sessions" }))
                            }),
                    )
            )
            .child(
                div()
                    .px_4().pt_1().pb_3()
                    .text_size(px(13.))
                    .flex()
                    .flex_col()
                    .when(active || self.pressure_seen, |d| {
                        d.child(div().mt_2()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .rounded(px(radius::CONTAINER))
                            .bg(content(0.04))
                            .px_3()
                            .py(px(10.))
                            .child(
                                div().mt(px(2.)).child(if active {
                                    icon("circle-alert", 16.).text_color(status(StatusColor::Warning, 1.))
                                } else {
                                    icon("check", 16.).text_color(status(StatusColor::Success, 1.))
                                }),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .child(div().font_weight(FontWeight::MEDIUM).child(if active {
                                        reasons
                                    } else {
                                        "Usage is back to normal".into()
                                    }))
                                    .child(
                                        div()
                                            .mt(px(2.))
                                            .line_height(px(19.5))
                                            .text_color(content(0.55))
                                            .child(if active {
                                                "Things may feel slower. Stop work you no longer need."
                                            } else {
                                                "The slowdown has cleared."
                                            }),
                                    ),
                            ))
                    })
                    .when(self.error.is_some(), |d| {
                        d.child(error_line(
                            "resource-load-error",
                            "Process usage is unavailable. Known agents can still be stopped. Trying again…".into(),
                        ))
                    })
                    .when_some(self.stop_error.clone(), |d, error| {
                        d.child(error_line("resource-stop-error", error.into()))
                    })
                    .when(self.loading && self.processes.is_empty(), |d| {
                        d.child(
                            div()
                                .id("resource-loading-status")
                                .role(Role::Status)
                                .py_8()
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child(spinner("resource-loading", 14.))
                                .child("Checking running work…"),
                        )
                    })
                    .when(
                        !self.loading && self.processes.is_empty() && self.error.is_none(),
                        |d| {
                            d.child(
                                div()
                                    .py_6()
                                    .text_center()
                                    .text_size(px(12.))
                                    .line_height(px(19.5))
                                    .text_color(content(0.5))
                                    .child(if active {
                                        "No sessions are running. Other apps may be using these resources."
                                    } else {
                                        "No sessions are running."
                                    }),
                            )
                        },
                    )
                    .when(count > 0, |d| {
                        // Analytics owns scrolling. Expanding one session should
                        // move later sessions down the same page.
                        let rows = self.groups()
                            .enumerate()
                            .map(|(ix, rows)| {
                                let id = rows[0].session;
                                self.session_group(ix, id, rows, sessions.get(&id), busy, cx)
                            });
                        d.child(
                            div()
                                .id("running-sessions")
                                .role(Role::List)
                                .aria_label("Running sessions")
                                .flex_shrink_0()
                                .children(rows),
                        )
                        .child(
                            div()
                                .pt_3()
                                .border_t_1()
                                .border_color(content(0.07))
                                .text_size(px(11.))
                                .text_color(content(0.55))
                                .child("Stopping a turn keeps the conversation saved."),
                        )
                    }),
            )
            .into_any_element()
    }

    fn session_group(
        &self,
        ix: usize,
        id: i64,
        rows: &[OwnedProcess],
        session: Option<&SessionInfo>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title: SharedString = session
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Background work".into());
        let process_summary = process_summary(rows);
        let expanded = self.expanded.contains(&id);
        let turn = rows.first().map(|process| process.turn.clone());
        let stopping_session = self.stopping.as_ref().is_some_and(|stop| {
            matches!(stop.target, StopTarget::Session { id: stopping, .. } if stopping == id)
        });
        div()
            .id(("resource-session", id as u64))
            .role(Role::Group)
            .aria_label(format!("Running session {title}"))
            .py_3()
            .when(ix > 0, |d| d.border_t_1().border_color(content(0.07)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(24.))
                            .flex_shrink_0()
                            .rounded(px(radius::CONTROL))
                            .bg(content(0.05))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match session.and_then(|s| s.provider.as_deref()) {
                                Some(provider) => provider_icon(provider, 14.).into_any_element(),
                                None => icon("circle-alert", 14.).into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .when_some(session, |d, info| {
                                let label = info.source.as_ref().map_or_else(
                                    || title.to_string(),
                                    |source| format!("{source} · {title}"),
                                );
                                d.id(("open-running-session", id as u64))
                                    .debug_selector(move || format!("open-running-session-{id}"))
                                    .role(Role::Button)
                                    .map(tab_reachable)
                                    .aria_label(format!("Open {label}"))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(accent_color()))
                                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(Target(id))))
                                    .when_some(info.source.clone(), |d, source| {
                                        d.child(
                                            div()
                                                .max_w(px(162.))
                                                .truncate()
                                                .text_color(content(0.65))
                                                .child(source),
                                        )
                                    })
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title.clone()),
                            )
                            .when(session.is_some(), |d| {
                                d.child(icon("external-link", 11.).text_color(content(0.55)))
                            }),
                    )
                    .when_some(turn, |d, turn| {
                        d.child(
                            crate::controls::button(
                                ("stop-session", id as u64),
                                format!("Stop session {title}"),
                                !busy,
                            )
                            .h(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded(px(radius::CONTROL))
                            .bg(content(0.06))
                            .px(px(10.))
                            .text_size(px(12.))
                            .text_color(content(0.7))
                            .map(|d| {
                                if busy {
                                    d.opacity(0.4)
                                } else {
                                    d.cursor_pointer()
                                        .hover(|s| {
                                            s.bg(status(StatusColor::Danger, 0.1))
                                                .text_color(status(StatusColor::Danger, 1.))
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.stop_session(id, turn.clone(), cx)
                                        }))
                                }
                            })
                            .when(stopping_session, |d| {
                                d.child(spinner(("stop-session-spin", id as u64), 12.))
                            })
                            .child(if stopping_session {
                                "Stopping…"
                            } else {
                                "Stop"
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .id(("resource-processes", id as u64))
                    .debug_selector(move || format!("resource-processes-{id}"))
                    .role(Role::Button)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .aria_label(format!("Processes for {title}"))
                    .aria_description(process_summary.clone())
                    .aria_expanded(expanded)
                    .ml(px(34.))
                    .mt(px(2.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .text_color(content(0.6))
                    .hover(|s| s.text_color(content(1.)))
                    .child(icon(
                        if expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                    ))
                    .child(div().min_w_0().truncate().child(process_summary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded.remove(&id) {
                            this.expanded.insert(id);
                        }
                        cx.notify();
                    })),
            )
            .when(expanded, |d| {
                d.child(
                    div()
                        .ml(px(34.))
                        .mt_2()
                        .pl(px(10.))
                        .border_l_1()
                        .border_color(content(0.07))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children(
                            rows.iter()
                                .map(|process| self.process_row(process, &title, busy, cx)),
                        ),
                )
            })
            .into_any_element()
    }

    fn process_row(
        &self,
        process: &OwnedProcess,
        title: &SharedString,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pid = process.pid;
        let usage = format!(
            "{} · {} · PID {pid}",
            process
                .cpu_percent
                .map_or_else(|| "CPU unavailable".into(), |cpu| format!("{cpu:.0}% CPU"),),
            process
                .memory_bytes
                .map_or_else(|| "Memory unavailable".into(), format_memory),
        );
        let row = div()
            .id(("resource-process", u64::from(pid)))
            .role(Role::Group)
            .aria_label(process.name.clone())
            .aria_description(usage.clone())
            .flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .font_family(vorkspace_ui::fonts::MONO)
                            .text_size(px(12.))
                            .text_color(content(0.8))
                            .child(process.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(content(0.58))
                            .child(usage),
                    ),
            );
        if process.agent {
            return row
                .child(
                    div()
                        .pr_1()
                        .text_size(px(11.))
                        .text_color(content(0.6))
                        .child("Agent"),
                )
                .into_any_element();
        }
        let identity = process.identity.clone();
        let turn = process.turn.clone();
        let stopping = self.stopping.as_ref().is_some_and(
            |stop| matches!(&stop.target, StopTarget::Tool(stamp) if stamp == &identity),
        );
        row.child(
            crate::controls::button(
                ("stop-process", pid as u64),
                format!("Stop tool {} for {title} (PID {pid})", process.name),
                !busy,
            )
            .flex_shrink_0()
            .rounded(px(radius::SMALL))
            .px(px(6.))
            .py_1()
            .text_size(px(11.))
            .text_color(content(0.7))
            .map(|d| {
                if busy {
                    d.opacity(0.4)
                } else {
                    d.cursor_pointer()
                        .hover(|s| {
                            s.bg(status(StatusColor::Danger, 0.1))
                                .text_color(status(StatusColor::Danger, 1.))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.stop_tool(pid, identity.clone(), turn.clone(), cx);
                        }))
                }
            })
            .child(if stopping { "Stopping…" } else { "Stop tool" }),
        )
        .into_any_element()
    }
}

/// Keep controls under the pointer while CPU usage changes between polls:
/// known processes keep their place and sessions keep their order.
fn stable_order(previous: &[OwnedProcess], mut rows: Vec<OwnedProcess>) -> Vec<OwnedProcess> {
    if rows.len() < 2 {
        return rows;
    }
    // Group even the first sample, which can interleave several new sessions.
    // Subsequent paints borrow consecutive slices of this one ordered sample.
    let mut sessions = HashMap::new();
    for (index, row) in previous.iter().chain(&rows).enumerate() {
        sessions.entry(row.session).or_insert(index);
    }
    let processes: HashMap<_, _> = previous
        .iter()
        .enumerate()
        .map(|(i, row)| (row.identity.as_str(), i))
        .collect();
    rows.sort_by_key(|row| {
        (
            sessions[&row.session],
            processes
                .get(row.identity.as_str())
                .copied()
                .unwrap_or(usize::MAX),
        )
    });
    rows
}

fn process_summary(rows: &[OwnedProcess]) -> String {
    let count = rows.len();
    let noun = if count == 1 { "process" } else { "processes" };
    let mut parts = vec![format!("{count} {noun}")];
    if let Some(cpu) = rows
        .iter()
        .try_fold(0., |sum, row| Some(sum + row.cpu_percent?))
    {
        parts.push(format!("{cpu:.0}% CPU"));
    }
    if let Some(bytes) = rows.iter().try_fold(0u64, |total, row| {
        Some(total.saturating_add(row.memory_bytes?))
    }) {
        parts.push(format_memory(bytes));
    }
    if parts.len() == 1 {
        parts.push("Usage unavailable".into());
    }
    parts.join(" · ")
}

fn format_memory(bytes: u64) -> String {
    let mb = bytes as f64 / 1024. / 1024.;
    if mb >= 1024. {
        format!("{:.1} GB", mb / 1024.)
    } else if mb < 1. {
        "<1 MB".into()
    } else {
        format!("{} MB", mb.round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, session: i64, cpu: f64) -> OwnedProcess {
        OwnedProcess {
            pid,
            identity: pid.to_string(),
            session,
            turn: (&std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))).into(),
            name: format!("process {pid}"),
            cpu_percent: Some(cpu),
            memory_bytes: Some(0),
            agent: false,
        }
    }

    #[test]
    fn session_groups_are_contiguous_even_on_the_first_sample_and_after_turnover() {
        let first = stable_order(
            &[],
            vec![
                row(3, 9, 60.),
                row(5, 7, 50.),
                row(2, 9, 40.),
                row(7, 7, 39.),
            ],
        );
        let pids = |rows: &[OwnedProcess]| rows.iter().map(|r| r.pid).collect::<Vec<_>>();
        assert_eq!(pids(&first), [3, 2, 5, 7]);
        let next = stable_order(
            &first,
            vec![
                row(8, 12, 95.),
                row(9, 11, 80.),
                row(2, 9, 78.),
                row(7, 7, 62.),
                row(10, 12, 58.),
                row(1, 9, 56.),
                row(3, 9, 40.),
            ],
        );
        assert_eq!(pids(&next), [3, 2, 1, 7, 8, 10, 9]);
    }

    #[test]
    fn the_monitor_never_reports_partial_usage_as_a_session_total() {
        let mut rows = [row(1, 5, 92.), row(2, 5, 30.)];
        rows[1].memory_bytes = Some(8 * 1024 * 1024);
        assert_eq!(process_summary(&rows), "2 processes · 122% CPU · 8 MB");
        rows[0].cpu_percent = None;
        assert_eq!(process_summary(&rows), "2 processes · 8 MB");
        rows[1].memory_bytes = None;
        assert_eq!(process_summary(&rows), "2 processes · Usage unavailable");
    }

    impl ResourceMonitor {
        pub(crate) fn show_processes_for_test(&mut self, ids: &[i64], cx: &mut Context<Self>) {
            self.refresh = None;
            self.loading = false;
            self.processes = stable_order(
                &[],
                ids.iter()
                    .enumerate()
                    .map(|(index, id)| row(index as u32 + 1, *id, 1.))
                    .collect(),
            );
            cx.notify();
        }
    }

    #[test]
    fn known_rows_keep_their_place_as_usage_changes() {
        let first = vec![row(1, 10, 90.), row(2, 20, 50.), row(3, 10, 10.)];
        let first = stable_order(&[], first);
        let next = vec![
            row(3, 10, 99.),
            row(4, 30, 80.),
            row(2, 20, 70.),
            row(1, 10, 1.),
        ];
        let pids: Vec<_> = stable_order(&first, next).iter().map(|r| r.pid).collect();
        assert_eq!(pids, [1, 3, 2, 4]);
    }

    #[test]
    fn memory_shows_small_processes_and_fractional_gigabytes() {
        assert_eq!(format_memory(512 * 1024), "<1 MB");
        assert_eq!(format_memory(300 * 1024 * 1024), "300 MB");
        assert_eq!(format_memory(3 * 1024 * 1024 * 1024 / 2), "1.5 GB");
    }

    #[test]
    fn sampling_follows_monitor_visibility_in_its_own_window() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(|cx| {
            let monitor = cx.new_entity(ResourceMonitor::new);
            let other = cx.new_entity(ResourceMonitor::new);
            monitor.update(cx, |m, cx| {
                assert!(m.refresh.is_none());
                m.set_active(true, cx);
                assert!(m.refresh.is_some());
                m.set_active(false, cx);
                assert!(m.refresh.is_none());
                assert!(!m.is_open());
            });
            assert!(other.read(cx).refresh.is_none());
        });
    }
}
