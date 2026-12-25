//! Rendering one presentation row, including code blocks.
use super::*;

impl TranscriptView {
    pub(super) fn code(
        &mut self,
        fence: Arc<Fence>,
        lines: std::ops::Range<usize>,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> vorkui::AnyElement {
        self.highlight(&fence, cx);
        let first = lines.start == 0;
        let key = fence.key;
        let code = fence.code.clone();
        let copied = self.copied == Some(key);
        let file_link = fence
            .path
            .as_ref()
            .map(|path| crate::file_link::with_line(path, Some(fence.start_line as u64)));
        fence
            .frame(&lines)
            .relative()
            .when(fence.truncated, |d| {
                d.debug_selector(|| "svg-streaming-preview".into())
            })
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .bg(content(0.06))
            .when(first, |d| {
                d.child(
                    div()
                        .when(!fence.label.is_empty(), |d| d.min_h(px(36.)))
                        .when(fence.label.is_empty(), |d| {
                            d.absolute().top(px(6.)).right(px(6.))
                        })
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(content(0.65))
                        .when(!fence.label.is_empty(), |d| {
                            let extension = match fence.language.as_str() {
                                "rust" => "rs",
                                "javascript" => "js",
                                "typescript" => "ts",
                                "python" => "py",
                                "bash" | "shell" => "sh",
                                "markdown" => "md",
                                other => other,
                            };
                            let file = if fence.label.contains('.') {
                                fence.label.clone()
                            } else {
                                format!("code.{extension}")
                            };
                            d.child(crate::activity::file_icon(&file, 16.))
                        })
                        .child(
                            div()
                                .id(("code-file-link", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when_some(file_link, |d, path| {
                                    let menu_path = path.clone();
                                    let origin = self.file_source.clone();
                                    d.role(Role::Link)
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.text_color(vorkspace_ui::theme::accent_color())
                                        })
                                        .on_click(move |event, window, cx| {
                                            if event.click_count() == 1 {
                                                window.dispatch_action(
                                                    Box::new(crate::file_link::OpenPath::Link(
                                                        path.clone(),
                                                        origin.clone(),
                                                    )),
                                                    cx,
                                                );
                                            }
                                        })
                                        .on_mouse_down(
                                            vorkui::MouseButton::Right,
                                            move |event, window, cx| {
                                                markdown::link_menu(
                                                    &menu_path,
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        )
                                })
                                .child(fence.label.clone()),
                        )
                        .child(
                            icon_button(
                                "copy-code",
                                if copied { "Copied" } else { "Copy code" },
                                if copied { "check" } else { "copy" },
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code.strip_suffix("\r\n")
                                            .or_else(|| code.strip_suffix('\n'))
                                            .unwrap_or(&code)
                                            .to_owned(),
                                    ));
                                    this.copied = Some(key);
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(1500))
                                            .await;
                                        let _ = this.update(cx, |this, cx| {
                                            if this.copied == Some(key) {
                                                this.copied = None;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .detach();
                                },
                            )),
                        ),
                )
            })
            .child(
                div()
                    .id(("code-scroll", ix))
                    .overflow_x_scroll()
                    .w_full()
                    .pr_2()
                    .when(first && !fence.label.is_empty(), |d| {
                        d.border_t_1().border_color(content(0.1))
                    })
                    .child(markdown::code_lines_selected(
                        &fence,
                        lines,
                        self.highlights.get(&fence),
                        self.search_match.as_ref().map_or("", |(_, q)| q.as_str()),
                        self.search_match
                            .as_ref()
                            .is_some_and(|(start, _)| *start == self.rows[ix].key.0),
                        self.markdown_selection(
                            self.rows[ix].key,
                            self.messages[self.rows[ix].message].start,
                            self.messages[self.rows[ix].message].role == "assistant",
                            cx,
                        ),
                    )),
            )
            .into_any_element()
    }
    pub(super) fn row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> vorkui::AnyElement {
        self.rendered += 1;
        if let Body::OlderHistory = self.rows[ix].body {
            return self.older_history_row(cx);
        }
        self.row_body(ix, true, window, cx)
    }
    pub(super) fn row_body(
        &mut self,
        ix: usize,
        animate: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> vorkui::AnyElement {
        let row = self.rows[ix].clone();
        let message = &self.messages[row.message];
        if message.role == "session-boundary" {
            let line = || div().flex_1().h(px(1.)).bg(content(0.1));
            return div()
                .flex()
                .w_full()
                .items_center()
                .gap_3()
                .py_3()
                .child(line())
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(content(0.58))
                        .child(self.source[message.start].text.clone()),
                )
                .child(line())
                .into_any_element();
        }
        let user = message.role == "user";
        let stacked = user && self.bot && self.stacks_on_next(message.start);
        let message_turn = message.turn;
        let run = message.run;
        let error = message.role == "error";
        let reasoning = message.role == "reasoning";
        let message_start = message.start;
        let first = row.first;
        let last = row.last;
        // The final answer is under the receipt even while its expanded work
        // is leaving. Its padding must not change when those rows are removed.
        let after_receipt = message.under_line
            || (ix > 0 && matches!(self.rows[ix - 1].body, Body::WorkLine { .. }));
        let first_prose = row.key.1 == 16;
        let attachments = message.attachments.clone();
        let peer = message.peer.clone();
        let attachment_body = (user && first && !attachments.is_empty())
            .then(|| self.attachment_row(&attachments, &format!("sent-{message_start}"), cx));
        let is_tool = matches!(row.body, Body::Tool(_));
        let look = row_bodies::MessageLook {
            user,
            stacked,
            error,
            reasoning,
            message_start,
            first,
            last,
            after_receipt,
            first_prose,
        };
        let body = match row.body {
            Body::Visual(document) => self.visual_row(message_start, document, cx),
            Body::Interjection(ref note) => self.interjection_row(note, message_start, cx),
            Body::BotCard(ref value) => bot_cards::render(value, &self.card_labels, cx),
            Body::OlderHistory => div().into_any_element(),
            Body::Actions { turn, complete } => self.response_actions(turn, run, complete, cx),
            Body::BotHeader { turn } => self.bot_turn_header(turn),
            Body::WorkLine { turn, expandable } => {
                self.work_line_row(turn, expandable, message_start, cx)
            }
            Body::Tool(ref call) => self.tool(call, message_start, cx),
            Body::Todos(ref todos) => todos::settled(todos),
            Body::Markdown(ref md) if reasoning => self.thought_row(md, &row, ix, look, cx),
            Body::Markdown(ref md) => self.markdown_row(md, &row, ix, look, cx),
            Body::Plain(ref text)
                if user
                    && self.bot
                    && first
                    && last
                    && attachments.is_empty()
                    && is_emoji_only(text) =>
            {
                self.emoji_row(text, message_start)
            }
            Body::Plain(ref text) => {
                self.plain_row(text.clone(), &row, attachment_body, look, window, cx)
            }
        };
        let body = if let Some(peer) = peer {
            self.peer_message_body(message_start, &peer, first, last, body)
        } else {
            body
        };
        let key = row.key;
        let receipt = matches!(self.rows[ix].body, Body::WorkLine { .. });
        let prose = matches!(self.rows[ix].body, Body::Markdown(..));
        let card = matches!(self.rows[ix].body, Body::BotCard(_));
        let card_after = card
            && self
                .rows
                .get(ix + 1)
                .is_some_and(|r| matches!(r.body, Body::BotCard(_)));
        let bottom = if card {
            if card_after { 8. } else { 12. }
        } else if reasoning {
            // A thought pads itself, so its line can reach the next dot.
            0.
        } else if receipt || is_tool {
            4.
        } else if last && !user {
            8.
        } else {
            0.
        };
        let natural = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .children(if first {
                self.bot_separator(message_start)
            } else {
                None
            })
            .child(
                div()
                    .id(("row", ix))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(COLUMN))
                            .min_w_0()
                            .px_4()
                            .pt(px(if first && !is_tool && !prose {
                                if user {
                                    4.
                                } else if receipt && !self.bot {
                                    12.
                                } else if card && self.bot {
                                    4.
                                } else {
                                    0.
                                }
                            } else {
                                0.
                            }))
                            .pb(px(if self.bot && user {
                                // `pt-1 pb-5`, or `pb-0` when the next message stacks on it.
                                if last && !stacked { 20. } else { 0. }
                            } else if self.bot && receipt {
                                0.
                            } else {
                                bottom
                            }))
                            .text_size(px(14.))
                            .line_height(px(24.))
                            .when(user && self.chat_layout, |d| {
                                d.pl(px(56.)).flex().justify_end()
                            })
                            .when(user && self.bot, |d| d.pr(px(16.)))
                            .child(
                                div()
                                    .relative()
                                    .min_w_0()
                                    .when(user && self.chat_layout, |d| d.max_w(px(576.)))
                                    .when(user && !self.chat_layout, |d| d.w_full())
                                    .when(!user, |d| d.w_full())
                                    .child(body),
                            ),
                    ),
            );
        let outer = div()
            .id(vorkui::SharedString::from(format!(
                "motion-{}-{}",
                key.0, key.1
            )))
            .w_full()
            .flex()
            .flex_col();
        let mut translate_y = 0.;
        let motion = self
            .motions
            .get(&key)
            .filter(|_| animate)
            .map(|m| m.value(self.frame_now));
        let mut opacity = motion.map_or(1., |(_, fade)| fade);
        if let Some((prompt, born)) = self.prompt_rise
            && message_start == prompt
        {
            let elapsed = self.frame_now.saturating_duration_since(born).as_secs_f32();
            let rise = vorkspace_ui::reveal::ease_move((elapsed / 0.56).min(1.));
            let fade = vorkspace_ui::reveal::ease_out((elapsed / 0.48).min(1.));
            translate_y =
                (f32::from(self.viewport.size.height) * 0.3 - TOP_INSET).max(0.) * (1. - rise);
            opacity *= fade;
        }
        if matches!(self.rows[ix].body, Body::Plain(_) | Body::Markdown(_))
            && let Some(born) = self.entrances.get(&message_start)
        {
            let t = vorkspace_ui::reveal::ease_move(
                (self
                    .frame_now
                    .saturating_duration_since(*born)
                    .as_secs_f32()
                    / 0.36)
                    .min(1.),
            );
            translate_y += 16. * (1. - t);
            opacity *= t;
        }
        // ListState positions the layout root itself. Translate its child so
        // the motion survives prepaint_as_root without affecting row height.
        let natural = natural.relative().top(px(translate_y));
        let body = if let Some((height, _)) = motion {
            Disclosure::new(natural, self.viewport.size.width, height).into_any_element()
        } else {
            natural.into_any_element()
        };
        outer
            .when(motion.is_some(), |d| d.overflow_hidden())
            .when(self.bot || user, |d| {
                d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.bot_hover(user, message_start, message_turn, key, *hovered, cx)
                }))
            })
            .opacity(opacity)
            .child(body)
            .into_any_element()
    }

    fn emoji_row(&self, text: &SharedString, message_start: usize) -> vorkui::AnyElement {
        // In a Bot's chat a few emoji stand alone: no bubble or actions.
        div()
            .relative()
            .text_size(px(60.))
            .line_height(px(60.))
            .child(text.trim().to_owned())
            .children(self.reaction_badge(message_start))
            .into_any_element()
    }

    pub(super) fn anchor_row(&self) -> Option<usize> {
        self.anchor_turn.and_then(|prompt| {
            self.messages
                .binary_search_by_key(&prompt, |m| m.start)
                .ok()
                .map(|message| self.message_display_start(message))
        })
    }
    // Only measure enough of the live turn to fill the viewport. Older history
    // stays virtualized, and a long reply needs no additional blank space.
    pub(super) fn footer_height(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Pixels {
        let mut remaining = 0.;
        if let Some(first) = self.anchor_row() {
            remaining = (f32::from(self.viewport.size.height) - TOP_INSET - BOTTOM_INSET).max(0.);
            for ix in first..self.rows.len() {
                if remaining <= 0. {
                    break;
                }
                remaining -= f32::from(self.measure_row_height(ix, window, cx));
            }
        }
        px(BOTTOM_INSET + remaining.max(0.))
    }
    pub(super) fn footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> vorkui::AnyElement {
        div()
            .h(self.footer_height(window, cx))
            .w_full()
            .into_any_element()
    }
}
