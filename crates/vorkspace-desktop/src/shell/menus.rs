//! The shell's popover menus: what they offer and what each item does.
use super::*;

impl Shell {
    pub(super) fn menu_open(&self, target: &MenuTarget) -> bool {
        self.menu
            .as_ref()
            .is_some_and(|open| open.target == *target)
    }
    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.clear_context_selection();
            self.invalidate_chrome(cx);
            cx.notify();
        }
    }
    pub(crate) fn open_menu(
        &mut self,
        target: MenuTarget,
        anchor: Anchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Close the previous menu first, so the new one remembers the focus
        // that was there before either opened.
        self.menu = None;
        let mut events = Vec::new();
        let (label, items, width, style) = self.menu_items(&target, &mut events, window, cx);
        let menu = cx.new_entity(|cx| {
            Menu::new(label, items, window, cx)
                .width(width)
                .style(style)
        });
        events.push(
            cx.subscribe_in(&menu, window, |this, _, event: &MenuEvent, window, cx| {
                if let MenuEvent::Picked(id, row) = event
                    && let Some(open) = &this.menu
                    && open.target == MenuTarget::SessionFilter
                {
                    let menu = open.menu.clone();
                    this.run_menu(MenuTarget::SessionFilter, id, *row, window, cx);
                    let items = this.filter_menu_items(cx);
                    menu.update(cx, |menu, cx| menu.replace_items(items, cx));
                    return;
                }
                let Some(open) = this.menu.take() else {
                    return;
                };
                if let MenuEvent::Picked(id, row) = event {
                    this.run_menu(open.target, id, *row, window, cx);
                }
                this.clear_context_selection();
                this.invalidate_chrome(cx);
                cx.notify();
            }),
        );
        self.menu = Some(ShellMenu {
            target,
            anchor,
            menu,
            _events: events,
        });
        self.invalidate_chrome(cx);
        cx.notify();
    }
    pub(super) fn menu_items(
        &self,
        target: &MenuTarget,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (SharedString, Vec<MenuItem>, f32, MenuStyle) {
        let title = |id: &i64| {
            self.session_summary(*id, cx)
                .map(|_| self.session_metadata(*id, cx).display_title())
                .unwrap_or_default()
        };
        match target {
            MenuTarget::Tabs(tabs) => {
                let selected = self.workspace.active_tab();
                let mut items: Vec<MenuItem> = tabs
                    .iter()
                    .enumerate()
                    .map(|(ix, tab)| {
                        let title: SharedString = self.tab_copy(*tab, cx).headline.into();
                        MenuAction::new(format!("tab:{ix}"), title)
                            .checked(selected.as_ref() == Some(tab))
                            .into()
                    })
                    .collect();
                items.push(MenuItem::Separator);
                items.push(MenuAction::new("new", "New session").icon("plus").into());
                ("Open tabs".into(), items, 300., MenuStyle::Switcher)
            }
            MenuTarget::Tab(id) => {
                let tab = *id;
                let label = self.tab_copy(*id, cx).headline;
                let tabs = self.visible_tabs(cx);
                let ix = tabs.iter().position(|entry| *entry == tab).unwrap_or(0);
                let count = tabs.len();
                let closable = self.tab_can_close(*id, cx);
                let mut items = vec![
                    MenuAction::new("close", "Close Tab")
                        .shortcut(format!("{MOD}W"))
                        .disabled(!closable)
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("others", "Close Other Tabs")
                        .disabled(count < 2)
                        .into(),
                    MenuAction::new("right", "Close Tabs to the Right")
                        .disabled(ix + 1 >= count)
                        .into(),
                    MenuAction::new("left", "Close Tabs to the Left")
                        .disabled(ix == 0)
                        .into(),
                    MenuAction::new("all", "Close All Tabs")
                        .shortcut("⌘⌥W")
                        .disabled(count < 2 && !closable)
                        .into(),
                ];
                // Closing a tab keeps its session; archive also hides it from
                // the active history while preserving everything on disk.
                if self.has_session(tab, cx) && self.session_metadata(tab, cx).summary.has_messages
                {
                    items.extend([
                        MenuItem::Separator,
                        MenuAction::new(
                            "archive",
                            if self.session_metadata(tab, cx).summary.archived {
                                "Unarchive"
                            } else {
                                "Archive"
                            },
                        )
                        .into(),
                        MenuAction::new("delete", "Delete").danger().into(),
                    ]);
                }
                (
                    format!("Tab actions for {label}").into(),
                    items,
                    244.,
                    MenuStyle::Explorer,
                )
            }
            MenuTarget::Session(id) => (
                format!("Session actions for {}", title(id)).into(),
                self.session_menu_items(*id, cx),
                228.,
                MenuStyle::Explorer,
            ),
            MenuTarget::SessionFilter => (
                "Filter sessions".into(),
                self.filter_menu_items(cx),
                228.,
                MenuStyle::Filter,
            ),
            MenuTarget::Header => {
                let picker = cx.new_entity(|cx| {
                    ProjectPicker::new(&self.workspace.projects, &self.workspace.project, cx)
                });
                events.push(cx.subscribe_in(
                    &picker,
                    window,
                    |this, _, picked: &ProjectPicked, window, cx| {
                        this.close_menu(cx);
                        match picked {
                            ProjectPicked::Project(path) => {
                                this.open_project_from_user(path.clone(), window, cx)
                            }
                            ProjectPicked::New => this.open_project(cx),
                        }
                        this.focus_active(window, cx);
                        this.invalidate_chrome(cx);
                        cx.notify();
                    },
                ));
                let focus = picker.read(cx).search_focus(cx);
                let mut items = vec![MenuItem::Custom(picker.into(), focus)];
                if !self.workspace.project.is_empty() {
                    items.push(MenuItem::Separator);
                    items.push(
                        MenuAction::new("project-settings", "Project actions…")
                            .icon("more-horizontal")
                            .into(),
                    );
                }
                ("Switch project".into(), items, 286., MenuStyle::Switcher)
            }
            MenuTarget::Project(path) => {
                let items = vec![
                    MenuAction::new("project-settings", "Project settings…")
                        .icon("settings")
                        .into(),
                    MenuItem::Separator,
                    MenuAction::new("reveal", REVEAL_LABEL)
                        .icon("folder-open")
                        .into(),
                    MenuItem::Separator,
                    self.project_notification_menu(path).into(),
                    MenuItem::Separator,
                    MenuAction::new("archive", "Archive").icon("archive").into(),
                    MenuAction::new("delete", "Delete")
                        .icon("trash")
                        .danger()
                        .into(),
                ];
                (
                    format!("Project actions for {}", project_name(path)).into(),
                    items,
                    260.,
                    MenuStyle::Group,
                )
            }
        }
    }
    pub(super) fn run_menu(
        &mut self,
        target: MenuTarget,
        action: &str,
        row: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == "archive"
            && let MenuTarget::Tab(id) = target
        {
            self.toggle_archive(id, cx);
            return;
        }
        if action == "delete"
            && let MenuTarget::Tab(id) = target
        {
            self.request_delete_sessions(vec![id], window, cx);
            return;
        }
        match target {
            MenuTarget::SessionFilter => self.change_session_filter(action, cx),
            MenuTarget::Tab(id) => self.run_title_tab_menu(id, action, window, cx),
            MenuTarget::Tabs(tabs) => {
                if action == "new" {
                    self.create(self.default_kind(), cx);
                } else if let Some(tab) = action
                    .strip_prefix("tab:")
                    .and_then(|ix| ix.parse::<usize>().ok())
                    .and_then(|ix| tabs.get(ix))
                    .filter(|tab| self.visible_tabs(cx).contains(tab))
                {
                    self.open_title_tab(tab, window, cx);
                }
            }
            MenuTarget::Session(id) => self.run_session_menu(id, action, window, cx),
            MenuTarget::Header => {
                if action == "project-settings" {
                    let at = row
                        .map_or_else(Point::default, |r| Point::new(r.right(), r.top() - px(8.)));
                    let target = MenuTarget::Project(self.workspace.project.clone());
                    self.open_menu(target, Anchor::Point(at), window, cx);
                }
            }
            MenuTarget::Project(path) => {
                if action == "archive" {
                    self.archive_project(&path, window, cx);
                } else if action == "delete" {
                    self.confirm_delete_project(path, window, cx);
                } else if action == "reveal" {
                    cx.reveal_path(std::path::Path::new(&path));
                } else if action == "project-settings" {
                    self.open_project_settings(path, window, cx);
                } else if action.starts_with("mute:") {
                    self.run_project_notification_menu(&path, action, window, cx);
                }
            }
        }
    }
    // Archive only after the workspace has been durably saved. Existing tabs and
    // processes remain owned by their current lifecycle and are never closed here.
    pub(super) fn commit_project_archive(&mut self, next: Workspace, cx: &mut Context<Self>) {
        if let Err(error) = self.save_window_state(Some(next), cx) {
            self.error = Some(format!("Could not save project archive: {error}"));
        } else {
            self.invalidate_chrome(cx);
        }
        cx.notify();
    }
}
