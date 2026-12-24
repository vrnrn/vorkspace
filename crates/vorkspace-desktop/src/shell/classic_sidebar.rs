//! Project controls and the folder browser.
use super::*;
use vorkspace_ui::radius;

impl Shell {
    pub(super) fn sync_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = window.is_visible()
            && self.workspace.sidebar_visible
            && self.pages.settings.is_none()
            && !self.workspace.project.is_empty();
        if visible && self.explorer.is_none() {
            let explorer = cx.new_entity(Explorer::new);
            self.observations.push(cx.subscribe(
                &explorer,
                |this, _, event: &crate::file_tools::explorer::FileActionError, cx| {
                    this.notification_state
                        .file_error
                        .update(cx, |notice, cx| notice.set_message(event.0.clone(), cx));
                    cx.notify();
                },
            ));
            self.observations.push(cx.subscribe_in(
                &explorer,
                window,
                |this, _, event: &crate::file_tools::explorer::OpenFile, window, cx| {
                    this.open_file(
                        crate::file_tools::file_pane::FileTab {
                            cwd: this.workspace.project.clone(),
                            path: event.0.clone(),
                        },
                        window,
                        cx,
                    );
                },
            ));
            self.observations.push(cx.subscribe_in(
                &explorer,
                window,
                |this, _, event: &crate::file_tools::explorer::OpenSearchMatch, window, cx| {
                    let opened = this.open_file_tab(
                        crate::file_tools::file_pane::FileTab {
                            cwd: event.cwd.clone(),
                            path: event.matched.path.clone(),
                        },
                        event.pin,
                        window,
                        cx,
                    );
                    if let Some(pane) = opened {
                        pane.update(cx, |pane, cx| {
                            pane.navigate_file(
                                event.matched.line as usize,
                                event.matched.column as usize,
                                cx,
                            )
                        });
                    }
                },
            ));

            self.explorer = Some(explorer);
            self.sidebar_frame.update(cx, |_, cx| cx.notify());
        }
        if let Some(explorer) = &self.explorer {
            explorer.update(cx, |explorer, cx| {
                explorer.show(
                    &self.workspace.project,
                    visible,
                    self.window.active,
                    self.workspace.preferences.show_excluded_files,
                    cx,
                )
            });
        }
    }

    pub(super) fn show_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_app_search(cx);
        if let Some(bots) = &self.bots {
            bots.update(cx, |bots, cx| bots.close(cx));
        }
        self.set_sidebar_visible(true);
        self.sync_explorer(window, cx);
        if let Some(explorer) = &self.explorer {
            window.focus(&explorer.focus_handle(cx), cx);
        }
        self.invalidate_chrome(cx);
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn classic_workspace_header(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("classic-workspace-header")
            .debug_selector(|| "classic-workspace-header".into())
            .h(px(TITLE_BAR_HEIGHT))
            .flex_shrink_0()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(crate::panel_kit::stroke())
            .child(
                div()
                    .id("classic-workspace-project")
                    .debug_selector(|| "sidebar-project-button".into())
                    .role(Role::Button)
                    .aria_label("Switch project")
                    .map(vorkspace_ui::theme::tab_reachable)
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(radius::CONTROL))
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(self.workspace.project.is_empty(), |d| {
                                d.text_color(content(0.5)).font_weight(FontWeight::NORMAL)
                            })
                            .child(if self.workspace.project.is_empty() {
                                "No project".into()
                            } else {
                                self.project_label(&self.workspace.project)
                            }),
                    )
                    .child(icon("chevron-down", 12.).text_color(content(0.45)))
                    .child(self.sidebar.project_anchor.probe())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_menu(
                            MenuTarget::Header,
                            Anchor::Slot(this.sidebar.project_anchor.clone()),
                            window,
                            cx,
                        );
                    })),
            )
            .when(!self.workspace.project.is_empty(), |d| {
                d.child(
                    icon_button(
                        "sidebar-project-actions",
                        "Project actions",
                        "more-horizontal",
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_menu(
                            MenuTarget::Project(this.workspace.project.clone()),
                            Anchor::Slot(this.sidebar.project_anchor.clone()),
                            window,
                            cx,
                        );
                    })),
                )
            })
            .into_any()
    }

    pub(super) fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div()
            .id("classic-workspace-sidebar")
            .debug_selector(|| "sidebar-content".into())
            .w_full()
            .h_full()
            .flex()
            .flex_col();
        if self.workspace.project.is_empty() {
            body = body.child(
                crate::controls::page::empty(
                    icon("folder-open", 20.),
                    "No project open",
                    "Open a project to browse its files.",
                )
                .child(
                    crate::controls::page::secondary(
                        "sidebar-open-project",
                        "Open project",
                        false,
                        false,
                    )
                    .debug_selector(|| "sidebar-open-project".into())
                    .mt(px(12.))
                    .child("Open project…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.workspace.projects.is_empty() {
                            this.open_project(cx);
                        } else {
                            this.open_menu(
                                MenuTarget::Header,
                                Anchor::Slot(this.sidebar.project_anchor.clone()),
                                window,
                                cx,
                            );
                        }
                    })),
                ),
            );
        } else if let Some(explorer) = &self.explorer {
            body = body.child(
                explorer
                    .clone()
                    .cached(StyleRefinement::default().flex_1().min_h_0().w_full()),
            );
        }
        body.into_any()
    }
}
