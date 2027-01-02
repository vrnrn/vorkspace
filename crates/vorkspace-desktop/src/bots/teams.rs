//! The sidebar's teams, and the window that adds or changes one.
use super::*;
use crate::pickers::{ModelList, ModelPicked};
use crate::{
    controls::{primary_button, secondary_button},
    input::Input,
    popover::MenuAction,
};
use vorkspace_core::{
    bot::{TeamDefaults, teams::NAME_CHARS},
    store::{NewTeam, TeamEdit},
};
use vorkui::FocusHandle;

/// The first team's key wherever a team needs one. Others use their ID.
pub(super) fn key(team: Option<&str>) -> String {
    team.unwrap_or_default().to_owned()
}

#[derive(Clone, PartialEq)]
enum Target {
    New,
    /// `None` is the first team.
    Edit(Option<String>),
}

pub(crate) struct TeamWindow {
    owner: WeakEntity<Bots>,
    target: Target,
    name: Entity<Input>,
    lead: Entity<Input>,
    /// What the window opened with, so only changes are saved.
    saved: Vec<String>,
    folders: Vec<String>,
    defaults: TeamDefaults,
    /// The limit shared by every team, which caps this team's own.
    overall: usize,
    picker: Option<(Entity<Menu>, AnchorSlot, Vec<Subscription>)>,
    model_slot: AnchorSlot,
    limit_slot: AnchorSlot,
    error: Option<String>,
    saving: bool,
    previous_focus: Option<FocusHandle>,
    _events: Vec<Subscription>,
}

fn label(text: &'static str, detail: &'static str) -> vorkui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .pb(px(6.))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(vorkui::FontWeight::MEDIUM)
                .text_color(content(0.9))
                .child(text),
        )
        .child(
            div()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.55))
                .child(detail),
        )
}

fn boxed(input: &Entity<Input>) -> vorkui::Div {
    div()
        .h(px(34.))
        .px_2p5()
        .flex()
        .items_center()
        .rounded(px(vorkspace_ui::radius::CONTROL))
        .border_1()
        .border_color(content(0.1))
        .bg(content(0.03))
        .child(div().flex_1().min_w_0().child(input.clone()))
}

impl TeamWindow {
    fn new(
        owner: &Entity<Bots>,
        target: Target,
        (name, folders, defaults): (String, Vec<String>, TeamDefaults),
        overall: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |label: &str, hint: &str, text: String, cx: &mut Context<Self>| {
            let field = cx.new_entity(|cx| {
                let mut field = Input::field(label, hint, content(0.35), cx);
                field.set_font_size(13.);
                field.set_max_chars(NAME_CHARS);
                field.set_text(text, cx);
                field
            });
            let changed = cx.subscribe(&field, |_, _, _: &input::Changed, cx| cx.notify());
            let submitted = cx.subscribe_in(
                &field,
                window,
                |this: &mut Self, _, _: &input::Submitted, window, cx| this.save(window, cx),
            );
            (field, [changed, submitted])
        };
        let (name, mut events) = {
            let (field, events) = field("Team name", "Video production", name, cx);
            (field, Vec::from(events))
        };
        let (lead, more) = field("Lead’s name", "Name its lead", String::new(), cx);
        events.extend(more);
        let previous_focus = window.focused(cx);
        window.focus(&name.focus_handle(cx), cx);
        Self {
            owner: owner.downgrade(),
            target,
            name,
            lead,
            saved: folders.clone(),
            folders,
            defaults,
            overall,
            picker: None,
            model_slot: AnchorSlot::default(),
            limit_slot: AnchorSlot::default(),
            error: None,
            saving: false,
            previous_focus,
            _events: events,
        }
    }

    fn ready(&self, cx: &App) -> bool {
        let filled = |field: &Entity<Input>| !field.read(cx).content.trim().is_empty();
        !self.saving && filled(&self.name) && (self.target != Target::New || filled(&self.lead))
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
        let _ = self.owner.update(cx, |owner, cx| {
            owner.team_window = None;
            owner.changed(cx);
        });
    }

