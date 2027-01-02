//! Analytics is a static destination like Home and Search. Render from
//! prepared totals only. UI frames never parse a transcript or start a poll.
use super::page::{self, GAP, card, link, quiet, row, stack, title};
use super::*;
use crate::controls::{button, secondary_button};
use chrono::{Datelike, Local};
use vorkspace_core::analytics::{
    Book, Breakdown, Filter, Group, History, Period, PriceSource, Report, Total,
};
use vorkspace_core::context::format_token_total;
use vorkui::{Div, Hsla};
mod breakdown;
mod charts;
mod prices;
mod requests;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Usage,
    Execution,
    Prices,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Heat {
    #[default]
    Daily,
    Weekly,
    Cumulative,
}

/// Which read is needed by the visible page. Execution has its own sampler.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dashboard {
    Home,
    Usage,
    Prices,
}

#[derive(Default)]
pub(super) struct Analytics {
    pub(super) open: bool,
    pub(super) work: requests::Work,
    page: Page,
    visible: Option<Dashboard>,
    history: Arc<History>,
    read: Option<vorkui::Task<()>>,
    dirty: bool,
    error: Option<String>,
    prices: Option<PriceSource>,
    pricing_busy: bool,
    queue_busy: bool,
    /// The desired state of a failed change, until any window saves it.
    pub(super) queue_retry: Option<bool>,
    extra_waiting: usize,
    price_message: Option<String>,
    report: Option<Report>,
    period: Period,
    filter: Filter,
    heat: Heat,
    calendar_tip:
        std::rc::Rc<std::cell::RefCell<Option<vorkui::WeakEntity<crate::controls::Tooltip>>>>,
    tokens: bool,
    group: Group,
    order: breakdown::Order,
    selection: Option<String>,
    limit: usize,
    scroll: ScrollHandle,
    midnight: Option<vorkui::Task<()>>,
}

impl Shell {
    pub(super) fn showing_analytics(&self) -> bool {
        self.pages.analytics.open
            && self.workspace.active.is_none()
            && self.pages.settings.is_none()
            && self.pages.search.is_none()
    }

    pub(super) fn show_analytics(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.showing_analytics() {
            self.prepare_static_page(window, cx);
        }
        let a = &mut self.pages.analytics;
        a.open = true;
        a.extra_waiting = 0;
        a.page = page;
        a.scroll.set_offset(Default::default());
        self.finish_navigation(window, cx);
    }

    pub(super) fn sync_dashboard_visibility(&mut self, cx: &mut Context<Self>) {
        if self.workspace.active.is_some() || self.pages.search.is_some() {
            self.pages.analytics.open = false;
        }
        let analytics = self.showing_analytics();
        let home = self.showing_home();
        let monitor =
            self.window.visible && analytics && self.pages.analytics.page == Page::Execution;
        let visible = if !self.window.visible {
            None
        } else if home {
            Some(Dashboard::Home)
        } else if analytics {
            match self.pages.analytics.page {
                Page::Usage => Some(Dashboard::Usage),
                Page::Prices => Some(Dashboard::Prices),
                Page::Execution => None,
            }
        } else {
            None
        };
        if self.resources.read(cx).is_open() != monitor {
            self.resources
                .update(cx, |view, cx| view.set_active(monitor, cx));
        }
        self.sync_request_history(monitor, cx);
        self.sync_home_cards(visible == Some(Dashboard::Home), cx);
        let a = &mut self.pages.analytics;
        if a.visible == visible {
            return;
        }
        a.visible = visible;
        a.error = None;
        if (!analytics || a.page != Page::Usage)
            && let Some(report) = &mut a.report
        {
            report.breakdown = None;
        }
        if visible.is_none() {
            a.read = None;
            a.dirty = false;
            a.midnight = None;
            return;
        }
        if a.midnight.is_none() {
            self.schedule_dashboard_date(cx);
        }
        self.refresh_analytics(cx);
    }

