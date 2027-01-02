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

    /// What a folded team still says: whether it needs you, and how much runs.
    fn team_summary(&self, team: Option<&str>, cx: &App) -> (usize, bool) {
        let shared = self.shared_roster.read(cx);
        let (mut running, mut needs_you) = (0, false);
        for bot in self.roster.members(team) {
            let sessions = shared.running_sessions(&bot.id);
            running += sessions.len();
            needs_you |= sessions.iter().any(|session| session.needs_you)
                || self.activity(&bot.id, cx) == "needs-you";
        }
        (running, needs_you)
    }

    fn team_heading(&self, team: Option<&str>, folded: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = team.map(str::to_owned);
        let key = teams::key(team);
        let name = self.roster.team_label(team).to_owned();
        let (running, needs_you) = if folded {
            self.team_summary(team, cx)
        } else {
            (0, false)
        };
        let mut state = vec![if folded { "folded" } else { "open" }.to_owned()];
        if needs_you {
            state.push("needs you".into());
        }
        if running > 0 {
            state.push(format!("{running} running"));
        }
        let slot = self.rail.bounds[&format!("team:{key}")].clone();
        let (fold, context, options, add) = (id.clone(), id.clone(), id.clone(), id);
        div()
            .group("team-heading")
            .relative()
            .h(px(28.))
            .pl_2()
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(2.))
            .text_size(px(12.))
            .font_weight(vorkui::FontWeight::MEDIUM)
            .text_color(content(0.75))
            .child(slot.probe())
            .child(
                crate::controls::button(
                    SharedString::from(format!("team-{key}")),
                    format!("{name}, {}", state.join(", ")),
                    true,
                )
                .debug_selector({
                    let key = key.clone();
                    move || format!("team-{key}")
                })
                .aria_expanded(!folded)
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap_1()
                .hover(|s| s.text_color(content(1.)))
                .child(div().min_w_0().truncate().child(name))
                .child(
                    icon(
                        if folded {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        10.,
                    )
                    .when(!folded, |d| {
                        d.invisible().group_hover("team-heading", |s| s.visible())
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_team(fold.as_deref(), cx))),
            )
            .when(needs_you, |d| {
                d.child(
                    div()
                        .debug_selector({
                            let key = key.clone();
                            move || format!("team-needs-you-{key}")
                        })
                        .child(icon("alert-circle", 12.).text_color(warning())),
                )
            })
            .when(running > 0, |d| {
                d.child(
                    div()
                        .debug_selector({
                            let key = key.clone();
                            move || format!("team-running-{key}-{running}")
                        })
                        .px_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(11.))
                        .text_color(content(0.55))
                        .child(div().size(px(5.)).rounded_full().bg(working()))
                        .child(running.to_string()),
                )
            })
            .child(
                icon_button("team-options", "Team options", "more-horizontal")
                    .debug_selector({
                        let key = key.clone();
                        move || format!("team-options-{key}")
                    })
                    .size(px(20.))
                    .invisible()
                    .group_hover("team-heading", |s| s.visible())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_team_options(options.as_deref(), None, w, cx)
                    })),
            )
            .child(
                icon_button("new-bot", "New bot", "plus")
                    .debug_selector(move || format!("team-new-bot-{key}"))
                    .size(px(20.))
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.create_in(add.clone(), w, cx)),
                    ),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &vorkui::MouseDownEvent, w, cx| {
                    this.open_team_options(context.as_deref(), Some(event.position), w, cx)
                }),
            )
            .into_any_element()
    }

    /// A quiet row at the end of the list.
    fn rail_action(id: &'static str, label: &'static str) -> vorkui::Div {
        vorkspace_ui::theme::keyboard_reachable(div().id(id), true)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(label)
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
            .child(label)
    }

    pub(crate) fn rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let teams: Vec<Option<String>> = std::iter::once(None)
            .chain(self.roster.teams.iter().map(|team| Some(team.id.clone())))
            .collect();
        let several = teams.len() > 1;
        for slot in self.roster.bots.iter().map(|bot| bot.id.clone()).chain(
            teams
                .iter()
                .map(|team| format!("team:{}", teams::key(team.as_deref()))),
        ) {
            self.rail.bounds.entry(slot).or_default();
        }
        let has = !self.roster.bots.is_empty();
        let mut list = div().px_2().pb_3();
        let mut running = false;
        for (index, team) in teams.iter().enumerate() {
            let team = team.as_deref();
            let folded = several && self.folded.contains(&teams::key(team));
            let mut group = div().when(index > 0, |d| d.pt_3());
            group = if several {
                group.child(self.team_heading(team, folded, cx))
            } else {
                group.child(
                    section_label("Bots")
                        .text_color(content(0.75))
                        .when(has, |d| {
                            d.child(
                                icon_button("new-bot", "New bot", "plus")
                                    .debug_selector(|| "sidebar-bot-button".into())
                                    .size(px(20.))
                                    .relative()
                                    .mr(px(-2.))
                                    .on_click(
                                        cx.listener(move |this, _, w, cx| this.create(w, cx)),
                                    ),
                            )
                        }),
                )
            };
            if !folded {
                for bot in self.roster.members(team) {
                    let sessions = self.running_rows(bot, cx);
                    running |= !sessions.is_empty();
                    group = group.child(self.bot_row(bot, sessions, cx));
                }
            }
            list = list.child(group);
        }
        self.arm_rail_clock(running, cx);
        list.child(if has {
            Self::rail_action("new-team", "New team")
                .mt_2()
                .text_color(content(0.55))
                .on_click(cx.listener(|this, _, w, cx| this.new_team(w, cx)))
        } else {
            Self::rail_action("new-bot-row", "New bot")
                .debug_selector(|| "new-bot".into())
                .on_click(cx.listener(|this, _, w, cx| this.create(w, cx)))
        })
        // The Bot view paints its options while open.
        .when(self.current().is_none(), |d| {
            d.children(self.options_surface(cx))
        })
        .into_any_element()
    }

    fn bot_row(&self, bot: &Bot, sessions: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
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
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
        div().child(row).children(sessions).into_any_element()
    }
}