    fn choose_folders(&mut self, cx: &mut Context<Self>) {
        let picker = crate::settings::prompt_for_folders(cx);
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let _ = this.update(cx, |this, cx| {
                match picked {
                    Ok(paths) => this.add_folders(paths),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn add_folders(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            let path = path.to_string_lossy().into_owned();
            if !self.folders.contains(&path) {
                self.folders.push(path);
            }
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ready(cx) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let name = self.name.read(cx).content.trim().to_owned();
        let added = |this: &Self| {
            this.folders
                .iter()
                .filter(|folder| !this.saved.contains(folder))
                .map(PathBuf::from)
                .collect::<Vec<_>>()
        };
        let shared = owner.read(cx).shared_roster.clone();
        let (created, edited) = match &self.target {
            Target::New => {
                let (provider, settings) = owner.read(cx).new_bot_settings(None, cx);
                let mut lead = owner.read(cx).roster.draft();
                lead.name = self.lead.read(cx).content.trim().to_owned();
                let team = NewTeam {
                    name,
                    lead,
                    folders: added(self),
                    provider: provider.id().into(),
                    settings,
                };
                let saved = shared.update(cx, |shared, cx| shared.create_team(team, cx));
                (Some(saved), None)
            }
            Target::Edit(team) => {
                let removed = self
                    .saved
                    .iter()
                    .filter(|folder| !self.folders.contains(folder))
                    .cloned()
                    .collect();
                let team = team.clone();
                let edit = TeamEdit {
                    name,
                    defaults: self.defaults.clone(),
                    add: added(self),
                    remove: removed,
                };
                let saved = shared.update(cx, |shared, cx| shared.edit_team(team, edit, cx));
                (None, Some(saved))
            }
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let lost = || "Saving the team was interrupted. Check the sidebar first.".to_owned();
            let result = if let Some(saved) = created {
                saved.recv().await.unwrap_or_else(|_| Err(lost())).map(Some)
            } else {
                let saved = edited.expect("one save is running").recv().await;
                saved.unwrap_or_else(|_| Err(lost())).map(|()| None)
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match result {
                    Ok(team) => {
                        this.close(window, cx);
                        if let Some(team) = team {
                            owner.update(cx, |owner, cx| owner.open_new_team(&team, window, cx));
                        }
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn show_picker(
        &mut self,
        menu: Entity<Menu>,
        slot: AnchorSlot,
        picked: Subscription,
        cx: &mut Context<Self>,
    ) {
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        self.picker = Some((menu, slot, vec![picked, closed]));
        cx.notify();
    }

    fn pick_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.defaults.provider.as_deref().and_then(Kind::parse);
        let provider = provider.unwrap_or_else(|| {
            let owner = self.owner.upgrade();
            owner.map_or(Kind::Codex, |owner| {
                owner.read(cx).new_bot_settings(None, cx).0
            })
        });
        let model = self.defaults.model.clone();
        let list = cx.new_entity(|cx| ModelList::new_for(provider, model, cx));
        let focus = list.read(cx).search_focus(cx);
        let picked = cx.subscribe(&list, |this, _, picked: &ModelPicked, cx| {
            this.defaults.provider = Some(picked.0.id().into());
            this.defaults.model = picked.1.clone();
            this.picker = None;
            cx.notify();
        });
        let menu = cx.new_entity(|cx| {
            let items = vec![crate::popover::MenuItem::Custom(list.into(), focus)];
            Menu::new("Model", items, window, cx).width(400.)
        });
        self.show_picker(menu, self.model_slot.clone(), picked, cx);
    }

    fn pick_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.defaults.session_limit;
        // A higher share than the overall limit would promise what can't run.
        let most = self.overall.max(current.unwrap_or(0));
        let items = std::iter::once((String::new(), "No separate limit".to_owned(), None))
            .chain((1..=most).map(|n| (n.to_string(), n.to_string(), Some(n))))
            .map(|(id, label, value)| MenuAction::new(id, label).checked(value == current).into())
            .collect();
        let menu = cx.new_entity(|cx| Menu::new("Sessions at once", items, window, cx).width(180.));
        let picked = cx.subscribe(&menu, |this, _, event: &MenuEvent, _| {
            if let MenuEvent::Picked(value, _) = event {
                this.defaults.session_limit = value.parse().ok();
            }
        });
        self.show_picker(menu, self.limit_slot.clone(), picked, cx);
    }

    /// A row that says what is chosen and opens its choices.
    fn choice(
        id: &'static str,
        title: &'static str,
        value: SharedString,
        slot: &AnchorSlot,
    ) -> vorkui::Div {
        crate::controls::button(id, format!("{title}, {value}"), true)
            .debug_selector(move || id.into())
            .relative()
            .h(px(28.))
            .px_2()
            .rounded(px(vorkspace_ui::radius::CONTROL))
            .border_1()
            .border_color(content(0.1))
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .text_color(content(0.85))
            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
            .child(slot.probe())
            .child(div().max_w(px(170.)).truncate().child(value))
            .child(icon("chevron-down", 11.))
    }

    fn defaults_section(&self, cx: &mut Context<Self>) -> vorkui::Div {
        let model = match self.defaults.provider.as_deref().and_then(Kind::parse) {
            Some(kind) => crate::pickers::model_name(kind, self.defaults.model.as_deref()),
            None => "App default".into(),
        };
        let limit = self
            .defaults
            .session_limit
            .map_or("No separate limit".into(), |limit| limit.to_string());
        let line = |title, detail, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(label(title, detail).p_0().flex_1().min_w_0())
                .child(control)
        };
        let own_model = self.defaults.provider.is_some();
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_5()
            .child(line(
                "Default model",
                "New Bots you add to this team start with it.",
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(own_model, |d| {
                        d.child(
                            crate::controls::icon_button(
                                "team-model-clear",
                                "Use the app default model",
                                true,
                            )
                            .debug_selector(|| "team-model-clear".into())
                            .size(px(24.))
                            .child(icon("close", 12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.defaults.provider = None;
                                this.defaults.model = None;
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        Self::choice("team-model", "Default model", model, &self.model_slot)
                            .on_click(cx.listener(|this, _, w, cx| this.pick_model(w, cx))),
                    )
                    .into_any_element(),
            ))
            .child(line(
                "Sessions at once",
                "Keeps this team from using every slot.",
                Self::choice(
                    "team-limit",
                    "Sessions at once",
                    limit.into(),
                    &self.limit_slot,
                )
                .on_click(cx.listener(|this, _, w, cx| this.pick_limit(w, cx)))
                .into_any_element(),
            ))
    }

    fn folder_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.folders
            .iter()
            .enumerate()
            .map(|(index, folder)| {
                let remove = folder.clone();
                let path = crate::panel_kit::home_relative(std::path::Path::new(folder));
                div()
                    .h(px(34.))
                    .pl(px(10.))
                    .pr_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(index > 0, |d| d.border_t_1().border_color(content(0.06)))
                    .child(icon("folder", 14.).text_color(content(0.65)))
                    .child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(180.))
                            .truncate()
                            .text_size(px(13.))
                            .child(crate::workspace::project_name(folder)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(path),
                    )
                    .child(
                        crate::controls::icon_button(
                            ("team-folder-remove", index),
                            format!("Remove {folder}"),
                            true,
                        )
                        .debug_selector(move || format!("team-folder-remove-{index}"))
                        .size(px(24.))
                        .child(icon("close", 12.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.folders.retain(|folder| *folder != remove);
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for TeamWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new = self.target == Target::New;
        let title = if new { "New team" } else { "Team settings" };
        let ready = self.ready(cx);
        let size = window.viewport_size();
        let width = 460f32.min(size.width.as_f32() - 24.);
        let weak = cx.weak_entity();
        let rows = self.folder_rows(cx);
        let body = div()
            .id("team-window")
            .debug_selector(|| "team-window".into())
            .role(Role::Dialog)
            .aria_label(title)
            .w_full()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|this, _: &vorkspace_ui::actions::DismissMenu, window, cx| {
                    cx.stop_propagation();
                    this.close(window, cx);
                }),
            )
            .on_key_down(
                cx.listener(|this, event: &vorkui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && this.picker.is_none() {
                        cx.stop_propagation();
                        this.close(window, cx);
                    }
                }),
            )
            .child(
                div()
                    .px_5()
                    .pt(px(20.))
                    .pb_1()
                    .text_size(px(15.))
                    .font_weight(vorkui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .id("team-window-body")
                    .max_h(px((size.height.as_f32() - 190.).max(160.)))
                    .overflow_y_scroll()
                    .px_5()
                    .py_3()
                    .flex()
                    .flex_col()
                    .gap_5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(label("Name", "What this team works on."))
                            .child(boxed(&self.name).debug_selector(|| "team-name".into())),
                    )
                    .when(new, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .child(label(
                                    "Lead",
                                    "The Bot you talk to. It hands out the work and reports back.",
                                ))
                                .child(boxed(&self.lead).debug_selector(|| "team-lead".into())),
                        )
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(label(
                                "Folders",
                                "This team works in these folders and isn’t given the others.",
                            ))
                            .when(!rows.is_empty(), |d| {
                                d.child(
                                    div()
                                        .mb_2()
                                        .rounded(px(vorkspace_ui::radius::CONTROL))
                                        .border_1()
                                        .border_color(content(0.1))
                                        .children(rows),
                                )
                            })
                            .child(
                                div().flex().child(
                                    secondary_button("team-add-folder", "Add folder", false, false)
                                        .debug_selector(|| "team-add-folder".into())
                                        .child(icon("plus", 13.))
                                        .child("Add folder")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.choose_folders(cx)),
                                        ),
                                ),
                            ),
                    )
                    .when(!new, |d| d.child(self.defaults_section(cx))),
            )
            .child(
                div()
                    .px_5()
                    .pt_2()
                    .pb(px(20.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(warning())
                            .children(self.error.clone()),
                    )
                    .child(
                        secondary_button("team-cancel", "Cancel", false, false)
                            .debug_selector(|| "team-cancel".into())
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    )
                    .child({
                        let action = if new { "Create team" } else { "Save" };
                        primary_button("team-save", action, !ready)
                            .debug_selector(|| "team-save".into())
                            .child(action)
                            .when(ready, |d| {
                                d.on_click(cx.listener(|this, _, window, cx| this.save(window, cx)))
                            })
                    }),
            );
        div()
            .absolute()
            .size_full()
            .child(
                vorkui::deferred(
                    vorkui::anchored()
                        .position(vorkui::point(px(0.), px(0.)))
                        .child(
                            div()
                                .w(size.width)
                                .h(size.height)
                                .bg(vorkspace_ui::fluid::scrim(0.4))
                                .occlude(),
                        ),
                )
                .with_priority(69),
            )
            .child(
                popover(
                    "team-window-surface",
                    Anchor::Point(vorkui::point(
                        px((size.width.as_f32() - width) / 2.),
                        px((size.height.as_f32() * 0.16).max(12.)),
                    )),
                )
                .when_some(self.picker.as_ref(), |popover, (menu, ..)| {
                    let menu = menu.read(cx);
                    popover
                        .ignore(menu.surface_region())
                        .ignore(menu.submenu_region())
                })
                .modal_surface()
                .without_animation()
                .priority(70)
                .width(width)
                .gap(0.)
                .on_dismiss(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| this.close(window, cx));
                })
                .child(body),
            )
            .children(self.picker.as_ref().map(|(menu, slot, _)| {
                menu_popover(menu, Anchor::Slot(slot.clone()), cx)
                    .align(crate::popover::Align::End)
                    .without_animation()
                    .priority(90)
            }))
    }
}

impl Bots {
    pub(crate) fn team_surface(&self) -> Option<Entity<TeamWindow>> {
        self.team_window.clone()
    }

    pub(crate) fn folded_teams(&self) -> Vec<String> {
        let mut folded: Vec<_> = self.folded.iter().cloned().collect();
        folded.sort();
        folded
    }

    pub(crate) fn restore_folded_teams(&mut self, folded: &[String]) {
        self.folded = folded.iter().cloned().collect();
    }

    pub(super) fn toggle_team(&mut self, team: Option<&str>, cx: &mut Context<Self>) {
        let key = key(team);
        if !self.folded.remove(&key) {
            self.folded.insert(key);
        }
        cx.emit(TeamsFolded);
    }

    pub(crate) fn new_team(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_team_window(Target::New, window, cx);
    }

    fn show_team_window(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.creating() || self.team_window.is_some() {
            return;
        }
        self.menu = None;
        let current = match &target {
            Target::New => Default::default(),
            Target::Edit(team) => {
                let team = team.as_deref();
                if team.is_some_and(|id| self.roster.team(id).is_none()) {
                    return;
                }
                (
                    self.roster.team_label(team).to_owned(),
                    self.roster.folders(team).to_vec(),
                    self.roster.defaults(team).clone(),
                )
            }
        };
        let owner = cx.entity();
        let overall = self.shared_roster.read(cx).execution_limits().global;
        let view =
            cx.new_entity(|cx| TeamWindow::new(&owner, target, current, overall, window, cx));
        self.team_window = Some(view);
        self.changed(cx);
    }

    /// Start with a new team's lead, whose chat is where its work begins.
    fn open_new_team(&mut self, team: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_shared_roster(cx);
        if let Some(lead) = self.roster.team(team).map(|team| team.lead.clone()) {
            self.open(&lead, window, cx);
        }
    }

    pub(super) fn open_team_options(
        &mut self,
        team: Option<&str>,
        at: Option<vorkui::Point<vorkui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut items = vec![
            MenuAction::new("settings", "Team settings")
                .icon("settings")
                .into(),
        ];
        if team.is_some() {
            items.push(
                MenuAction::new("remove", "Remove team…")
                    .icon("trash")
                    .danger()
                    .into(),
            );
        }
        let menu = cx.new_entity(|cx| Menu::new("Team options", items, window, cx).width(180.));
        let target = team.map(str::to_owned);
        let picked = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, w, cx| {
            this.menu = None;
            if let MenuEvent::Picked(action, _) = event {
                match (action.as_str(), &target) {
                    ("settings", _) => this.show_team_window(Target::Edit(target.clone()), w, cx),
                    ("remove", Some(team)) => this.remove_team(team, w, cx),
                    _ => {}
                }
            }
            cx.notify();
        });
        let slot = format!("team:{}", key(team));
        self.menu_anchor = match at {
            Some(at) => Anchor::Point(at),
            None => Anchor::Slot(self.rail.bounds.entry(slot.clone()).or_default().clone()),
        };
        self.menu = Some((slot, menu, vec![picked]));
        cx.notify();
    }

    pub(super) fn remove_team(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(team) = self.roster.team(id) else {
            return;
        };
        let lead = self
            .roster
            .get(&team.lead)
            .map_or_else(|| "its lead".into(), Bot::label);
        let others = self
            .roster
            .members(Some(id))
            .filter(|bot| bot.id != team.lead)
            .count();
        if others > 0 {
            let title = format!("{} still has other Bots", team.name);
            let detail = "Archive them first. Then you can remove the team with its lead.";
            let told = window.prompt(
                vorkui::PromptLevel::Warning,
                &title,
                Some(detail),
                &["OK"],
                cx,
            );
            cx.spawn(async move |_, _| {
                let _ = told.await;
            })
            .detach();
            return;
        }
        let title = format!("Remove {}?", team.name);
        let detail = format!(
            "{lead} is archived with the team and its habits stop. The folders and their files stay where they are. You can restore {lead} from Team history at the top of Home."
        );
        let prompt = window.prompt(
            vorkui::PromptLevel::Warning,
            &title,
            Some(&detail),
            &["Cancel", "Remove"],
            cx,
        );
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            if prompt.await.ok() != Some(1) {
                return;
            }
            let Ok(saved) = this.update(cx, |this, cx| {
                this.shared_roster
                    .update(cx, |shared, cx| shared.remove_team(id, cx))
            }) else {
                return;
            };
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("Removing the team was interrupted.".into()));
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(format!("Could not remove this team. {error}"));
                    this.changed(cx);
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
impl TeamWindow {
    pub(super) fn picking(&self) -> bool {
        self.picker.is_some()
    }
    pub(super) fn set_defaults_for_test(
        &mut self,
        provider: &str,
        model: &str,
        limit: usize,
        cx: &mut Context<Self>,
    ) {
        self.picker = None;
        self.defaults = TeamDefaults {
            session_limit: Some(limit),
            provider: Some(provider.into()),
            model: Some(model.into()),
        };
        cx.notify();
    }
}

#[cfg(test)]
impl Bots {
    pub(crate) fn edit_team_for_test(
        &mut self,
        team: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_team_window(Target::Edit(Some(team.into())), window, cx);
    }
}
