//! Details stay off the composer's normal render path. Hover previews the
//! current reading. Clicking keeps the panel open for scrolling and disclosure.
use super::*;
use vorkspace_core::context::{Breakdown, Category, Usage};
use vorkui::{Div, FocusHandle, Hsla, KeyDownEvent, relative};

#[derive(PartialEq)]
enum State {
    Closed,
    Preview,
    Pinned,
}

pub(super) struct Panel {
    anchor: AnchorSlot,
    focus: FocusHandle,
    state: State,
    expanded: Option<String>,
}

impl Panel {
    pub(super) fn new(cx: &mut Context<Conversation>) -> Self {
        Self {
            anchor: AnchorSlot::default(),
            focus: cx.focus_handle(),
            state: State::Closed,
            expanded: None,
        }
    }

    pub(super) fn previewing(&self) -> bool {
        self.state == State::Preview
    }

    pub(super) fn close(&mut self) {
        self.state = State::Closed;
        self.expanded = None;
    }
}

impl Conversation {
    pub(super) fn context_meter(&self, force: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ratio = self.context.and_then(Usage::ratio);
        if !force
            && self.settings.bot.is_none()
            && self.summary.has_messages
            && self.context.is_none()
        {
            return None;
        }
        let label = match self.context {
            Some(usage) => match usage.window.filter(|n| *n > 0) {
                Some(limit) => format!(
                    "{} context used, {} of {} tokens",
                    percent(usage.used, limit),
                    usage.used,
                    limit
                ),
                None => format!("{} tokens used, context window unknown", usage.used),
            },
            None if self.summary.has_messages => "Context usage unavailable".into(),
            None => "No context used yet".into(),
        };
        let pinned = self.context_panel.state == State::Pinned;
        let visible = self.context_panel.state != State::Closed && self.menu.is_none();
        let ring = div()
            .id("context-meter")
            .debug_selector(|| "context-meter".into())
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(visible)
            .cursor(CursorStyle::Arrow)
            .track_focus(&self.context_panel.focus)
            .tab_stop(true)
            .size(px(22.))
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .when(pinned, |d| d.bg(content(0.08)))
            .focus_visible(|d| d.bg(content(0.12)))
            .child(self.context_panel.anchor.probe())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if this.context_panel.state != State::Pinned && this.menu.is_none() {
                    this.context_panel.state = if *hovered {
                        State::Preview
                    } else {
                        State::Closed
                    };
                    cx.notify();
                }
            }))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.context_panel.state == State::Pinned {
                    this.context_panel.close();
                    window.focus(&this.input.focus_handle(cx), cx);
                } else {
                    this.context_panel.state = State::Pinned;
                    window.focus(&this.context_panel.focus, cx);
                }
                cx.notify();
            }))
            .child(vorkspace_ui::context_meter::ring(ratio.unwrap_or(0.)));
        Some(
            div()
                .flex_shrink_0()
                .child(ring)
                .when(visible, |d| {
                    d.capture_key_down(cx.listener(Self::dismiss_context_on_escape))
                        .child(self.context_popup(label, cx))
                })
                .into_any_element(),
        )
    }

    pub(super) fn dismiss_context_on_escape(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.context_panel.close();
            window.focus(&self.input.focus_handle(cx), cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn context_popup(&self, label: String, cx: &Context<Self>) -> AnyElement {
        let pinned = self.context_panel.state == State::Pinned;
        let mut panel = popover(
            "context-panel",
            Anchor::Slot(self.context_panel.anchor.clone()),
        )
        .side(Side::Top)
        .align(Align::End)
        .without_animation()
        .modal_surface()
        .width(318.)
        .max_height(
            self.context_panel
                .anchor
                .get()
                .map_or(620., |b| (b.top().as_f32() - 16.).clamp(120., 620.)),
        )
        .allow_outside_press();
        if pinned {
            let weak = cx.weak_entity();
            panel = panel.on_dismiss(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.context_panel.close();
                    cx.notify();
                });
            });
        }
        let mut card = div()
            .id("context-details")
            .debug_selector(|| "context-details".into())
            .role(Role::Group)
            .aria_label("Context usage")
            .flex()
            .flex_col()
            .min_h_0()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(content(0.95))
            .p(px(14.))
            .when(pinned, |d| {
                d.overflow_y_scroll()
                    .capture_key_down(cx.listener(Self::dismiss_context_on_escape))
            });
        let Some(usage) = self.context else {
            return panel.child(card.child(label)).into_any_element();
        };
        let transcript = self.transcript.read(cx);
        let details = transcript
            .turns
            .iter()
            .max_by_key(|(at, _)| *at)
            .map(|(_, info)| info)
            .filter(|info| info.provider.is_empty() || info.provider == self.summary.provider)
            .and_then(|info| info.context_breakdown.as_deref())
            .filter(|b| b.used() == usage.used);
        let limit = usage.window.filter(|n| *n > 0);
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_weight(vorkui::FontWeight::MEDIUM)
                    .child("Context"),
            )
            .when(details.is_some_and(|d| d.estimated), |d| {
                d.child(muted("Estimated"))
            });
        card = card.child(top).child(
            div()
                .mt_2()
                .flex()
                .items_center()
                .justify_between()
                .child(limit.map_or_else(
                    || "Window unknown".into(),
                    |w| format!("{} used", percent(usage.used, w)),
                ))
                .child(muted(match limit {
                    Some(w) => format!("{} / {} tokens", tokens(usage.used), tokens(w)),
                    None => format!("{} tokens", tokens(usage.used)),
                })),
        );
        if let Some(limit) = limit {
            card = card.child(meter(usage.used, limit, details));
        }
        if let Some(at) = details.and_then(|b| b.compact_at) {
            card = card.child(
                div()
                    .mt_2()
                    .flex()
                    .justify_between()
                    .child(muted("Auto-compact at"))
                    .child(tokens(at)),
            );
        }
        card = card.child(div().h(px(8.)).flex_shrink_0());
        if let Some(details) = details {
            for (index, row) in details
                .categories
                .iter()
                .enumerate()
                .filter(|(_, r)| !r.deferred)
            {
                card = card.child(self.category(index, row, limit, cx));
            }
        } else {
            card = card.child(line("Used", usage.used, limit, color(0), None));
        }
        if let Some(limit) = limit {
            let remaining = limit.saturating_sub(usage.used);
            let reserve = details.map_or(0, |d| d.reserve.min(remaining));
            card = card.child(div().my(px(6.)).h_px().flex_shrink_0().bg(content(0.08)));
            if reserve > 0 {
                card = card.child(line(
                    "Compaction reserve",
                    reserve,
                    Some(limit),
                    content(0.35),
                    None,
                ));
            }
            card = card.child(line(
                "Free space",
                remaining - reserve,
                Some(limit),
                content(0.12),
                None,
            ));
        }
        if let Some(details) = details {
            for (index, row) in details
                .categories
                .iter()
                .enumerate()
                .filter(|(_, r)| r.deferred)
            {
                card = card.child(self.category(index, row, None, cx));
            }
        }
        if let Some(at) = transcript.last_compaction() {
            let now = vorkspace_core::time::now_ms();
            let when = vorkspace_core::time::relative(at, now);
            let suffix = if when == "now" || now.saturating_sub(at) >= 604_800_000 {
                ""
            } else {
                " ago"
            };
            card = card.child(muted(format!("Compacted {when}{suffix}")).mt_2());
        }
        if !pinned && details.is_some_and(|d| d.categories.iter().any(|c| !c.items.is_empty())) {
            card = card.child(muted("Click the ring to explore").mt_2());
        }
        panel.child(card).into_any_element()
    }

    fn category(
        &self,
        index: usize,
        row: &Category,
        limit: Option<u64>,
        cx: &Context<Self>,
    ) -> Div {
        let expanded = self.context_panel.expanded.as_ref() == Some(&row.name);
        let shade = if row.deferred {
            content(0.28)
        } else {
            color(index)
        };
        let label = row.item_count.map(|n| format!("{} · {n}", row.name));
        let mut header = line(
            label.as_deref().unwrap_or(&row.name),
            row.tokens,
            limit,
            shade,
            (!row.items.is_empty()).then_some(expanded),
        );
        if row.items.is_empty() || self.context_panel.state != State::Pinned {
            return header;
        }
        let name = row.name.clone();
        header = header
            .id(("context-category", index))
            .debug_selector(move || format!("context-category-{index}"))
            .role(Role::Button)
            .aria_label(label.unwrap_or_else(|| name.clone()))
            .aria_expanded(expanded)
            .map(tab_reachable)
            .rounded(px(radius::CONTROL))
            .hover(|d| d.bg(content(0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_panel.expanded = (!expanded).then(|| name.clone());
                cx.notify();
            }));
        let mut list = div().flex().flex_col().flex_shrink_0().child(header);
        if expanded {
            let omitted = row
                .item_count
                .unwrap_or_default()
                .saturating_sub(row.items.len());
            list = list.child(
                div()
                    .debug_selector(move || format!("context-items-{index}"))
                    .flex()
                    .flex_col()
                    .pl(px(18.))
                    .pb_1()
                    .children(row.items.iter().map(|(name, n)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(21.))
                            .child(muted(name.clone()).flex_1().min_w_0().truncate())
                            .child(muted(tokens(*n)))
                    }))
                    .when(omitted > 0, |d| d.child(muted(format!("{omitted} more")))),
            );
        }
        list
    }
}

fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(content(0.64))
        .child(text.into())
}

fn line(name: &str, n: u64, limit: Option<u64>, shade: Hsla, disclosure: Option<bool>) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(25.))
        .flex_shrink_0()
        .gap_2()
        .child(div().size(px(9.)).flex_shrink_0().rounded(px(2.)).bg(shade))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .text_color(content(0.76))
                        .child(name.to_owned()),
                )
                .when_some(disclosure, |d, open| {
                    d.child(
                        icon(
                            if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            11.,
                        )
                        .text_color(content(0.6)),
                    )
                }),
        )
        .child(muted(tokens(n)))
        .child(
            div()
                .w(px(52.))
                .text_right()
                .child(limit.map_or_else(|| "—".into(), |w| percent(n, w))),
        )
}

fn meter(used: u64, window: u64, details: Option<&Breakdown>) -> Div {
    let segment = |n: u64, shade: Hsla| {
        div()
            .flex_shrink_0()
            .h_full()
            .w(relative((n as f64 / window as f64).min(1.) as f32))
            .bg(shade)
    };
    let bar = div()
        .debug_selector(|| "context-segments".into())
        .mt(px(6.))
        .h(px(5.))
        .flex_shrink_0()
        .rounded_full()
        .overflow_hidden()
        .w_full()
        .flex()
        .bg(content(0.12));
    if let Some(details) = details {
        bar.children(
            details
                .categories
                .iter()
                .enumerate()
                .filter(|(_, r)| !r.deferred)
                .map(|(i, row)| segment(row.tokens, color(i))),
        )
        .child(segment(
            details.reserve.min(window.saturating_sub(used)),
            content(0.35),
        ))
    } else {
        bar.child(segment(used, color(0)))
    }
}

