//! The original project rail is independent of the project's session/file pane.
use super::*;
use vorkspace_ui::radius;

const COMPACT_WIDTH: f32 = 48.;

/// Every sidebar icon, open or collapsed, so toggling never changes one.
pub(super) fn rail_icon(
    glyph: &'static str,
    group: impl Into<SharedString>,
    selected: bool,
) -> vorkui::Svg {
    icon(glyph, 16.)
        .text_color(content(if selected { 1. } else { 0.75 }))
        .group_hover(group, |s| s.text_color(content(1.)))
}

fn compact_button(
    id: &'static str,
    label: &'static str,
    glyph: &'static str,
    selected: bool,
) -> vorkui::Div {
    crate::controls::icon_button(id, label, true)
        .debug_selector(move || id.into())
        .aria_selected(selected)
        .group(id)
        .size(px(32.))
        .relative()
        .when(selected, |d| d.bg(content(0.1)))
        .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
        .child(rail_icon(glyph, id, selected))
}

impl Shell {
    pub(super) fn classic_rail_width(&self) -> f32 {
        if self.workspace.project_rail_open || self.pages.settings.is_some() {
            self.workspace
                .project_rail_width
                .max(self.open_rail_floor())
        } else if self.workspace.preferences.collapsed_project_rail == "hidden" {
            0.
        } else {
            COMPACT_WIDTH
        }
    }

    /// The open rail holds all of navigation. At low zoom the native traffic
    /// lights take more logical width than the saved rail, and an overhang
    /// would push the page below a second title row.
    pub(super) fn open_rail_floor(&self) -> f32 {
        let lights = traffic_light_inset(
            self.workspace.preferences.interface_scale(),
            self.window.fullscreen,
        );
        // Each button rounds to whole device pixels: at most half a pixel more
        // at 1x (`navigation_button_size`).
        (lights + 3. * 24.5 + 6.).ceil().clamp(
            crate::workspace::PROJECT_RAIL_MIN,
            crate::workspace::PROJECT_RAIL_MAX,
        )
    }

    /// Navigation always overhangs the icon rail, under a rule across the pane
    /// or a left sidebar. The divider turns into that rule rather than
    /// meeting it at a right angle.
    pub(super) fn rail_meets_title_rule(&self) -> bool {
        !self.workspace.project_rail_open
            && self.pages.settings.is_none()
            && self.classic_rail_width() > 0.
    }

