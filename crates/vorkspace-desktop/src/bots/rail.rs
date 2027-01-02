//! Bot rows and their shared drag targets. The containing window tracks the pointer.
use super::*;

/// Replies to Chief go to its chat. They should not light up every helper
/// in the sidebar. Keep unread human conversations and Habit reports visible.
pub(super) fn unread_replies(rows: &[vorkspace_core::transcript::Row], seen: usize) -> usize {
    if seen >= rows.len() {
        return 0;
    }
    let assigned = |row: &vorkspace_core::transcript::Row| {
        row.role == "bot-system"
            && (bot::peers::from_main(&row.text) || bot::tasks::for_main(&row.text))
    };
    let mut for_chief = rows[..seen]
        .iter()
        .rev()
        .find(|row| row.first && row.is_prompt())
        .is_some_and(assigned);
    let mut count = 0;
    for row in rows[seen..].iter().filter(|row| row.first) {
        if row.is_prompt() {
            for_chief = assigned(row);
        } else if row.role == "assistant"
            && !row.text.trim().is_empty()
            && (!for_chief || row.text.starts_with("**Habit report**\n\n"))
        {
            count += 1;
        }
    }
    count
}

#[derive(Default)]
pub(super) struct Rail {
    pub(super) bounds: HashMap<String, AnchorSlot>,
    drag: Option<(String, vorkui::Point<vorkui::Pixels>, Option<String>)>,
    skip_click: bool,
}

impl Rail {
    fn pointer(&mut self, position: vorkui::Point<vorkui::Pixels>) {
        if let Some((_, start, over)) = &mut self.drag
            && (position - *start).magnitude() > 5.
        {
            self.skip_click = true;
            *over = self.bounds.iter().find_map(|(id, slot)| {
                slot.get()
                    .filter(|b| b.contains(&position))
                    .map(|_| id.clone())
            });
        }
    }
}

impl Bots {
    pub(crate) fn dragging_rail(&self) -> bool {
        self.rail.drag.is_some()
    }
    pub(crate) fn move_rail_drag(
        &mut self,
        event: &vorkui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button == Some(MouseButton::Left) {
            self.rail.pointer(event.position);
        } else {
            self.finish_reorder(cx);
        }
    }
    pub(crate) fn finish_reorder(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _, Some(over))) = self.rail.drag.take()
            && self.roster.move_onto(&id, &over)
        {
            self.save(cx);
        }
    }

    pub(crate) fn rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let roster = &self.roster.bots;
        for bot in roster {
            if !self.rail.bounds.contains_key(&bot.id) {
                self.rail
                    .bounds
                    .insert(bot.id.clone(), AnchorSlot::default());
            }
        }
        let has = !roster.is_empty();
        let heading = section_label("Bots")
            .text_color(content(0.75))
            .when(has, |d| {
                d.child(
                    icon_button("new-bot", "New bot", "plus")
                        .debug_selector(|| "sidebar-bot-button".into())
                        .size(px(20.))
                        .relative()
                        .mr(px(-2.))
                        .on_click(cx.listener(move |this, _, w, cx| this.create(w, cx))),
                )
            });
        div()
            .px_2()
            .pb_3()
            .child(heading)
            .when(!has, |d| {
                d.child(
                    vorkspace_ui::theme::keyboard_reachable(div().id("new-bot-row"), true)
                        .debug_selector(|| "new-bot".into())
                        .role(Role::Button)
                        .aria_label("New bot")
                        .h(px(32.))
                        .px_2()
                        .rounded(px(radius::CONTROL))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(14.))
                        .text_color(content(0.75))
                        .relative()
                        .hover(|s| {
                            s.bg(vorkspace_ui::fluid::hover(0.08))
                                .text_color(content(1.))
                        })
                        .child(icon("plus", 16.))
                        .child("New bot")
                        .on_click(cx.listener(move |this, _, w, cx| this.create(w, cx))),
                )
            })
            .children(roster.iter().map(|bot| {
                let active = self.active.as_deref() == Some(&bot.id);
                let state = self.activity(&bot.id, cx);
                let unread = self
                    .chats
                    .get(&bot.id)
                    .filter(|_| !active)
                    .map(|v| {
                        let view = v.read(cx);
                        unread_replies(
                            view.bot_rows(cx),
                            bot.seen_rows.saturating_sub(view.bot_row_origin(cx)),
                        )
                    })
                    .unwrap_or(0);
                let label = if unread == 0 {
                    format!("{}, {state}", bot.label())
                } else {
                    format!(
                        "{}, {state}, {unread} new {}",
                        bot.label(),
                        if unread == 1 { "reply" } else { "replies" }
                    )
                };
                let id = bot.id.clone();
                let options = id.clone();
                let context = id.clone();
                let drag = id.clone();
                let slot = self.rail.bounds[&id].clone();
                div()
                    .id(SharedString::from(format!("bot-rail-{id}")))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-rail-{id}")
                    })
                    .group("bot-rail-row")
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_selected(active)
                    .h(px(32.))
                    .px_2()
                    .rounded(px(radius::CONTROL))
                    .relative()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(content(if active { 1. } else { 0.75 }))
                    .when(active, |d| d.bg(content(0.1)))
                    .hover(|s| {
                        s.bg(vorkspace_ui::fluid::hover(0.08))
                            .text_color(content(1.))
                    })
                    .child(avatar::bot_avatar(bot, state, 16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(unread > 0, |d| d.pr(px(24.)))
                            .group_hover("bot-rail-row", |s| s.pr(px(24.)))
                            .text_size(px(14.))
                            .font_weight(vorkui::FontWeight::MEDIUM)
                            .child(bot.label()),
                    )
                    .when(unread > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right_1()
                                .top(px(4.))
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .group_hover("bot-rail-row", |s| s.invisible())
                                .child(
                                    div()
                                        .debug_selector({
                                            let id = bot.id.clone();
                                            move || format!("bot-rail-unread-{id}")
                                        })
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(success()),
                                ),
                        )
                    })
                    .child(
                        div()
                            .absolute()
                            .right_1()
                            .top(px(4.))
                            .invisible()
                            .group_hover("bot-rail-row", |s| s.visible())
                            .child(
                                icon_button("bot-options", "Bot options", "more-horizontal")
                                    .debug_selector({
                                        let id = bot.id.clone();
                                        move || format!("bot-rail-options-{id}")
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        cx.stop_propagation();
                                        this.open_options(&options, None, w, cx);
                                    })),
                            ),
                    )
                    .child(slot.probe())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if std::mem::take(&mut this.rail.skip_click) {
                            return;
                        }
                        this.open(&id, w, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &vorkui::MouseDownEvent, w, cx| {
                            this.open_options(&context, Some(event.position), w, cx)
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &vorkui::MouseDownEvent, _, _| {
                            this.rail.skip_click = false;
                            this.rail.drag = Some((drag.clone(), event.position, None));
                        }),
                    )
            }))
            // The Bot view paints its options while open.
            .when(self.current().is_none(), |d| {
                d.children(self.options_surface(cx))
            })
            .into_any_element()
    }
}
