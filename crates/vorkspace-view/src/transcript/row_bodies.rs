//! Rendering each large row kind. `row_body` chooses among these and adds the
//! layout every row shares.
use super::*;
use vorkspace_ui::radius;
use vorkui::AnyElement;

impl TranscriptView {
    pub(super) fn assignment_message_body(
        &self,
        start: usize,
        assignment: Assignment,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.expanded_prompts.contains(&start);
        let from = |text: &str| match &self.assignment_owner {
            Some(name) => format!("{text} from {name}"),
            None => text.to_owned(),
        };
        let (heading, label) = match assignment.kind {
            AssignmentKind::Task(_) => ("Task assignment".to_owned(), from("Instructions")),
            AssignmentKind::FollowUp { .. } => (
                from("Follow-up"),
                if open { "Show less" } else { "Show more" }.to_owned(),
            ),
        };
        let byline = div()
            .debug_selector(|| "app-assignment-byline".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .pb_1()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(content(0.55))
            .child(heading)
            .when_some(assignment.ticket, |d, ticket| {
                d.child(
                    div()
                        .id(("open-assignment-ticket", start))
                        .debug_selector(|| "open-assignment-ticket".into())
                        .role(Role::Button)
                        .map(vorkspace_ui::theme::tab_reachable)
                        .aria_label(format!("Open task {ticket}"))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(accent_color())
                        .hover(|s| s.text_color(content(1.)))
                        .child(ticket.clone())
                        .child(icon("external-link", 11.))
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(Box::new(OpenTicket(ticket.to_string())), cx);
                        }),
                )
            })
            .child(
                div()
                    .id(("copy-app-instructions", start))
                    .debug_selector(|| "copy-app-instructions".into())
                    .role(Role::Button)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .aria_label("Copy complete session instructions")
                    .cursor_pointer()
                    .hover(|style| style.text_color(content(1.)))
                    .child("Copy instructions")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Only reconstruct the original payload on demand.
                        if let Some(text) = this.assignment_instructions(start) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    })),
            );
        let disclosure = div()
            .id(("assignment-instructions", start))
            .debug_selector(|| "assignment-instructions".into())
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label(label.clone())
            .aria_expanded(open)
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(content(0.65))
            .hover(|s| s.text_color(content(1.)))
            .child(icon(
                if open {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                13.,
            ))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_prompt(start, cx)));
        let block = div()
            .id(("app-assignment", start))
            .debug_selector(|| "app-assignment".into())
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .pt_3();
        match assignment.kind {
            AssignmentKind::Task(_) => block.child(byline).child(body).child(
                div()
                    .flex()
                    .pt_1()
                    .when(open, |d| d.pb_2())
                    .child(disclosure),
            ),
            AssignmentKind::FollowUp { expandable } => block
                .child(byline.when(expandable, |d| d.child(disclosure)))
                .child(body),
        }
        .into_any_element()
    }

    fn bot_message(&self, start: usize) -> Option<std::borrow::Cow<'_, str>> {
        let rows = self.source.get(start..)?;
        if rows.first()?.role != "bot-system" || !rows[0].first {
            return None;
        }
        let count = 1 + rows[1..].iter().take_while(|row| !row.first).count();
        Some(vorkspace_core::transcript::message_text(&rows[..count]))
    }

    pub(super) fn assignment_instructions(&self, start: usize) -> Option<String> {
        let saved = self.bot_message(start)?;
        let (_, instructions) = vorkspace_core::bot::tasks::assignment_presentation(&saved)?;
        Some(instructions.to_owned())
    }

    pub(super) fn report_text(&self, start: usize) -> Option<String> {
        let saved = self.bot_message(start)?;
        let (origin, report) = vorkspace_core::bot::peers::presentation(&saved)?;
        origin.answer.then(|| report.to_owned())
    }

    pub(super) fn main_report_body(
        &self,
        start: usize,
        peer: &vorkspace_core::bot::peers::Origin,
        first: bool,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !first {
            return body;
        }
        let open = self.expanded_prompts.contains(&start);
        div()
            .id(("main-bot-report", start))
            .debug_selector(|| "main-bot-report".into())
            .role(Role::Group)
            .aria_label(format!("Report from {}", peer.name))
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .pt_2()
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pb_1()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.55))
                    .child(Self::bot_pill(
                        peer.name.clone().into(),
                        self.peer_looks.get(&peer.id).copied(),
                    ))
                    .child("reported")
                    .child(
                        div()
                            .id(("main-report-disclosure", start))
                            .debug_selector(|| "main-report-disclosure".into())
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label(if open {
                                "Hide full report"
                            } else {
                                "Show full report"
                            })
                            .aria_expanded(open)
                            .cursor_pointer()
                            .hover(|style| style.text_color(content(1.)))
                            .child(if open { "Hide report" } else { "Show report" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_prompt(start, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("copy-main-report", start))
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label("Copy full report")
                            .cursor_pointer()
                            .hover(|style| style.text_color(content(1.)))
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(text) = this.report_text(start) {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .min_w_0()
                    .text_color(content(if open { 0.9 } else { 0.6 }))
                    .child(body),
            )
            .into_any_element()
    }

    pub(super) fn with_request_details(
        &self,
        start: usize,
        body: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(saved) = self.bot_message(start) else {
            return body;
        };
        let Some((message, details)) = main_request_parts(&saved) else {
            return body;
        };
        let long = self.clamped_prompts.contains(&start)
            || message.len() > vorkspace_core::transcript::ROW_BYTES
            || message.lines().count() > 4
            || self.prompt_lines(message, window) > 4;
        if !long && details.is_none() {
            return body;
        }
        let open = self.expanded_prompts.contains(&start);
        let has_details = details.is_some();
        let label = match (has_details, open) {
            (true, false) => "Show details",
            (true, true) => "Hide details",
            (false, false) => "Show more",
            (false, true) => "Show less",
        };
        div()
            .min_w_0()
            .w_full()
            .flex()
            .flex_col()
            .child(body)
            .child(
                div()
                    .pl_3()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.6))
                    .child(
                        div()
                            .id(("main-request-details", start))
                            .debug_selector(|| "main-request-details".into())
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label(label)
                            .aria_expanded(open)
                            .cursor_pointer()
                            .hover(|style| style.text_color(content(1.)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_prompt(start, cx);
                            })),
                    )
                    .child(
                        div()
                            .id(("copy-main-request", start))
                            .debug_selector(|| "copy-main-request".into())
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label(if has_details {
                                "Copy full message and details"
                            } else {
                                "Copy full message"
                            })
                            .cursor_pointer()
                            .hover(|style| style.text_color(content(1.)))
                            .child("Copy full message")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(text) =
                                    this.bot_message(start).and_then(|s| main_request_copy(&s))
                                {
                                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                                }
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn interjection_row(
        &mut self,
        note: &vorkspace_core::transcript::Interjection,
        message_start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.expanded.contains(&message_start);
        let long = note.text.lines().count() > 4 || note.text.len() > 300;
        let severity = note.severity.as_deref();
        let color = match severity {
            Some("blocker") => vorkspace_ui::theme::danger(),
            Some("concern") => vorkspace_ui::theme::warning(),
            _ => content(0.55),
        };
        div()
            .w_full()
            .min_w_0()
            .py_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().h(px(1.)).flex_1().bg(content(0.12)))
                    .child(
                        div()
                            .id(("interjection-label", message_start))
                            .role(Role::Group)
                            .aria_label(format!("Interjection: {}", note.label()))
                            .text_size(px(12.))
                            .text_color(content(0.55))
                            .child(note.label().to_owned()),
                    )
                    .when_some(severity, |d, severity| {
                        let label = match severity {
                            "blocker" => "Blocker",
                            "concern" => "Concern",
                            "nit" => "Nit",
                            value => value,
                        };
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(color)
                                .child(label.to_owned()),
                        )
                    })
                    .child(div().h(px(1.)).flex_1().bg(content(0.12))),
            )
            .when(!note.text.is_empty(), |d| {
                d.child(
                    div()
                        .w_full()
                        .text_size(px(12.5))
                        .line_height(px(20.))
                        .text_color(content(0.7))
                        .when(!open, |d| d.max_h(px(80.)).overflow_hidden())
                        .child(note.text.clone()),
                )
            })
            .when(long, |d| {
                d.child(
                    div()
                        .id(("interjection-expand", message_start))
                        .role(Role::Button)
                        .map(vorkspace_ui::theme::tab_reachable)
                        .aria_expanded(open)
                        .text_size(px(11.))
                        .text_color(content(0.5))
                        .child(if open { "Show less" } else { "Show more" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(message_start, cx);
                        })),
                )
            })
            .into_any_element()
    }
    pub(super) fn work_line_row(
        &mut self,
        turn: usize,
        expandable: bool,
        message_start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live = self.streaming
            && message_start >= self.live_start
            && self.source[message_start..].iter().all(|r| !r.is_prompt());
        let elapsed = if live {
            self.started.map(|at| at.elapsed())
        } else {
            self.elapsed.get(&turn).copied().or_else(|| {
                self.turns
                    .get(&turn)
                    .and_then(|info| info.duration_ms)
                    .map(std::time::Duration::from_millis)
            })
        };
        let model = self
            .turns
            .get(&turn)
            .map(|info| info.model.trim())
            .filter(|model| !model.is_empty())
            .or_else(|| live.then_some(self.model.as_str()));
        let title = work_title(
            model,
            elapsed.map(|duration| duration.as_millis() as u64),
            live,
        );
        let open = self.work_open(turn, expandable);
        let label = if expandable {
            if open {
                "Hide the work".into()
            } else {
                "Show the work".into()
            }
        } else {
            title.clone()
        };
        div()
            .id(("work-fold", turn))
            .debug_selector(move || format!("work-fold-{turn}"))
            .role(if expandable {
                Role::Button
            } else {
                Role::Label
            })
            .aria_label(label)
            .aria_expanded(open)
            .group("work-fold")
            .flex()
            .items_center()
            .gap_1p5()
            .py_1()
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(content(0.5))
            .child(
                div()
                    .relative()
                    .size(px(14.))
                    .flex_shrink_0()
                    // While the turn works, thinking cells
                    // stand in for the provider mark.
                    .when(!open && live, |d| {
                        d.child(
                            div()
                                .size_full()
                                .flex()
                                .items_center()
                                .when(expandable, |i| {
                                    i.group_hover("work-fold", |s| s.opacity(0.))
                                })
                                .child(crate::panel_kit::spinner(("live-work-cells", turn), 14.)),
                        )
                    })
                    .when(!open && !live, |d| {
                        d.child(
                            provider_icon(
                                self.turns
                                    .get(&turn)
                                    .map(|info| info.provider.as_str())
                                    .filter(|provider| !provider.is_empty())
                                    .unwrap_or(self.provider.as_str()),
                                14.,
                            )
                            .when(expandable, |i| {
                                i.group_hover("work-fold", |s| s.opacity(0.))
                            }),
                        )
                    })
                    .when(expandable, |d| {
                        d.child(
                            icon(
                                if open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                14.,
                            )
                            .absolute()
                            .top_0()
                            .left_0()
                            .when(!open, |i| {
                                i.opacity(0.).group_hover("work-fold", |s| s.opacity(1.))
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .when(live, |d| d.debug_selector(|| "live-work-receipt".into()))
                    .child(if live && self.visible {
                        crate::activity::shimmer(title)
                    } else {
                        div().child(title).into_any_element()
                    }),
            )
            .when(expandable, |d| d.hover(|s| s.text_color(content(0.8))))
            .on_click(cx.listener(move |this, _, _, cx| {
                if expandable {
                    this.work_folds.insert(turn, !open);
                    this.list.pause_following_tail();
                    this.rebuild(turn, cx);
                }
            }))
            .into_any_element()
    }
    /// One dot per message, with a line to the next thought's dot.
    pub(super) fn thought_row(
        &mut self,
        md: &MarkdownRow,
        row: &UiRow,
        ix: usize,
        look: MessageLook,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The text's first line is 24px tall below 4px of padding.
        const DOT: f32 = 16.;
        let start = look.message_start;
        let live = self.streaming && row.message + 1 == self.messages.len();
        let first = row.opens_message();
        let line = content(0.18);
        div()
            .debug_selector(move || format!("thought-{start}-{}", if first { 0 } else { ix }))
            .relative()
            .w_full()
            .pl(px(GUTTER))
            .pb(px(if row.last { 8. } else { 0. }))
            .when(row.joined.above && first, |d| {
                d.child(gutter_line(0., Some(DOT), line))
            })
            .when(row.joined.below, |d| {
                d.child(gutter_line(if first { DOT } else { 0. }, None, line))
            })
            .when(first, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(GUTTER_LINE - 3.))
                        .top(px(DOT - 3.5))
                        .size(px(7.))
                        .rounded_full()
                        .bg(if live {
                            accent_color()
                        } else {
                            // Solid, so the line never shows through a dot.
                            pane_fill().blend(content(0.4))
                        }),
                )
            })
            .child(self.markdown_row(md, row, ix, look, cx))
            .into_any_element()
    }

    pub(super) fn markdown_row(
        &mut self,
        md: &MarkdownRow,
        row: &UiRow,
        ix: usize,
        look: MessageLook,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let MessageLook {
            user,
            error,
            reasoning,
            message_start,
            after_receipt,
            first_prose,
            ..
        } = look;
        let earlier = self.messages[row.message].earlier_updates;
        let body = if let Part::Code { fence, lines } = &md.part {
            self.code(fence.clone(), lines.clone(), ix, cx)
        } else {
            markdown::body_selected(
                md,
                format!("md-{ix}").into(),
                if reasoning {
                    markdown::Tone::Reasoning
                } else {
                    markdown::Tone::Normal
                },
                if reasoning {
                    None
                } else {
                    self.markdown_selection(row.key, message_start, !user && !error, cx)
                },
                &self.file_source,
            )
            .into_any_element()
        };
        div()
            .w_full()
            .flex()
            .pt(px(if first_prose {
                if after_receipt || reasoning { 4. } else { 12. }
            } else {
                md.gap
            }))
            .pl(px(md.indent.saturating_sub(1) as f32 * 24.))
            .when(first_prose && earlier > 0, |d| {
                let open = self.expanded_prompts.contains(&message_start);
                let label = if open {
                    "Show less".to_owned()
                } else {
                    format!("{earlier} earlier")
                };
                d.child(
                    div()
                        .id(("progress-updates", message_start))
                        .debug_selector(move || format!("progress-updates-{message_start}"))
                        .role(Role::Button)
                        .map(vorkspace_ui::theme::tab_reachable)
                        .aria_label(if open {
                            "Hide earlier updates".to_owned()
                        } else {
                            format!("Show {earlier} earlier updates")
                        })
                        .aria_expanded(open)
                        .cursor_pointer()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .h(px(24.))
                        .gap(px(3.))
                        .mr(px(9.))
                        .text_size(px(12.))
                        .text_color(content(0.65))
                        .hover(|s| s.text_color(content(1.)))
                        .child(icon(
                            if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.,
                        ))
                        .child(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.toggle_prompt(message_start, cx)
                            }),
                        ),
                )
            })
            .when(reasoning, |d| d.italic())
            .when(md.quote > 0, |d| {
                d.ml(px(4.)).pl_4().border_l_4().border_color(content(0.2))
            })
            .when(md.indent > 0, |d| {
                d.child(
                    div()
                        .w(px(24.))
                        .flex_shrink_0()
                        .text_color(content(0.78))
                        .child(md.marker.clone().unwrap_or_default()),
                )
            })
            .child(body)
            .into_any_element()
    }
    pub(super) fn plain_row(
        &mut self,
        text: SharedString,
        row: &UiRow,
        attachment_body: Option<AnyElement>,
        look: MessageLook,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let MessageLook {
            user,
            collapsible_prompt,
            stacked,
            error,
            message_start,
            first,
            last,
            ..
        } = look;
        let collapsed = !self.expanded_prompts.contains(&message_start);
        let clamp = collapsible_prompt && first && collapsed;
        // `overflows`: hidden chunks, or more than four wrapped lines.
        let overflows = user
            && last
            && (!first
                || self.clamped_prompts.contains(&message_start)
                || self.prompt_lines(&text, window) > 4);
        div()
            .w_full()
            .relative()
            .flex()
            .flex_col()
            .text_color(if error {
                vorkspace_ui::theme::danger()
            } else {
                content(1.)
            })
            .when(user, |d| {
                // 14px text on a 20px line, 12px / 8px padding.
                d.line_height(px(20.))
                    .px_3()
                    .pt(px(if first { 8. } else { 0. }))
                    .pb(px(if last { 8. } else { 0. }))
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                // Round a measured single-line bubble fully, including
                                // when a window resize makes the same text wrap.
                                let radius = if first && last && bounds.size.height <= px(37.) {
                                    f32::from(bounds.size.height) * 0.5
                                } else {
                                    radius::SURFACE
                                };
                                window.paint_quad(
                                    vorkui::fill(bounds, user_bubble_fill()).corner_radii(
                                        vorkui::Corners {
                                            top_left: px(if first { radius } else { 0. }),
                                            top_right: px(if first { radius } else { 0. }),
                                            bottom_left: px(if last { radius } else { 0. }),
                                            bottom_right: px(if last { radius } else { 0. }),
                                        },
                                    ),
                                );
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
            })
            .children(
                attachment_body.map(|body| div().when(!text.is_empty(), |d| d.mb_2()).child(body)),
            )
            .when(!text.is_empty(), |d| {
                d.child(
                    div()
                        .when(clamp, |d| d.line_clamp(4).text_ellipsis())
                        .child({
                            let styled = vorkui::StyledText::new(text.clone()).with_highlights(
                                markdown::mark_styles(
                                    &text,
                                    vec![],
                                    self.search_highlight(message_start),
                                ),
                            );
                            let layout = styled.layout().clone();
                            let child = styled.into_any_element();
                            if let Some(selection) =
                                self.text_selection(row.key, message_start, false, cx)
                            {
                                selection.wrap(text.clone(), layout, child)
                            } else {
                                child
                            }
                        }),
                )
            })
            .when(overflows, |d| {
                d.child(
                    div().flex().child(
                        div()
                            .id(("prompt-more", message_start))
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_expanded(!collapsed)
                            .mt_1()
                            .px_1()
                            .py(px(2.))
                            .rounded(px(radius::SMALL))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(0.6))
                            .hover(|s| {
                                s.bg(vorkspace_ui::fluid::hover(0.08))
                                    .text_color(content(1.))
                            })
                            .child(if collapsed { "Show more" } else { "Show less" })
                            .on_mouse_down(vorkui::MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_prompt(message_start, cx)
                            })),
                    ),
                )
            })
            .when(user && self.bot && first, |d| {
                d.children(self.reaction_badge(message_start))
            })
            .when(
                user && last
                    && !stacked
                    && (self.hovered_prompt == Some(message_start)
                        || self.hovered_prompt_actions == Some(message_start)),
                |d| d.child(self.prompt_actions(message_start, cx)),
            )
            .into_any_element()
    }
}

/// Every step's icon, dot and line share one column left of its text.
pub(super) const GUTTER: f32 = 20.;
pub(super) const GUTTER_LINE: f32 = 6.5;

/// Drawn by each row within its own bounds, so neighbours never overlap.
pub(super) fn gutter_line(top: f32, height: Option<f32>, color: vorkui::Hsla) -> vorkui::Div {
    div()
        .absolute()
        .left(px(GUTTER_LINE))
        .top(px(top))
        .map(|d| match height {
            Some(height) => d.h(px(height)),
            None => d.bottom_0(),
        })
        .w(px(1.))
        .bg(color)
}

/// The facts about a row's message that its renderers share.
#[derive(Clone, Copy)]
pub(super) struct MessageLook {
    pub user: bool,
    pub collapsible_prompt: bool,
    pub stacked: bool,
    pub error: bool,
    pub reasoning: bool,
    pub message_start: usize,
    pub first: bool,
    pub last: bool,
    pub after_receipt: bool,
    pub first_prose: bool,
}
