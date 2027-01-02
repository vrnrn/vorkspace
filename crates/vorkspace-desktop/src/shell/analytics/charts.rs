use super::*;
use crate::controls::Tooltip;
use chrono::{Duration, NaiveDate};
use std::rc::Rc;
use vorkui::{canvas, fill, point, size};

const PROVIDERS: [&str; 3] = ["Codex", "Claude", "Other"];

fn shade(level: usize) -> Hsla {
    if level == 0 {
        return content(0.083);
    }
    let palette = if content(1.).l > 0.5 {
        [0x35404f, 0x4d5d75, DUSTY_BLUE, 0x9fb1ca, 0xd6e0ee]
    } else {
        [0xd6e0ee, 0x9fb1ca, DUSTY_BLUE, 0x4d5d75, 0x35404f]
    };
    vorkui::rgb(palette[level - 1]).into()
}

struct Calendar {
    start: NaiveDate,
    offset: usize,
    cols: usize,
    mode: Heat,
    values: Vec<u64>,
    peak: u64,
    days: usize,
}
impl Calendar {
    fn new(today: NaiveDate, days: &[u64], mode: Heat) -> Self {
        let start = today.with_ordinal(1).unwrap();
        let offset = start.weekday().num_days_from_monday() as usize;
        let count = today
            .with_month(12)
            .unwrap()
            .with_day(31)
            .unwrap()
            .ordinal() as usize;
        let cols = (offset + count).div_ceil(7);
        let values = if mode == Heat::Daily {
            days.to_vec()
        } else {
            let mut weeks = vec![0u64; (offset + days.len()).div_ceil(7)];
            for (i, n) in days.iter().enumerate() {
                let k = (i + offset) / 7;
                weeks[k] = weeks[k].saturating_add(*n);
            }
            if mode == Heat::Cumulative {
                for i in 1..weeks.len() {
                    weeks[i] = weeks[i].saturating_add(weeks[i - 1]);
                }
            }
            weeks
        };
        let peak = values.iter().copied().max().unwrap_or(0).max(1);
        Self {
            start,
            offset,
            cols,
            mode,
            values,
            peak,
            days: days.len(),
        }
    }
    fn tip_at(&self, anchors: &AnchorSlot, p: vorkui::Point<Pixels>) -> String {
        let Some(b) = anchors.get() else {
            return "Token activity".into();
        };
        self.tip(
            (p.x - b.left()).as_f32() / b.size.width.as_f32().max(1.),
            (p.y - b.top()).as_f32() / b.size.height.as_f32().max(1.),
        )
    }
    fn tip(&self, x: f32, y: f32) -> String {
        let col = (x * self.cols as f32).floor() as usize;
        let i = if self.mode == Heat::Daily {
            let absolute = col * 7 + (y * 7.).floor() as usize;
            if absolute < self.offset {
                return "Outside this year".into();
            }
            absolute - self.offset
        } else {
            col
        };
        let Some(value) = self.values.get(i) else {
            return "No activity yet".into();
        };
        let date = |day| {
            (self.start + Duration::days(day as i64))
                .format("%b %-d")
                .to_string()
        };
        let first = (col * 7).saturating_sub(self.offset);
        let last = (col * 7 + 6 - self.offset).min(self.days.saturating_sub(1));
        let label = match self.mode {
            Heat::Daily => date(i),
            Heat::Weekly => format!("{} – {}", date(first), date(last)),
            Heat::Cumulative => format!("Through {}", date(last)),
        };
        let unit = if *value == 1 { "token" } else { "tokens" };
        format!("{label} · {} {unit}", exact(*value))
    }
    fn paint(&self, b: Bounds<Pixels>, window: &mut Window) {
        let pitch = b.size.width.as_f32() / self.cols as f32;
        let h = b.size.height.as_f32();
        let gap = (pitch * 0.2).clamp(0.8, 3.5);
        let w = (pitch - gap).max(1.);
        for (i, &value) in self.values.iter().enumerate() {
            let fraction = value as f32 / self.peak as f32;
            let (col, y, height, color) = if self.mode == Heat::Daily {
                let index = i + self.offset;
                let level = if value == 0 {
                    0
                } else {
                    1 + (4.5 * fraction.sqrt()).floor() as usize
                };
                (
                    index / 7,
                    (index % 7) as f32 * h / 7.,
                    (h / 7. - gap).max(1.),
                    shade(level),
                )
            } else {
                let height = (fraction * h).max(2.);
                (
                    i,
                    h - height,
                    height,
                    if value == 0 { shade(0) } else { shade(3) },
                )
            };
            let origin = b.origin + point(px(pitch * col as f32), px(y));
            window.paint_quad(
                fill(Bounds::new(origin, size(px(w), px(height))), color)
                    .corner_radii(px(3f32.min(w * 0.28).min(height * 0.45))),
            );
        }
    }
}

