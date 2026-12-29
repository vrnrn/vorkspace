use super::*;
use vorkspace_core::analytics::Row;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Column {
    #[default]
    Default,
    Name,
    Tokens,
    Hit,
    Cost,
}
#[derive(Default, Clone, Copy)]
pub(super) struct Order {
    column: Column,
    ascending: bool,
}
fn cell(width: f32) -> Div {
    div()
        .w(px(width))
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_end()
        .truncate()
}

fn proportion(r: &Breakdown, row: &Row, group: Group) -> Option<f64> {
    if group == Group::Cache {
        (r.total.count() > 0).then(|| row.total.count() as f64 / r.total.count() as f64)
    } else {
        row.total.hit_rate()
    }
}
fn portion(r: &Breakdown, row: &Row) -> Option<f64> {
    (r.total.usd() > 0.).then(|| row.total.usd() / r.total.usd())
}

impl Shell {
    pub(super) fn breakdown(&self, r: &Breakdown, width: f32, cx: &mut Context<Self>) -> Div {
        let state = &self.pages.analytics;
        let group = state.group;
        let labels = segment().children(Group::ALL.into_iter().map(|g| {
            let label = g.label();
            choice(("usage-group", g as usize), label, g == group)
                .debug_selector(move || format!("breakdown-{label}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let a = &mut this.pages.analytics;
                    a.group = g;
                    a.order = Order::default();
                    a.limit = 0;
                    a.selection = None;
                    cx.notify();
                }))
        }));
        let header = row()
            .flex_wrap()
            .justify_between()
            .child(title("Breakdown"))
            .child(labels);
        let mut rows: Vec<_> = r.rows(group).iter().collect();
        let Order { column, ascending } = state.order;
        let key = if column == Column::Default && !matches!(group, Group::Days | Group::Cache) {
            Column::Cost
        } else {
            column
        };
        rows.sort_by(|(xid, x), (yid, y)| {
            let order = match key {
                Column::Default => {
                    if group == Group::Cache {
                        yid.cmp(xid)
                    } else {
                        xid.cmp(yid)
                    }
                }
                Column::Name => {
                    if group == Group::Days {
                        xid.cmp(yid)
                    } else {
                        x.label.cmp(&y.label)
                    }
                }
                Column::Tokens => x.total.count().cmp(&y.total.count()),
                Column::Hit => proportion(r, x, group)
                    .partial_cmp(&proportion(r, y, group))
                    .unwrap_or(std::cmp::Ordering::Equal),
                Column::Cost => x
                    .total
                    .usd()
                    .total_cmp(&y.total.usd())
                    .then(x.total.count().cmp(&y.total.count())),
            };
            if ascending { order } else { order.reverse() }
        });
        let limit = 7 + state.limit;
        let count = rows.len();
        let compact = width < 600.;
        let cost_w = if compact { 83. } else { 110. };
        let share = width >= 775.;
        let title = match group {
            Group::Bots => "Bot",
            Group::Tasks => "Task",
            Group::Epics => "Epic",
            Group::Models => "Model",
            Group::Days => "Day",
            Group::Cache => "Token type",
        };
        let sort = |col: Column, label: &'static str| {
            let selected = key == col;
            link(("sort", col as usize), label)
                .text_size(px(12.))
                .gap_1()
                .debug_selector(move || format!("order-{label}"))
                .child(label)
                .when(selected, |d| d.child(if ascending { "↑" } else { "↓" }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pages.analytics.order = Order {
                        column: col,
                        ascending: if selected {
                            !ascending
                        } else {
                            col == Column::Name
                        },
                    };
                    cx.notify();
                }))
        };
        let columns = row()
            .px_1()
            .py(px(8.))
            .border_b_1()
            .border_color(content(0.07))
            .child(div().flex_1().child(sort(Column::Name, title)))
            .when(width >= 450., |d| {
                d.child(cell(94.).child(sort(Column::Tokens, "Tokens")))
            })
            .when(!compact, |d| {
                d.child(cell(100.).child(sort(
                    Column::Hit,
                    if group == Group::Cache {
                        "Token share"
                    } else {
                        "Cache hit"
                    },
                )))
            })
            .when(share, |d| d.child(cell(164.).child(quiet("Share of cost"))))
            .child(cell(cost_w).child(sort(Column::Cost, "API cost")));
        let data =
            rows.into_iter()
                .take(limit)
                .enumerate()
                .map(|(index, (id, item))| {
                    let open = state.selection.as_ref() == Some(id);
                    let key = id.to_owned();
                    let selector = format!("usage-row-{index}");
                    let mut lead = row().flex_1().gap_2();
                    if group == Group::Bots
                        && let Some(bot) = self
                            .app_core
                            .read(cx)
                            .bot_roster
                            .read(cx)
                            .committed()
                            .and_then(|r| r.get(id))
                    {
                        lead = lead.child(crate::avatar::bot_avatar(bot, "idle", 22.));
                    } else if group == Group::Models
                        && matches!(item.hint.as_str(), "codex" | "claude" | "omp")
                    {
                        lead = lead.child(provider_icon(&item.hint, 18.));
                    } else if width >= 450. {
                        lead = lead.child(icon(
                            match group {
                                Group::Tasks => "list-todo",
                                Group::Days => "calendar-day",
                                Group::Bots => "message-square",
                                _ => "chart-bar",
                            },
                            16.,
                        ));
                    }
                    let hint = if width < 450. {
                        format!("{} tokens", num(item.total.count()))
                    } else {
                        item.hint.clone()
                    };
                    lead = lead.child(
                        stack(1.)
                            .flex_1()
                            .child(div().truncate().child(item.label.clone()))
                            .when(!hint.is_empty(), |d| d.child(quiet(hint).truncate())),
                    );
                    let fraction = portion(r, item);
                    let toggle =
                        button(
                            ("usage-row", index),
                            format!(
                                "{} · {} tokens · {}",
                                item.label,
                                item.total.count(),
                                estimate(&item.total)
                            ),
                            true,
                        )
                        .debug_selector(move || selector.clone())
                        .aria_expanded(open)
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .py(px(11.))
                        .rounded(px(8.))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(|s| s.bg(content(0.055)))
                        .child(lead)
                        .when(width >= 450., |d| {
                            d.child(cell(94.).child(num(item.total.count())))
                        })
                        .when(!compact, |d| {
                            d.child(cell(100.).child(pct(proportion(r, item, group))))
                        })
                        .when(share, |d| {
                            d.child(
                                cell(164.)
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(84.))
                                            .h(px(5.))
                                            .rounded_full()
                                            .bg(content(0.09))
                                            .child(div().rounded_full().h_full().bg(tint(0)).w(
                                                vorkui::relative(fraction.unwrap_or(0.) as f32),
                                            )),
                                    )
                                    .child(cell(54.).child(pct(fraction))),
                            )
                        })
                        .child(
                            cell(cost_w)
                                .gap(px(5.))
                                .child(estimate(&item.total))
                                .child(icon(
                                    if open {
                                        "chevron-down"
                                    } else {
                                        "chevron-right"
                                    },
                                    12.,
                                )),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pages.analytics.selection = (!open).then(|| key.clone());
                            cx.notify();
                        }));
                    stack(0.)
                        .border_b_1()
                        .border_color(content(0.06))
                        .child(toggle)
                        .when(open, |d| {
                            d.child(self.breakdown_detail(group, id, item, cx))
                        })
                });
        card()
            .gap(px(6.))
            .debug_selector(|| "usage-breakdown".into())
            .child(header)
            .child(columns)
            .children(data)
            .when(count == 0, |d| {
                d.child(quiet("No recorded usage for this selection.").py_4())
            })
            .when(count > 7, |d| {
                d.child(
                    row()
                        .flex_wrap()
                        .justify_between()
                        .pt_2()
                        .child(quiet(format!("{} of {count}", count.min(limit))))
                        .when(count > limit, |d| {
                            d.child(
                                link("more-breakdown", "Show more")
                                    .child("Show more")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pages.analytics.limit += 25;
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(limit > 7, |d| {
                            d.child(
                                link("less-breakdown", "Show fewer")
                                    .child("Show fewer")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pages.analytics.limit = 0;
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            })
    }

    fn breakdown_detail(&self, group: Group, id: &str, item: &Row, cx: &mut Context<Self>) -> Div {
        let names = ["Uncached input", "Cache reads", "Cache writes", "Output"];
        let values = row().flex_wrap().gap(px(12.)).children(
            names
                .into_iter()
                .enumerate()
                .filter(|(i, _)| group != Group::Cache || id == i.to_string())
                .map(|(i, label)| {
                    let cost = if item.total.unpriced == 0 {
                        format!(" · {}", dollars(item.total.cost[i]))
                    } else {
                        String::new()
                    };
                    stack(1.)
                        .min_w(px(140.))
                        .flex_1()
                        .child(quiet(label))
                        .child(format!("{}{cost}", exact(item.total.tokens[i])))
                }),
        );
        let ticket = id.to_string();
        stack(10.)
            .debug_selector(|| "usage-detail".into())
            .bg(content(0.045))
            .rounded(px(9.))
            .p_3()
            .mb_2()
            .text_size(px(13.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(item.label.clone()),
            )
            .child(values)
            .child(
                row().flex_wrap().gap_3().children(
                    item.providers
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| v.count() > 0)
                        .map(|(i, t)| {
                            row().child(marker(tint(i))).child(quiet(format!(
                                "{} · {} tokens · {}",
                                ["Codex", "Claude", "Other"][i],
                                num(t.count()),
                                estimate(t)
                            )))
                        }),
                ),
            )
            .when(item.total.unpriced > 0, |d| {
                d.child(
                    quiet(format!(
                        "{} tokens without a rate",
                        num(item.total.unpriced)
                    ))
                    .text_color(warning()),
                )
            })
            .when(group == Group::Tasks && !id.is_empty(), |d| {
                d.child(
                    link("analytics-open-task", "Open task")
                        .child(format!("Open {id}"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.show_work_ticket(ticket.clone(), window, cx)
                        })),
                )
            })
    }
}
