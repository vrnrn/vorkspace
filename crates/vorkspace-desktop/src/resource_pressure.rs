//! On-demand details for system pressure and running work owned by the app.
use crate::{panel_kit::spinner, popover::AnchorSlot};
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
    AnyElement, Context, EventEmitter, FocusHandle, FontWeight, Role, ScrollHandle, SharedString,
    Task, Window, div, prelude::*, px,
};
const POLL: Duration = Duration::from_secs(3);

/// What the dialog shows for a session that owns running work.
pub(crate) struct SessionInfo {
    pub(crate) title: SharedString,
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
    visible: bool,
    open: bool,
    pressure_seen: bool,
    processes: Vec<OwnedProcess>,
    loading: bool,
    error: Option<String>,
    stop_error: Option<String>,
    stop_sequence: u64,
    stopping: Option<PendingStop>,
    expanded: HashSet<i64>,
    trigger: FocusHandle,
    dialog: FocusHandle,
    previous_focus: Option<FocusHandle>,
    bounds: AnchorSlot,
    scroll: ScrollHandle,
    refresh: Option<Task<()>>,
}
impl EventEmitter<StopSession> for ResourceMonitor {}
impl ResourceMonitor {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            pressure: Pressure::default(),
            visible: false,
            open: false,
            pressure_seen: false,
            processes: Vec::new(),
            loading: false,
            error: None,
            stop_error: None,
            stop_sequence: 0,
            stopping: None,
            expanded: HashSet::new(),
            trigger: cx.focus_handle(),
            dialog: cx.focus_handle(),
            previous_focus: None,
            bounds: AnchorSlot::default(),
            scroll: ScrollHandle::new(),
            refresh: None,
        }
    }
    pub(crate) fn attach(&mut self, window: &Window, cx: &mut Context<Self>) {
        cx.observe_window_visibility(window, Self::visibility_changed)
            .detach();
    }

    fn visibility_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = window.is_visible();
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.refresh(cx);
        } else {
            self.refresh = None;
            self.pressure = Pressure::default();
            self.pressure_seen = false;
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }
    pub(crate) fn displayed_sessions(&self) -> impl Iterator<Item = i64> + '_ {
        let mut seen = HashSet::new();
        self.processes
            .iter()
            .map(|process| process.session)
            .filter(move |id| seen.insert(*id))
    }
    pub(crate) fn measured_height(&self) -> Option<f32> {
        self.bounds.get().map(|b| b.size.height.as_f32())
    }
    fn reasons(&self) -> String {
        self.pressure
            .reasons
            .iter()
            .map(|r| r.label())
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub(crate) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.previous_focus = window.focused(cx).filter(|f| *f != self.trigger);
        self.open = true;
        self.visible = window.is_visible();
        self.pressure = Pressure::default();
        self.pressure_seen = false;
        self.loading = true;
        self.error = None;
        self.stop_error = None;
        window.focus(&self.dialog, cx);
        self.refresh(cx);
        cx.notify();
    }
    pub(crate) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.refresh = None;
        self.stopping = None;
        self.processes.clear();
        self.expanded.clear();
        let focus = self
            .previous_focus
            .take()
            .unwrap_or_else(|| self.trigger.clone());
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Collect a fresh snapshot only while the dialog is on screen.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open || !self.visible {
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

    /// The dialog body, inside the shell's modal surface.
    pub(crate) fn dialog(
        &mut self,
        sessions: &HashMap<i64, SessionInfo>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.pressure.active;
        let reasons = self.reasons();
        let mut groups: Vec<(i64, Vec<&OwnedProcess>)> = Vec::new();
        for process in &self.processes {
            match groups.iter_mut().find(|(id, _)| *id == process.session) {
                Some((_, rows)) => rows.push(process),
                None => groups.push((process.session, vec![process])),
            }
        }
        let busy = self.stopping.is_some();
        let list_height = 320f32.min(window.viewport_size().height.as_f32() * 0.45);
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
            .id("resource-dialog")
            .debug_selector(|| "resource-dialog".into())
            .role(Role::Dialog)
            .aria_label("Running work")
            .track_focus(&self.dialog)
            .relative()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .child(self.bounds.layout_probe())
            .on_action(cx.listener(
                |this, _: &vorkspace_ui::actions::DismissMenu, window, cx| this.close(window, cx),
            ))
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
                            .when(!groups.is_empty(), |d| {
                                let count = groups.len();
                                d.child(format!("{count} {}", if count == 1 { "session" } else { "sessions" }))
                            }),
                    )
                    .child(
                        icon_button("close-running-work", "Close", "close")
                            .size(px(28.))
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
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
                                                "The slowdown has cleared. You can close this window."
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
                    .when(!groups.is_empty(), |d| {
                        let rows: Vec<AnyElement> = groups
                            .iter()
                            .enumerate()
                            .map(|(ix, (id, rows))| {
                                self.session_group(ix, *id, rows, sessions.get(id), busy, cx)
                            })
                            .collect();
                        d.child(
                            div()
                                .id("running-sessions")
                                .role(Role::List)
                                .aria_label("Running sessions")
                                .max_h(px(list_height))
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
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
        rows: &[&OwnedProcess],
        session: Option<&SessionInfo>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title: SharedString = session
            .map(|s| s.title.clone())
            .unwrap_or_else(|| "Background work".into());
        let memory = rows.iter().try_fold(0u64, |total, row| {
            Some(total.saturating_add(row.memory_bytes?))
        });
        let process_summary = format!(
            "{} {} · {}",
            rows.len(),
            if rows.len() == 1 {
                "process"
            } else {
                "processes"
            },
            memory.map_or_else(|| "Usage unavailable".into(), format_memory)
        );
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
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title.clone()),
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
                    .child(process_summary)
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

impl Render for ResourceMonitor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::controls::rail_icon_button("running-work-button", "Running work", "gauge")
            .aria_expanded(self.open)
            .track_focus(&self.trigger)
            .tab_index(0)
            .when(self.open, |d| d.bg(content(0.1)))
            .on_click(cx.listener(|this, _, window, cx| this.open(window, cx)))
    }
}

/// Keep controls under the pointer while CPU usage changes between polls:
/// known processes keep their place and sessions keep their order.
fn stable_order(previous: &[OwnedProcess], rows: Vec<OwnedProcess>) -> Vec<OwnedProcess> {
    let mut remaining: Vec<Option<OwnedProcess>> = rows.into_iter().map(Some).collect();
    let mut ordered = Vec::new();
    for old in previous {
        if let Some(row) = remaining
            .iter_mut()
            .find(|row| row.as_ref().is_some_and(|r| r.identity == old.identity))
        {
            ordered.extend(row.take());
        }
    }
    ordered.extend(remaining.into_iter().flatten());
    let mut sessions: Vec<i64> = Vec::new();
    for row in previous {
        if !sessions.contains(&row.session) {
            sessions.push(row.session);
        }
    }
    let rank = |id: i64| {
        sessions
            .iter()
            .position(|s| *s == id)
            .unwrap_or(sessions.len())
    };
    // A stable sort keeps the order above within each session.
    ordered.sort_by_key(|row| rank(row.session));
    ordered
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
    fn sampling_follows_the_open_dialog_and_restores_focus() {
        let cx = &mut vorkui::TestAppContext::new();
        let other = cx.add_window(|_, cx| ResourceMonitor::new(cx));
        let window = cx.add_window(|_, cx| ResourceMonitor::new(cx));
        window
            .update(cx, |monitor, window, cx| {
                assert!(monitor.refresh.is_none());
                window.focus(&monitor.trigger, cx);
                monitor.open(window, cx);
                assert!(monitor.refresh.is_some());
                assert!(monitor.dialog.is_focused(window));
            })
            .unwrap();
        other
            .update(cx, |monitor, _, _| {
                assert!(!monitor.is_open());
                assert!(monitor.refresh.is_none());
            })
            .unwrap();
        window
            .update(cx, |monitor, window, cx| {
                monitor.close(window, cx);
                assert!(!monitor.is_open());
                assert!(monitor.refresh.is_none());
                assert!(monitor.trigger.is_focused(window));
            })
            .unwrap();
    }
}