    fn schedule_dashboard_date(&mut self, cx: &mut Context<Self>) {
        let now = Local::now();
        let Some(next) = now.date_naive().succ_opt().and_then(|day| {
            vorkspace_core::time::local_minute_ms(day.and_time(chrono::NaiveTime::MIN)).earliest()
        }) else {
            return;
        };
        self.pages.analytics.midnight = Some(cx.spawn(async move |this, cx| {
            crate::wait_until(next, cx).await;
            let _ = this.update(cx, |this, cx| {
                if this.pages.analytics.visible.is_some() {
                    this.schedule_dashboard_date(cx);
                    this.refresh_dashboard(cx);
                }
            });
        }));
    }

    pub(super) fn refresh_dashboard(&mut self, cx: &mut Context<Self>) {
        self.refresh_home_cards(cx);
        self.refresh_analytics(cx);
    }

    pub(super) fn refresh_analytics(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.pages.analytics;
        let Some(visible) = a.visible else {
            return;
        };
        if a.read.is_some() {
            a.dirty = true;
            return;
        }
        a.dirty = false;
        let store = self.store.clone();
        let old = a.history.clone();
        let (period, filter) = (a.period, a.filter);
        let read = cx.background_executor().spawn(async move {
            with_reader(&store, |reader| {
                let (history, prices, report) = match visible {
                    Dashboard::Home => {
                        let (history, prices) = reader.usage_history(&old)?;
                        let report = Report::overview(&history, period, Local::now().date_naive());
                        (Arc::new(history), prices, Some(report))
                    }
                    Dashboard::Usage => {
                        let (history, prices, report) =
                            reader.usage_report(&old, period, filter)?;
                        (Arc::new(history), prices, Some(report))
                    }
                    Dashboard::Prices => (old, reader.price_source()?, None),
                };
                Ok((history, prices, report))
            })
        });
        a.read = Some(cx.spawn(async move |this, cx| {
            let data = read.await;
            let _ = this.update(cx, |this, cx| {
                let a = &mut this.pages.analytics;
                a.read = None;
                if a.visible.is_none() {
                    return;
                }
                let mut check = false;
                match data {
                    Ok((history, prices, report)) => {
                        a.history = history;
                        if !a.dirty {
                            let now = vorkspace_core::time::now_ms();
                            check = prices
                                .checked
                                .is_none_or(|t| t > now || now - t >= 86_400_000);
                            a.prices = Some(prices);
                            if report.is_some() {
                                a.report = report;
                            }
                            a.error = None;
                        }
                    }
                    Err(e) if !a.dirty => a.error = Some(e),
                    Err(_) => {}
                }
                if a.dirty {
                    this.refresh_analytics(cx);
                } else if check && !cfg!(test) {
                    this.sync_prices(false, cx);
                }
                cx.notify();
            });
        }));
    }