fn color(index: usize) -> Hsla {
    const COLORS: [u32; 8] = [
        0x409cf3, 0xe98a45, 0x25b59a, 0xeab445, 0xab91e9, 0xd782a5, 0x72b8c9, 0x9698a5,
    ];
    tint(COLORS[index % COLORS.len()], 1.)
}

fn tokens(n: u64) -> String {
    let (divisor, unit) = if n >= 1_000_000 {
        (1_000_000., "M")
    } else if n >= 1000 {
        (1000., "K")
    } else {
        return n.to_string();
    };
    let amount = format!("{:.1}", n as f64 / divisor);
    format!("{}{unit}", amount.trim_end_matches(".0"))
}

fn percent(n: u64, limit: u64) -> String {
    // Use tenths of a percent to round exact ties consistently.
    let scaled = u128::from(n) * 1000;
    let limit = u128::from(limit);
    if n > 0 && scaled < limit {
        return "<0.1%".into();
    }
    let tenths = (scaled + limit / 2) / limit;
    match tenths % 10 {
        0 => format!("{}%", tenths / 10),
        digit => format!("{}.{digit}%", tenths / 10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conversation::receive_tests::loaded_conversation;
    use vorkui::{TestAppContext, VisualTestContext};

    #[test]
    fn context_panel_keeps_hover_click_expansion_and_escape_distinct() {
        let cx = &mut TestAppContext::new();
        let window = loaded_conversation(cx);
        window
            .update(cx, |chat, w, cx| {
                w.set_ui_scale(0.8, cx);
                chat.set_running_for_test(true);
                w.focus(&chat.input.focus_handle(cx), cx);
                chat.context = Some(Usage {
                    used: 6000,
                    window: Some(100000),
                });
                chat.transcript.update(cx, |v, _| {
                    v.turns.entry(1).or_default().context_breakdown = Some(Box::new(Breakdown {
                        categories: vec![Category {
                            name: "Skills".into(),
                            tokens: 6000,
                            items: (1..=105).map(|i| (format!("Skill {i}"), 50)).collect(),
                            item_count: Some(105),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }));
                });
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(vorkui::size(px(660.), px(480.)));
        visual.run_until_parked();
        let point = |v: &mut VisualTestContext, selector: &str| {
            let bounds = v.debug_bounds(selector).unwrap();
            v.update(|w, _| w.logical_to_platform_bounds(bounds).center())
        };
        let ring = point(visual, "context-meter");
        let outside = vorkui::point(px(25.), px(30.));
        visual.simulate_mouse_move(ring, None, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-segments").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-details").is_none());
        visual.simulate_mouse_move(outside, None, Default::default());
        visual.simulate_mouse_move(ring, None, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-segments").is_some());
        visual.simulate_mouse_move(outside, None, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-details").is_none());
        visual.simulate_click(ring, Default::default());
        visual.run_until_parked();
        visual.simulate_mouse_move(outside, None, Default::default());
        visual.run_until_parked();
        let row = point(visual, "context-category-0");
        visual.simulate_click(row, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-items-0").is_some());
        let content = visual.debug_bounds("context-details").unwrap();
        let anchor = visual.debug_bounds("context-meter").unwrap();
        assert!(content.top() >= px(0.) && content.bottom() <= anchor.top());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-details").is_none());
        window
            .update(visual, |chat, w, cx| {
                assert!(chat.responding());
                assert!(chat.input.focus_handle(cx).is_focused(w));
            })
            .unwrap();
        visual.simulate_mouse_move(outside, None, Default::default());
        visual.simulate_click(ring, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-items-0").is_none());
        visual.simulate_click(outside, Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("context-details").is_none());
    }

    #[test]
    fn context_values_preserve_small_fractions_and_large_windows() {
        assert_eq!(tokens(181500), "181.5K");
        assert_eq!(tokens(1000000), "1M");
        assert_eq!(percent(50, 1000000), "<0.1%");
        assert_eq!(percent(0, 10000), "0%");
        assert_eq!(percent(181500, 1000000), "18.2%");
        assert_eq!(percent(u64::MAX, u64::MAX), "100%");
    }
}