impl Shell {
    pub(in crate::shell) fn token_activity(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let a = &self.pages.analytics;
        let mode = a.heat;
        let header = page::card_header()
            .child(
                row()
                    .child(title("Token activity"))
                    .child(quiet(Local::now().format("%Y").to_string())),
            )
            .child(
                row().gap(px(1.)).children(
                    [
                        (Heat::Daily, "Daily"),
                        (Heat::Weekly, "Weekly"),
                        (Heat::Cumulative, "Cumulative"),
                    ]
                    .into_iter()
                    .map(|(value, label)| {
                        let id = format!("activity-{label}");
                        choice(SharedString::from(id.clone()), label, mode == value)
                            .debug_selector(move || id.clone())
                            .px(px(6.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pages.analytics.heat = value;
                                cx.notify();
                            }))
                    }),
                ),
            );
        let panel = card()
            .debug_selector(|| "token-activity".into())
            .gap(px(14.))
            .child(header);
        let Some(r) = a.report.as_ref() else {
            return panel.child(quiet(
                a.error.clone().unwrap_or_else(|| "Reading usage…".into()),
            ));
        };
        let chart = Rc::new(Calendar::new(r.today, &r.year, mode));
        let anchors = AnchorSlot::default();
        let paint = chart.clone();
        let hover = chart.clone();
        let target = anchors.clone();
        let tip = a.calendar_tip.clone();
        let active = tip.clone();
        let height = ((page::card_content_width(width) / chart.cols as f32) * 7.).clamp(53., 110.);
        let total = r.year.iter().copied().fold(0, u64::saturating_add);
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        panel
            .justify_between()
            .child(
                stack(6.)
                    .child(
                        div()
                            .id("token-calendar")
                            .debug_selector(|| "token-calendar".into())
                            .relative()
                            .role(Role::Group)
                            .aria_label(format!("{total} tokens this year"))
                            .w_full()
                            .h(px(height))
                            .child(anchors.probe())
                            .child(
                                canvas(|_, _, _| (), move |b, _, w, _| paint.paint(b, w))
                                    .size_full(),
                            )
                            // The grid is one canvas. Update just its open tooltip when
                            // crossing cells, without registering 365 mouse targets.
                            .on_mouse_move(move |event, _, cx| {
                                let Some(view) = active
                                    .borrow()
                                    .as_ref()
                                    .and_then(vorkui::WeakEntity::upgrade)
                                else {
                                    return;
                                };
                                let next = hover.tip_at(&target, event.position);
                                if view.read(cx).0.as_str() != next {
                                    view.update(cx, |tooltip, cx| {
                                        tooltip.0 = next.into();
                                        cx.notify();
                                    });
                                }
                            })
                            .tooltip(move |window, cx| {
                                let text = chart.tip_at(&anchors, window.mouse_position());
                                let view = cx.new_entity(|_| Tooltip(text.into()));
                                tip.replace(Some(view.downgrade()));
                                view.into()
                            }),
                    )
                    .child(
                        row().justify_between().gap(px(0.)).children(
                            months
                                .into_iter()
                                .enumerate()
                                .filter(|(i, _)| width >= 445. || i % 2 == 0)
                                .map(|(_, s)| quiet(s).text_size(px(11.))),
                        ),
                    ),
            )
            .child(
                row()
                    .justify_between()
                    .flex_wrap()
                    .child(quiet(format!(
                        "{} tokens this year",
                        format_token_total(total)
                    )))
                    .when(mode == Heat::Daily, |d| {
                        d.child(
                            row()
                                .gap(px(4.))
                                .child(quiet("Less"))
                                .children((0..6).map(|i| marker(shade(i))))
                                .child(quiet("More")),
                        )
                    })
                    .when(mode != Heat::Daily, |d| {
                        d.child(quiet(if mode == Heat::Weekly {
                            "Tokens per week"
                        } else {
                            "Year to date"
                        }))
                    }),
            )
    }

    pub(in crate::shell) fn api_cost_card(&self, cx: &mut Context<Self>) -> Div {
        let a = &self.pages.analytics;
        let next = |this: &mut Shell,
                    _: &vorkui::ClickEvent,
                    window: &mut Window,
                    cx: &mut Context<Shell>| {
            this.pages.analytics.filter = Filter::All;
            this.pages.analytics.selection = None;
            this.show_analytics(Page::Usage, window, cx);
        };
        let panel = card()
            .debug_selector(|| "home-api-cost".into())
            .justify_between()
            .gap(px(12.))
            .child(
                page::card_header().child(title("API cost")).child(
                    link(
                        "home-period",
                        format!(
                            "Change API cost period, {}",
                            self.displayed_cost_period().label()
                        ),
                    )
                    .relative()
                    .aria_expanded(self.menu_open(&MenuTarget::CostPeriod))
                    .child(self.pages.home.period_anchor.probe())
                    .child(self.displayed_cost_period().label())
                    .child(icon("chevron-down", 12.))
                    .debug_selector(|| "home-period".into())
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.menu_open(&MenuTarget::CostPeriod) {
                            this.close_menu(cx);
                        } else {
                            this.open_menu(
                                MenuTarget::CostPeriod,
                                Anchor::Slot(this.pages.home.period_anchor.clone()),
                                window,
                                cx,
                            );
                        }
                    })),
                ),
            );
        let Some(r) = a.report.as_ref() else {
            return panel.child(quiet(if a.error.is_some() {
                "Usage unavailable"
            } else {
                "Reading usage…"
            }));
        };
        let mut total = Total::default();
        for item in &r.by_provider {
            total.merge(item);
        }
        let note = if a.read.is_some() && r.period != a.period {
            "Updating…".into()
        } else if a.error.is_some() {
            "Last available estimate".into()
        } else if total.unpriced > 0 {
            format!("{} unpriced tokens", format_token_total(total.unpriced))
        } else if total.count() == 0 {
            "No usage in this period".into()
        } else {
            format!("{} · Estimated", change(r, &total, Filter::All))
        };
        let displayed = if r.other() { 3 } else { 2 };
        panel
            .child(
                stack(2.)
                    .child(
                        link("home-cost-total", "Open API costs in Analytics")
                            .debug_selector(|| "home-cost-total".into())
                            .child(
                                div()
                                    .text_size(px(34.))
                                    .line_height(px(40.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(estimate(&total)),
                            )
                            .child(icon("chevron-right", 14.))
                            .on_click(cx.listener(next)),
                    )
                    .child(quiet(note)),
            )
            .child(
                stack(8.)
                    .child(
                        row()
                            .w_full()
                            .h(px(6.))
                            .bg(content(0.065))
                            .rounded_full()
                            .overflow_hidden()
                            .gap(px(0.))
                            .children((0..displayed).filter(|&i| r.by_provider[i].usd() > 0.).map(
                                |i| {
                                    div()
                                        .h_full()
                                        .w(vorkui::relative(
                                            (r.by_provider[i].usd() / total.usd()) as f32,
                                        ))
                                        .bg(tint(i))
                                },
                            )),
                    )
                    .children((0..displayed).map(|i| {
                        let t = &r.by_provider[i];
                        let share = cost_share(t, &total);
                        row()
                            .text_size(px(13.))
                            .when(i < 2, |d| {
                                d.child(provider_icon(if i == 0 { "codex" } else { "claude" }, 16.))
                            })
                            .when(i == 2, |d| d.child(marker(tint(i))))
                            .child(PROVIDERS[i])
                            .child(quiet(pct(share)))
                            .child(div().flex_1())
                            .child(estimate(t))
                    })),
            )
    }

    pub(super) fn trend_chart(
        &self,
        r: &Report,
        details: &Breakdown,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let tokens = self.pages.analytics.tokens;
        let value = |t: &Total| if tokens { t.count() as f64 } else { t.usd() };
        let format_value = |n: f64| {
            if tokens {
                format_token_total(n as u64)
            } else {
                dollars(n)
            }
        };
        let days: Vec<_> = details.rows(Group::Days).iter().collect();
        let mut bins = Vec::new();
        let stride = if days.len() > 90 || (width < 600. && days.len() > 35) {
            7
        } else {
            1
        };
        let mut peak = 0f64;
        // Give a single calendar day a comparable bar without adding yesterday
        // to the selected totals or the daily breakdown.
        if r.period == Period::Today {
            let prior = r.prior(details.filter);
            let bars = std::array::from_fn(|i| {
                if details.filter.includes(i) {
                    value(&r.prior_by_provider[i])
                } else {
                    0.
                }
            });
            peak = value(&prior);
            bins.push((
                bars,
                "Yesterday".to_owned(),
                format!(
                    "Yesterday · {} tokens · {}",
                    exact(prior.count()),
                    estimate(&prior)
                ),
            ));
        }
        for chunk in days.chunks(stride) {
            let mut bars = [0.; 3];
            let mut sum = Total::default();
            for (_, day) in chunk {
                for (bar, t) in bars.iter_mut().zip(day.providers) {
                    *bar += value(&t);
                }
                sum.merge(&day.total);
            }
            let date = |s: &str| {
                NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .unwrap()
                    .format("%b %-d")
                    .to_string()
            };
            let label = if r.period == Period::Today {
                "Today".to_owned()
            } else {
                date(chunk[0].0)
            };
            let span = if chunk.len() == 1 {
                label.clone()
            } else {
                format!("{label} – {}", date(chunk.last().unwrap().0))
            };
            let tip = format!(
                "{span} · {} tokens · {}",
                exact(sum.count()),
                estimate(&sum)
            );
            peak = peak.max(value(&sum));
            bins.push((bars, label, tip));
        }
        peak = peak.max(if tokens { 2. } else { 0.01 });
        let len = bins.len();
        let tick = len.div_ceil(if width < 640. { 3 } else { 8 });
        let graph =
            row()
                .items_end()
                .gap(px(0.))
                .h(px(162.))
                .children(bins.into_iter().enumerate().map(|(n, (bars, label, tip))| {
                    let show = n + 1 == len || (n % tick == 0 && len - n > tick);
                    stack(7.)
                        .flex_1()
                        .h_full()
                        .items_center()
                        .justify_end()
                        .child(
                            div()
                                .id(("usage-bin", n))
                                .w_full()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_end()
                                .tooltip(move |_, cx| {
                                    cx.new_entity(|_| Tooltip(tip.clone().into())).into()
                                })
                                .child(
                                    div()
                                        .w(vorkui::relative(0.65))
                                        .max_w(px(54.))
                                        .flex()
                                        .flex_col()
                                        .rounded_t(px(3.))
                                        .overflow_hidden()
                                        .children(
                                            bars.into_iter()
                                                .enumerate()
                                                .rev()
                                                .filter(|(_, b)| *b > 0.)
                                                .map(|(p, v)| {
                                                    div()
                                                        .w_full()
                                                        .bg(tint(p))
                                                        .h(px((v / peak * 130.) as f32))
                                                }),
                                        ),
                                ),
                        )
                        .child(div().relative().w_full().h(px(18.)).when(show, |d| {
                            d.child(
                                quiet(label)
                                    .absolute()
                                    .w(px(72.))
                                    .text_center()
                                    .when(n == 0 && tick > 1, |d| d.left_0())
                                    .when(n + 1 == len && tick > 1, |d| d.right_0())
                                    .when(tick == 1 || (n > 0 && n + 1 < len), |d| {
                                        d.left(vorkui::relative(0.5)).ml(px(-36.))
                                    }),
                            )
                        }))
                }));
        stack(18.)
            .child(
                row()
                    .justify_between()
                    .flex_wrap()
                    .child(
                        row().children(
                            (0..if r.other()
                                || details.filter == Filter::Other
                                || (r.period == Period::Today && r.prior_by_provider[2].count() > 0)
                            {
                                3
                            } else {
                                2
                            })
                                .filter(|&i| details.filter.includes(i))
                                .map(|i| {
                                    row()
                                        .gap_1()
                                        .child(marker(tint(i)))
                                        .child(quiet(PROVIDERS[i]))
                                }),
                        ),
                    )
                    .child(segment().children(
                        [(false, "API cost"), (true, "Tokens")].into_iter().map(
                            |(is_tokens, label)| {
                                choice(label, label, tokens == is_tokens)
                                    .debug_selector(move || format!("trend-{label}"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.pages.analytics.tokens = is_tokens;
                                        cx.notify();
                                    }))
                            },
                        ),
                    )),
            )
            .child(
                row()
                    .gap_3()
                    .items_start()
                    .child(
                        stack(0.)
                            .h(px(143.))
                            .justify_between()
                            .child(quiet(format_value(peak)))
                            .child(quiet(format_value(peak * 0.5)))
                            .child(quiet(if tokens { "0" } else { "$0" })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .relative()
                            .children([8., 73., 138.].map(|y| {
                                div()
                                    .absolute()
                                    .w_full()
                                    .top(px(y))
                                    .h_px()
                                    .bg(content(0.075))
                            }))
                            .child(graph),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_hit_testing_matches_dates_across_partial_weeks_and_leap_years() {
        // 2012 started on a Sunday and filled part of a 54th column.
        let today = NaiveDate::from_ymd_opt(2012, 12, 31).unwrap();
        let mut days = vec![1; 366];
        days[0] = 1_234_567;
        let daily = Calendar::new(today, &days, Heat::Daily);
        assert_eq!(daily.cols, 54);
        assert_eq!(daily.tip(0., 0.), "Outside this year");
        assert_eq!(daily.tip(0., 0.99), "Jan 1 · 1,234,567 tokens");
        assert_eq!(daily.tip(0.999, 0.01), "Dec 31 · 1 token");
        let weekly = Calendar::new(today, &days, Heat::Weekly);
        assert_eq!(weekly.values[..2], [1_234_567, 7]);
        assert_eq!(weekly.tip(1.5 / 54., 0.), "Jan 2 – Jan 8 · 7 tokens");
        let through = Calendar::new(today, &days, Heat::Cumulative);
        assert_eq!(through.tip(0.999, 0.4), "Through Dec 31 · 1,234,932 tokens");
        let partial = Calendar::new(today.with_ordinal(4).unwrap(), &days[..4], Heat::Weekly);
        assert_eq!(partial.tip(1.5 / 54., 0.), "Jan 2 – Jan 4 · 3 tokens");
        assert_eq!(partial.tip(2.5 / 54., 0.), "No activity yet");
    }
}