    fn sync_prices(&mut self, manual: bool, cx: &mut Context<Self>) {
        let a = &mut self.pages.analytics;
        if a.pricing_busy {
            return;
        }
        a.pricing_busy = true;
        a.price_message = None;
        let store = self.store.clone();
        let shared = self.app_core.read(cx).bot_roster.clone();
        let work = cx.background_executor().spawn(async move {
            let Some(at) = locked(&store)?.begin_price_check(manual)? else {
                return Ok(false);
            };
            let raw = Book::download()?;
            locked(&store)?.save_prices(at, &raw)?;
            Ok::<_, String>(true)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            if matches!(result, Ok(true)) {
                cx.update(|cx| {
                    shared.update(cx, |_, cx| cx.emit(crate::bots::DashboardChanged::Usage))
                });
            }
            let _ = this.update(cx, |this, cx| {
                let a = &mut this.pages.analytics;
                a.pricing_busy = false;
                a.price_message = match result {
                    Ok(true) => Some("Rates updated from GitHub.".into()),
                    Ok(false) => None,
                    Err(e) => Some(format!("{e} Using saved rates.")),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn choice(id: impl Into<vorkui::ElementId>, label: &'static str, selected: bool) -> Div {
    link(id, label)
        .aria_selected(selected)
        .px(px(9.))
        .py(px(3.))
        .rounded(px(10.))
        .when(selected, |d| d.bg(content(0.1)).text_color(content(1.)))
        .child(label)
}
fn segment() -> Div {
    row()
        .gap(px(1.))
        .flex_wrap()
        .p(px(2.))
        .rounded(px(12.))
        .bg(content(0.045))
}
fn marker(color: Hsla) -> Div {
    div()
        .size(px(9.))
        .rounded(px(2.5))
        .bg(color)
        .flex_shrink_0()
}
fn tint(i: usize) -> Hsla {
    vorkui::rgb([0x8fa5c6, 0xe49e75, 0x8a8a8a][i]).into()
}

fn exact(n: u64) -> String {
    let mut value = n.to_string();
    let mut digits = value.len();
    while digits > 3 {
        digits -= 3;
        value.insert(digits, ',');
    }
    value
}

fn pct(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{:.1}%", n * 100.))
}
fn dollars(n: f64) -> String {
    if n > 0. && n < 0.01 {
        prices::rate(n)
    } else {
        format!("${n:.2}")
    }
}
fn estimate(t: &Total) -> String {
    if t.count() == 0 || t.unpriced == t.count() {
        "—".into()
    } else if t.unpriced > 0 && t.usd() >= 0.0001 {
        format!("{}+", dollars(t.usd()))
    } else {
        dollars(t.usd())
    }
}
fn cost_share(part: &Total, total: &Total) -> Option<f64> {
    // Unknown rates must not look like free usage.
    (total.usd() > 0. && (part.unpriced == 0 || part.usd() > 0.)).then(|| part.usd() / total.usd())
}
fn change(report: &Report, total: &Total, filter: Filter) -> String {
    if report.period == Period::Year {
        return "Year to date".into();
    }
    let prior = report.prior(filter);
    if total.unpriced > 0 || prior.unpriced > 0 {
        return "Partial pricing".into();
    }
    if prior.usd() == 0. {
        return "No prior cost".into();
    }
    let delta = (total.usd() / prior.usd() - 1.) * 100.;
    if report.period == Period::Today {
        format!("{delta:+.1}% vs. yesterday")
    } else {
        format!(
            "{delta:+.1}% vs. prior {} days",
            report.period.days(report.today)
        )
    }
}

impl Shell {
    pub(super) fn analytics_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let width = self.pane_available_width();
        let compact = width < 720.;
        let a = &self.pages.analytics;
        let page = a.page;
        let tabs =
            segment().children(
                [
                    (Page::Usage, "analytics-usage", "Usage"),
                    (Page::Execution, "analytics-execution", "Execution"),
                    (Page::Prices, "analytics-pricing", "Model pricing"),
                ]
                .into_iter()
                .map(|(next, id, label)| {
                    choice(id, label, page == next)
                        .debug_selector(move || id.into())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_analytics(next, window, cx)
                        }))
                }),
            );
        let pending = self.pending_home_count();
        let heading = row()
            .flex_wrap()
            .gap_3()
            .child(page::heading("Analytics").debug_selector(|| "analytics-heading".into()))
            .when(pending > 0, |d| {
                d.child(
                    link("analytics-inbox", "Open waiting requests on Home")
                        .debug_selector(|| "analytics-inbox".into())
                        .child(marker(warning()))
                        .child(format!("Needs you · {pending}"))
                        .child(icon("chevron-right", 12.))
                        .on_click(cx.listener(|this, _, window, cx| this.show_home(window, cx))),
                )
            });
        let header = row()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_3()
            .child(heading)
            .child(tabs);
        let mut body = page::page_frame(width)
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(header.mb_2());
        if page != Page::Execution
            && let Some(error) = &a.error
        {
            body = body.child(quiet(error.clone()).text_color(warning()));
        }
        body = match page {
            Page::Execution => body
                .child(self.execution_stats(compact, cx))
                .children(self.work_section(compact, cx)),
            Page::Prices => body.child(self.price_list(width, cx)),
            Page::Usage => body.child(self.usage_report(width, compact, cx)),
        };
        page::surface("analytics", "Analytics", width, &a.scroll)
            .child(body)
            .into_any_element()
    }

    pub(super) fn queue_button(&self, paused: bool, cx: &Context<Self>) -> Div {
        let retry = self.pages.analytics.queue_retry == Some(!paused);
        let (id, normal, again, glyph) = if paused {
            ("resume-work-queue", "Resume queue", "Retry resume", "play")
        } else {
            ("pause-work-queue", "Pause queue", "Retry pause", "pause")
        };
        let label = if retry { again } else { normal };
        secondary_button(id, label, false, self.pages.analytics.queue_busy)
            .debug_selector(move || if retry { format!("retry-{id}") } else { id.into() })
            .aria_description(if paused {
                "Start waiting sessions as space becomes available."
            } else {
                "Let running sessions finish and hold new working sessions. Direct chats stay available."
            })
            .child(icon(glyph, 12.).text_color(content(0.7)))
            .child(label)
            .on_click(cx.listener(move |this, event, _, cx| {
                if this.pages.analytics.queue_busy || crate::controls::repeated(event) {
                    return;
                }
                let shared = this.app_core.read(cx).bot_roster.clone();
                if shared.read(cx).work_queue_paused() != paused {
                    return;
                }
                let saved = shared.update(cx, |roster, cx| roster.set_work_queue_paused(!paused, cx));
                this.pages.analytics.queue_busy = true;
                this.pages.analytics.queue_retry = None;
                cx.notify();
                cx.spawn(async move |this, cx| {
                    // Resuming the queue can start paid work. Keep the real state
                    // visible and let the user choose when to retry.
                    let confirmed = matches!(saved.recv().await, Ok(Ok(())));
                    let _ = this.update(cx, |this, cx| {
                        this.pages.analytics.queue_busy = false;
                        if !confirmed && shared.read(cx).work_queue_paused() == paused {
                            this.pages.analytics.queue_retry = Some(!paused);
                        }
                        cx.notify();
                    });
                }).detach();
            }))
    }

    fn execution_stats(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let limits = shared.execution_limits();
        let paused = shared.work_queue_paused();
        let mut running = 0;
        let mut waiting = Vec::new();
        if let Some(roster) = shared.committed() {
            for bot in &roster.bots {
                for task in bot.tasks.iter().filter(|s| s.result.is_none()) {
                    if task.queued_prompt.is_some() {
                        waiting.push((&bot.name, task));
                    } else {
                        running += 1;
                    }
                }
            }
        }
        let usage = self.resources.read(cx).system_usage();
        let memory = match usage.memory_pressure {
            Some(0 | 1) => "Normal",
            Some(2) => "Elevated",
            Some(_) => "High",
            None => "—",
        };
        let stats = figure_grid(
            [
                ("Bot work slots", format!("{running} / {}", limits.global)),
                ("Queued", waiting.len().to_string()),
                (
                    "System CPU",
                    usage.cpu_percent.map_or("—".into(), |p| format!("{p:.0}%")),
                ),
                ("Memory pressure", memory.into()),
            ]
            .map(|(name, value)| figure(name, value, "", true)),
            compact,
        );
        stack(GAP)
            .child(
                card().gap_3().child(stats).child(
                    row()
                        .justify_between()
                        .flex_wrap()
                        .child(if paused {
                            quiet("Queue paused. Running sessions and chats can continue.")
                                .text_color(warning())
                        } else {
                            quiet(format!(
                                "Up to {} per Bot. Direct chats don’t use slots.",
                                limits.per_bot
                            ))
                        })
                        .child(
                            row()
                                .flex_wrap()
                                .child(self.queue_button(paused, cx))
                                .child(
                                    secondary_button(
                                        "analytics-limits",
                                        "Edit execution limits",
                                        false,
                                        false,
                                    )
                                    .child("Edit limits")
                                    .on_click(cx.listener(
                                        |this, _, window, cx| {
                                            this.open_settings(
                                                crate::settings::Section::Execution,
                                                window,
                                                cx,
                                            )
                                        },
                                    )),
                                ),
                        ),
                ),
            )
            .when(!waiting.is_empty(), |d| {
                // This is an age-ordered view. Only the scheduler can decide
                // which session is eligible for the next available slot.
                waiting.sort_unstable_by_key(|(_, s)| (s.started_at, s.session));
                let shown = 6 + self.pages.analytics.extra_waiting;
                let rows = waiting.iter().take(shown).filter_map(|(owner, s)| {
                    let ticket = s.ticket.clone()?;
                    let label = format!("{ticket} · {owner}");
                    let id = format!("waiting-session-{}", s.session);
                    Some(
                        button(
                            SharedString::from(id.clone()),
                            format!("Open {label} · {}", s.title),
                            true,
                        )
                        .debug_selector(move || id.clone())
                        .map(super::home::list_row)
                        .child(
                            stack(1.)
                                .flex_1()
                                .child(div().truncate().child(s.title.clone()))
                                .child(quiet(label).truncate()),
                        )
                        .child(icon("chevron-right", 12.).text_color(content(0.6)))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.show_work_ticket(ticket.clone(), window, cx)
                            },
                        )),
                    )
                });
                d.child(
                    card()
                        .child(
                            page::card_header()
                                .child(title("Waiting sessions"))
                                .child(quiet("Open a task to review or cancel")),
                        )
                        .children(rows)
                        .when(waiting.len() > shown, |d| {
                            d.child(link("more-waiting-sessions", "Show more").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.pages.analytics.extra_waiting += 12;
                                    cx.notify();
                                }),
                            ))
                        }),
                )
            })
            .child(card().p(px(5.)).child(self.execution_panel(cx)))
    }

    fn usage_report(&self, width: f32, compact: bool, cx: &mut Context<Self>) -> Div {
        let a = &self.pages.analytics;
        let breakdown = a.report.as_ref().and_then(|r| r.breakdown.as_ref());
        let filters = segment().children(
            [Filter::All, Filter::Codex, Filter::Claude, Filter::Other]
                .into_iter()
                .filter(|f| {
                    *f != Filter::Other
                        || a.filter == Filter::Other
                        || a.report.as_ref().is_some_and(Report::other)
                })
                .map(|f| {
                    let id = format!("analytics-filter-{}", f.label());
                    let selected = breakdown.map_or(a.filter, |b| b.filter);
                    choice(SharedString::from(id.clone()), f.label(), selected == f)
                        .debug_selector(move || id.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.pages.analytics.filter != f {
                                this.pages.analytics.filter = f;
                                this.pages.analytics.selection = None;
                                this.refresh_analytics(cx);
                                cx.notify();
                            }
                        }))
                }),
        );
        let tools = row()
            .flex_wrap()
            .justify_between()
            .child(filters)
            .child(self.period_controls(cx));
        let body = stack(GAP).child(tools);
        // Publish the new selection and figures together. Replacing the
        // chart with a single line mid-read collapses the whole page.
        let (Some(r), Some(details)) = (a.report.as_ref(), breakdown) else {
            return body.child(quiet(if a.error.is_some() {
                "Usage unavailable"
            } else {
                "Reading saved usage…"
            }));
        };
        let total = &details.total;
        let cost = details.cost_per_task.map_or_else(|| "—".into(), dollars);
        let updating = a.read.is_some() && (r.period != a.period || details.filter != a.filter);
        let comparison = if updating {
            "Updating…".into()
        } else {
            change(r, total, details.filter)
        };
        let figures = [
            ("Estimated API cost", estimate(total), comparison),
            (
                "Total tokens",
                format_token_total(total.count()),
                format!("{} output", format_token_total(total.tokens[3])),
            ),
            (
                "Cache hit rate",
                pct(total.hit_rate()),
                format!("{} cached input", format_token_total(total.tokens[1])),
            ),
            (
                "Cost per task",
                cost,
                format!(
                    "{} completed {}",
                    details.completed,
                    if details.completed == 1 {
                        "task"
                    } else {
                        "tasks"
                    }
                ),
            ),
        ];
        let summary = card()
            .gap(px(18.))
            .child(figure_grid(
                figures.map(|(name, value, sub)| figure(name, value, &sub, compact)),
                compact,
            ))
            .child(div().h_px().bg(content(0.07)))
            .child(self.trend_chart(r, details, width, cx));
        body.child(summary)
            .when(total.unpriced > 0, |d| {
                let message = format!(
                    "{} tokens have no matching price. Costs include only priced usage.",
                    format_token_total(total.unpriced)
                );
                d.child(quiet(message).text_color(warning()))
            })
            .when(total.uncertain_tier, |d| {
                d.child(quiet(
                    "Some requests have only a turn total. Those estimates use standard short rates.",
                ))
            })
            .child(self.breakdown(details, width, cx))
            .child(quiet(
                "Estimated in USD at current standard API rates. Cost per task uses this period’s spend on completed tasks.",
            ))
    }

    pub(super) fn select_cost_period(&mut self, period: Period, cx: &mut Context<Self>) {
        if self.pages.analytics.period != period {
            self.pages.analytics.period = period;
            self.pages.analytics.selection = None;
            self.refresh_analytics(cx);
            cx.notify();
        }
    }

    fn displayed_cost_period(&self) -> Period {
        let a = &self.pages.analytics;
        a.report.as_ref().map_or(a.period, |r| r.period)
    }

    pub(super) fn cost_period_items(&self) -> Vec<MenuItem> {
        let selected = self.displayed_cost_period();
        Period::ALL
            .into_iter()
            .map(|p| {
                MenuAction::new(p.label(), p.label())
                    .checked(p == selected)
                    .into()
            })
            .collect()
    }

    fn period_controls(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.displayed_cost_period();
        segment().children(Period::ALL.into_iter().map(|period| {
            let id = format!("analytics-period-{}", period.label());
            choice(
                SharedString::from(id.clone()),
                period.label(),
                period == selected,
            )
            .debug_selector(move || id.clone())
            .on_click(cx.listener(move |this, _, _, cx| this.select_cost_period(period, cx)))
        }))
    }
}
fn figure_grid([a, b, c, d]: [Div; 4], compact: bool) -> Div {
    let line = || row().items_start().flex_wrap().gap(px(12.));
    if compact {
        stack(GAP)
            .child(line().children([a, b]))
            .child(line().children([c, d]))
    } else {
        line().children([a, b, c, d])
    }
}

