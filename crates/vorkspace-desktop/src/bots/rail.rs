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

/// How many running sessions a Bot lists before it only counts them.
const RUNNING_SHOWN: usize = 3;
const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);

/// A line under a Bot's name.
fn session_row(id: impl Into<vorkui::ElementId>, label: SharedString) -> vorkui::Div {
    crate::controls::button(id, label, true)
        .w_full()
        .min_w_0()
        .h(px(26.))
        // The mark sits under the Bot's face, and the title under its name.
        .pl(px(10.))
        .pr_2()
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .gap(px(10.))
        .text_size(px(12.))
        .text_color(content(0.6))
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.08))
                .text_color(content(1.))
        })
}

#[derive(Default)]
pub(super) struct Rail {
    /// Wakes the sidebar for the minutes beside running sessions, and only
    /// while there are some.
    clock: Option<vorkui::Task<()>>,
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

    /// How many of this Bot's sessions are at work.
    pub(crate) fn running_count(&self, bot: &str, cx: &App) -> usize {
        self.shared_roster.read(cx).running_sessions(bot).len()
    }

    fn running_rows(&self, bot: &Bot, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = vorkspace_core::time::now_ms();
        let running = self.shared_roster.read(cx).running_sessions(&bot.id);
        // One line more never hides behind a count of one.
        let shown = if running.len() > RUNNING_SHOWN + 1 {
            RUNNING_SHOWN
        } else {
            running.len()
        };
        let mut rows: Vec<_> = running[..shown]
            .iter()
            .map(|task| {
                let (session, needs_you) = (task.session, task.needs_you);
                let time = vorkspace_core::time::relative(task.started_at, now);
                let state = if needs_you { "needs you" } else { "working" };
                session_row(
                    ("bot-session", session as u64),
                    format!("{}, {state}", task.title).into(),
                )
                .debug_selector(move || format!("bot-session-{session}"))
                .child(div().size(px(12.)).flex_shrink_0().child(if needs_you {
                    icon("alert-circle", 12.)
                        .text_color(warning())
                        .into_any_element()
                } else {
                    vorkspace_ui::session_mark::ProgressDots.into_any_element()
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(task.title.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .text_color(content(0.45))
                        .child(time),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.show_task(&serde_json::json!({ "session": session }), cx)
                }))
                .into_any_element()
            })
            .collect();
        let more = running.len() - shown;
        if more > 0 {
            let id = bot.id.clone();
            rows.push(
                session_row(
                    SharedString::from(format!("bot-more-{id}")),
                    format!("{more} more running sessions, {}", bot.label()).into(),
                )
                .debug_selector({
                    let id = id.clone();
                    move || format!("bot-more-{id}")
                })
                .child(div().pl(px(22.)).child(format!("{more} more")))
                .on_click(cx.listener(move |this, _, w, cx| this.open(&id, w, cx)))
                .into_any_element(),
            );
        }
        rows
    }

    fn arm_rail_clock(&mut self, running: bool, cx: &mut Context<Self>) {
        if !running {
            self.rail.clock = None;
        } else if self.rail.clock.is_none() {
            self.rail.clock = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(MINUTE).await;
                let _ = this.update(cx, |this, cx| {
                    this.rail.clock = None;
                    cx.emit(RailTicked);
                });
            }));
        }
    }

    pub(crate) fn rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut running: HashMap<String, Vec<AnyElement>> = self
            .roster
            .bots
            .iter()
            .map(|bot| (bot.id.clone(), self.running_rows(bot, cx)))
            .filter(|(_, rows)| !rows.is_empty())
            .collect();
        self.arm_rail_clock(!running.is_empty(), cx);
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
                let sessions = running.remove(&id).unwrap_or_default();
                let row = div()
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
                    );
                div().child(row).children(sessions)
            }))
            // The Bot view paints its options while open.
            .when(self.current().is_none(), |d| {
                d.children(self.options_surface(cx))
            })
            .into_any_element()
    }
}