    pub(super) fn toggle_project_rail(&mut self, cx: &mut Context<Self>) {
        self.workspace.project_rail_open = !self.workspace.project_rail_open;
        self.rail.drag = None;
        self.close_menu(cx);
        self.publish_layout(cx);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn toggle_rail_for_test(&mut self, cx: &mut Context<Self>) {
        self.toggle_project_rail(cx);
    }

    pub(super) fn classic_project_rail(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.classic_rail_width();
        if width <= 0. {
            return div()
                .id("classic-project-rail")
                .debug_selector(|| "classic-project-rail".into())
                .w_0()
                .into_any_element();
        }
        let mut rail = div()
            .id("classic-project-rail")
            .debug_selector(|| "classic-project-rail".into())
            .role(Role::Navigation)
            .aria_label("Workspace")
            .relative()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child({
                // Around its neighbour's rounded corners (the pane, or a left
                // sidebar). Beside the icon rail, navigation overhangs the
                // pane, so it turns into the title bar's rule instead.
                let cap_top = if self.workspace.project_rail_open || self.pages.settings.is_some() {
                    Some(0.)
                } else {
                    self.rail_meets_title_rule().then_some(TITLE_BAR_HEIGHT)
                };
                crate::panel_kit::rail_divider(cap_top)
            })
            .child(div().h(px(TITLE_BAR_HEIGHT)).flex_shrink_0());

        if let Some(settings) = &self.pages.settings {
            let section = settings.read(cx).section;
            let select = cx.weak_entity();
            let back = select.clone();
            let waiting = self.pending_home_count();
            let actions = div()
                .flex()
                .flex_col()
                .gap_1()
                .when(waiting > 0, |d| {
                    d.child(
                        Self::footer_button("settings-inbox", "Needs you", "home", false)
                            .aria_label(format!("Open Home, {waiting} waiting"))
                            .child(vorkspace_ui::fluid::badge(waiting.to_string(), warning()))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.show_home(window, cx)),
                            ),
                    )
                })
                .child(self.analytics_button(cx));
            let short = window.viewport_size().height < px(520.);
            return rail
                // A short window needs the room for its buttons.
                .when(!short, |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px_4()
                            .pt_3()
                            .pb_2()
                            .child(self.rail_logo(cx)),
                    )
                })
                .child(crate::settings::nav(
                    section,
                    short,
                    move |section, _, cx| {
                        let _ = select.update(cx, |this, cx| this.select_settings(section, cx));
                    },
                    move |window, cx| {
                        let _ = back.update(cx, |this, cx| this.close_settings(window, cx));
                    },
                    actions,
                ))
                .into_any_element();
        }

        if !self.workspace.project_rail_open {
            return self.compact_project_rail(rail, cx);
        }
        let bots = self
            .bots
            .clone()
            .map(|bots| bots.update(cx, |bots, cx| div().child(bots.rail(cx)).into_any_element()));
        let tasks = self.rail_sessions_entry(cx);
        rail = rail
            .child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .child(self.rail_logo(cx)),
            )
            .child(
                div()
                    .id("classic-project-rail-scroll")
                    .debug_selector(|| "classic-project-rail-scroll".into())
                    .flex_1()
                    .min_h(px(44.))
                    .overflow_y_scroll()
                    .child(self.rail_navigation(cx))
                    .child(tasks)
                    .children(bots),
            )
            .when(
                self.notification_state.installed.read(cx).is_visible(),
                |d| {
                    d.child(
                        div()
                            .id("rail-update")
                            .min_h_0()
                            .mx_2()
                            .mb_2()
                            .overflow_y_scroll()
                            .child(self.notification_state.installed.clone()),
                    )
                },
            )
            .child(self.classic_rail_footer(cx))
            .child(
                div()
                    .id("classic-project-rail-resize")
                    .debug_selector(|| "classic-project-rail-resize".into())
                    .absolute()
                    .right(px(-2.))
                    .top(px(TITLE_BAR_HEIGHT))
                    .bottom_0()
                    .w(px(4.))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            this.rail.drag = Some((event.position.x, this.classic_rail_width()));
                            cx.stop_propagation();
                        }),
                    ),
            );
        rail.into_any_element()
    }

    fn rail_navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        let waiting = self.pending_home_count();
        let home = self.showing_home();
        let row = |id: &'static str, label: &'static str, glyph: &'static str, selected: bool| {
            crate::controls::button(id, label, true)
                .aria_selected(selected)
                .group(id)
                .w_full()
                .h(px(32.))
                .px_2()
                .rounded(px(radius::CONTROL))
                .relative()
                .when(selected, |d| d.bg(content(0.1)))
                .text_color(content(if selected { 1. } else { 0.75 }))
                .font_weight(FontWeight::MEDIUM)
                .hover(|s| {
                    s.bg(vorkspace_ui::fluid::hover(0.08))
                        .text_color(content(1.))
                })
                .focus(|s| s.bg(content(0.1)).text_color(content(1.)))
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(14.))
                .child(rail_icon(glyph, id, selected))
                .child(div().flex_1().min_w_0().child(label))
        };
        div()
            .w_full()
            .px_2()
            .pt_1()
            .child(
                row("rail-home", "Home", "home", home)
                    .debug_selector(|| "rail-home".into())
                    .when(waiting > 0, |d| {
                        d.aria_label(format!("Home, {waiting} waiting")).child(
                            vorkspace_ui::fluid::badge(waiting.to_string(), warning())
                                .debug_selector(move || format!("rail-home-pending-{waiting}")),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.show_home(window, cx))),
            )
            .child(
                row(
                    "rail-board",
                    "Tasks",
                    "list-todo",
                    self.on_work_page(crate::workspace::AppPane::Board),
                )
                .debug_selector(|| "rail-board".into())
                .on_click(cx.listener(|this, _, window, cx| this.show_board(None, window, cx))),
            )
            .into_any()
    }

    fn footer_button(
        id: &'static str,
        label: &'static str,
        glyph: &'static str,
        selected: bool,
    ) -> vorkui::Div {
        crate::controls::button(id, label, true)
            .group(id)
            .aria_selected(selected)
            .debug_selector(move || id.into())
            .w_full()
            .min_w_0()
            .h(px(32.))
            .px_2()
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .gap_2()
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(if selected { 1. } else { 0.75 }))
            .when(selected, |d| d.bg(content(0.1)))
            .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
            .focus(|s| s.bg(content(0.1)).text_color(content(1.)))
            .child(rail_icon(glyph, id, selected))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }

    fn analytics_button(&self, cx: &mut Context<Self>) -> vorkui::Div {
        let selected = self.showing_analytics();
        Self::footer_button("rail-analytics", "Analytics", "chart-bar", selected).on_click(
            cx.listener(|this, _, window, cx| {
                this.show_analytics(analytics::Page::Usage, window, cx)
            }),
        )
    }

    fn classic_rail_footer(&self, cx: &mut Context<Self>) -> vorkui::Div {
        div()
            .flex_shrink_0()
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.analytics_button(cx))
            .child(
                Self::footer_button("classic-rail-settings", "Settings", "settings", false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(crate::settings::Section::General, window, cx)
                    })),
            )
    }

    fn compact_project_rail(&mut self, rail: vorkui::Div, cx: &mut Context<Self>) -> AnyElement {
        // Match Bot order in the expanded rail.
        let pinned_bots: Vec<_> = {
            self.bots
                .as_ref()
                .map(|manager| {
                    let manager = manager.read(cx);
                    let roster = &manager.roster;
                    std::iter::once(None)
                        .chain(roster.teams.iter().map(|team| Some(team.id.as_str())))
                        .enumerate()
                        .flat_map(|(index, team)| {
                            (0..)
                                .zip(roster.members(team))
                                .map(move |(place, bot)| (index > 0 && place == 0, bot))
                        })
                        .map(|(starts_team, bot)| {
                            let id = bot.id.clone();
                            let selected = manager.active.as_ref() == Some(&id);
                            let selector = format!("classic-compact-bot-{id}");
                            let state = manager.activity(&id, cx);
                            let running = manager.running_count(&id, cx);
                            let manager = self.bots.clone().unwrap();
                            div()
                                .id(SharedString::from(selector.clone()))
                                .debug_selector(move || selector.clone())
                                .role(Role::Button)
                                .aria_label(format!("Bot {}, {state}", bot.label()))
                                // A thin line between teams, in the gap above.
                                .when(starts_team, |d| {
                                    d.mt(px(13.)).child(
                                        div()
                                            .absolute()
                                            .top(px(-7.))
                                            .left(px(4.))
                                            .h_px()
                                            .w(px(24.))
                                            .bg(content(0.08)),
                                    )
                                })
                                .aria_selected(selected)
                                .focusable()
                                .tab_stop(true)
                                .size(px(32.))
                                .rounded(px(radius::CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |d| d.bg(content(0.1)))
                                .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
                                .relative()
                                .child(crate::avatar::bot_avatar(bot, state, 16.))
                                // The open sidebar lists them by name.
                                .when(running > 0, |d| {
                                    d.child(
                                        div()
                                            .debug_selector(|| "rail-bot-running".into())
                                            .absolute()
                                            .right(px(3.))
                                            .top(px(3.))
                                            .size(px(5.))
                                            .rounded_full()
                                            .bg(self::working()),
                                    )
                                })
                                .on_click(move |_, window, cx| {
                                    manager.update(cx, |manager, cx| manager.open(&id, window, cx));
                                })
                                .into_any_element()
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        // The Sessions button marks finished replies or work in progress
        // across all projects.
        let activity = self.sidebar_activity(cx);
        // The logo and the first rows stay where the open sidebar has them.
        rail.child(
            div()
                .flex_shrink_0()
                .pl_4()
                .pt_3()
                .pb_2()
                .child(self.rail_logo(cx)),
        )
        .child(
            div()
                .id("classic-compact-actions")
                .flex_1()
                .min_h(px(44.))
                .overflow_y_scroll()
                .px_2()
                .pt_1()
                .pb_1p5()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    compact_button("rail-home", "Home", "home", self.showing_home())
                        .when(self.pending_home_count() > 0, |d| {
                            d.aria_label(format!("Home, {} waiting", self.pending_home_count()))
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(3.))
                                        .right(px(3.))
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(warning()),
                                )
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.show_home(window, cx))),
                )
                .child(
                    compact_button(
                        "rail-board",
                        "Tasks",
                        "list-todo",
                        self.on_work_page(crate::workspace::AppPane::Board),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.show_board(None, window, cx))),
                )
                // Sessions, then Bots, in the expanded rail's order.
                .child(
                    compact_button(
                        "rail-tasks",
                        "Sessions",
                        "message-multiple",
                        self.sessions_selected(cx),
                    )
                    .aria_label(activity.label())
                    .when(activity.unread > 0 || activity.working > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(3.))
                                .top(px(3.))
                                .size(px(5.))
                                .rounded_full()
                                .bg(if activity.working > 0 {
                                    self::working()
                                } else {
                                    activity.result.expect("unread session").color()
                                }),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.show_sessions(window, cx))),
                )
                .when(!pinned_bots.is_empty(), |d| {
                    d.child(div().h_px().w(px(24.)).my(px(6.)).bg(content(0.08)))
                        .children(pinned_bots)
                }),
        )
        .children(self.live_agents_preview(cx))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .gap_1()
                .py_2()
                .child(
                    compact_button(
                        "rail-analytics",
                        "Analytics",
                        "chart-bar",
                        self.showing_analytics(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.show_analytics(analytics::Page::Usage, window, cx)
                    })),
                )
                .child(
                    compact_button("classic-rail-settings", "Settings", "settings", false)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(crate::settings::Section::General, window, cx)
                        })),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
#[path = "compact_footer_tests.rs"]
mod compact_footer_tests;