fn figure(name: &'static str, value: String, sub: &str, compact: bool) -> Div {
    stack(5.)
        .debug_selector(move || format!("figure-{name}"))
        .flex_1()
        .min_w(px(110.))
        .child(quiet(name))
        .child(
            div()
                .text_size(px(if compact { 21. } else { 27. }))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(if compact { 27. } else { 34. }))
                .truncate()
                .child(value),
        )
        .when(!sub.is_empty(), |d| d.child(quiet(sub.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{home::tests::click, tests::window_with_scale};
    use vorkui::{TestAppContext, VisualTestContext};

    #[test]
    fn small_charges_keep_distinct_axis_labels_and_unknown_costs_have_no_share() {
        assert_eq!(dollars(0.01), "$0.01");
        assert_eq!(dollars(0.005), "$0.005");
        assert_eq!(dollars(0.00228), "$0.0023");
        assert_eq!(dollars(0.000005), "<$0.0001");
        let mut total = Total {
            tokens: [1, 0, 0, 0],
            unpriced: 1,
            ..Total::default()
        };
        let missing = total;
        total.merge(&Total {
            tokens: [0, 0, 0, 1],
            cost: [0., 0., 0., 0.000005],
            ..Total::default()
        });
        assert_eq!(estimate(&total), "<$0.0001");
        assert_eq!(cost_share(&missing, &total), None);
        assert_eq!(cost_share(&total, &total), Some(1.));
    }

    #[test]
    fn execution_pauses_new_work_and_home_resumes_the_same_queue() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = window_with_scale(cx, 80);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        v.simulate_resize(vorkui::size(px(1120.), px(758.)));
        v.run_until_parked();
        let paused = |cx: &mut VisualTestContext| {
            win.update(cx, |shell, _, cx| {
                let saved = locked(&shell.store).unwrap().work_queue_paused().unwrap();
                assert_eq!(
                    shell
                        .app_core
                        .read(cx)
                        .bot_roster
                        .read(cx)
                        .work_queue_paused(),
                    saved
                );
                saved
            })
            .unwrap()
        };
        click(v, "rail-analytics");
        click(v, "analytics-execution");
        assert!(!paused(v));
        click(v, "pause-work-queue");
        assert!(paused(v));
        assert!(v.debug_bounds("resume-work-queue").is_some());
        click(v, "rail-home");
        click(v, "resume-work-queue");
        assert!(!paused(v));
        assert!(v.debug_bounds("resume-work-queue").is_none());
        click(v, "rail-analytics");
        click(v, "analytics-execution");
        assert!(v.debug_bounds("pause-work-queue").is_some());
    }

    #[test]
    fn failed_queue_writes_keep_the_saved_state_and_offer_the_same_action() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = window_with_scale(cx, 80);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        v.simulate_resize(vorkui::size(px(1120.), px(758.)));
        let db = win.update(v, |shell, _, _| shell.store.clone()).unwrap();
        v.run_until_parked();
        click(v, "rail-analytics");
        click(v, "analytics-execution");
        for (paused, control, retry) in [
            (false, "pause-work-queue", "retry-pause-work-queue"),
            (true, "resume-work-queue", "retry-resume-work-queue"),
        ] {
            if paused {
                click(v, "rail-home");
            }
            locked(&db).unwrap().fail_setting_for_test(Some((
                "work-queue-paused",
                "SQLite error /private/storage",
            )));
            click(v, control);
            assert_eq!(locked(&db).unwrap().work_queue_paused().unwrap(), paused);
            assert!(v.debug_bounds("app-error").is_none());
            assert!(v.debug_bounds(retry).is_some());
            locked(&db).unwrap().fail_setting_for_test(None);
            click(v, retry);
            assert_ne!(locked(&db).unwrap().work_queue_paused().unwrap(), paused);
            assert!(v.debug_bounds(retry).is_none());
        }
    }

    #[test]
    fn execution_opens_the_selected_chat_after_expanding_another_session() {
        let cx = &mut TestAppContext::new();
        let (win, a, b) = window_with_scale(cx, 80);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        v.simulate_resize(vorkui::size(px(1280.), px(1024.)));
        v.run_until_parked();
        click(v, "rail-analytics");
        click(v, "analytics-execution");
        win.update(v, |shell, _, cx| {
            shell.resources.update(cx, |monitor, cx| {
                monitor.show_processes_for_test(&[b, a, b, b, b, b, b, b], cx);
            });
        })
        .unwrap();
        v.run_until_parked();
        let destination = format!("open-running-session-{a}");
        let before = v.debug_bounds(&destination).unwrap();
        click(v, &format!("resource-processes-{b}"));
        let after = v.debug_bounds(&destination).unwrap();
        assert!(after.top() > before.top() + px(160.));
        click(v, &destination);
        win.update(v, |shell, _, cx| {
            assert_eq!(shell.workspace.active, Some(a));
            assert!(!shell.resources.read(cx).is_open());
        })
        .unwrap();
    }

    #[test]
    fn execution_metrics_stay_in_pairs_at_high_zoom() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = window_with_scale(cx, 160);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        v.simulate_resize(vorkui::size(px(820.), px(743.)));
        v.run_until_parked();
        click(v, "rail-analytics");
        click(v, "analytics-execution");
        let [working, queued, cpu, memory] =
            ["Bot work slots", "Queued", "System CPU", "Memory pressure"]
                .map(|name| v.debug_bounds(&format!("figure-{name}")).unwrap());
        assert_eq!(working.top(), queued.top());
        assert_eq!(cpu.top(), memory.top());
        assert_eq!(queued.left(), memory.left());
        assert!(working.right() < queued.left());
        assert!(working.bottom() < cpu.top());
    }

    #[test]
    fn home_today_selector_and_usage_share_a_period_without_moving_the_grid() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = window_with_scale(cx, 80);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        v.simulate_resize(vorkui::size(px(1280.), px(920.)));
        v.run_until_parked();
        click(v, "rail-home");
        let first = v.debug_bounds("token-activity").unwrap();
        click(v, "home-period");
        click(v, "menu-action-Today");
        assert!(v.debug_bounds("menu-action-Today").is_none());
        assert_eq!(v.debug_bounds("token-activity"), Some(first));
        win.update(v, |s, _, _| {
            let report = s.pages.analytics.report.as_ref().unwrap();
            assert_eq!(report.period, Period::Today);
            assert!(report.breakdown.is_none());
        })
        .unwrap();
        click(v, "rail-analytics");
        win.update(v, |s, _, _| {
            let report = s.pages.analytics.report.as_ref().unwrap();
            assert_eq!(report.period, Period::Today);
            assert_eq!(
                report.breakdown.as_ref().unwrap().rows(Group::Days).len(),
                1
            );
        })
        .unwrap();
        click(v, "analytics-period-30 days");
        click(v, "rail-home");
        win.update(v, |s, _, _| {
            let report = s.pages.analytics.report.as_ref().unwrap();
            assert_eq!(report.period, Period::Month);
            assert!(report.breakdown.is_none());
        })
        .unwrap();
    }

    #[test]
    fn a_damaged_ticket_only_affects_pages_that_need_the_board() {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = window_with_scale(cx, 80);
        let v = &mut VisualTestContext::from_window(win.into(), cx);
        win.update(v, |s, _, _| {
            let db = locked(&s.store).unwrap();
            db.save_setting("work/ticket/T-1", "{").unwrap();
            db.edit_action_item(vorkspace_core::store::ActionEdit::Add {
                title: "Check the release notes".into(),
                due: None,
            })
            .unwrap();
        })
        .unwrap();
        click(v, "rail-home");
        assert!(v.debug_bounds("action-item-0").is_some());
        win.update(v, |s, _, _| {
            assert!(s.pages.analytics.report.is_some());
            assert!(s.pages.analytics.error.is_none());
        })
        .unwrap();
        click(v, "rail-analytics");
        win.update(v, |s, _, _| {
            assert!(
                s.pages
                    .analytics
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("saved work")
            );
        })
        .unwrap();
        click(v, "analytics-pricing");
        win.update(v, |s, _, _| {
            assert!(s.pages.analytics.error.is_none());
            assert!(s.pages.analytics.prices.is_some());
        })
        .unwrap();
    }
}
