//! The editor lives with the pane, so a Bot's progress and tab switches
//! cannot replace a human draft. Submit only edited fields and its revision.
use super::filters::Picker;
use super::*;

#[derive(Clone)]
pub(super) enum Edit {
    NewTask(Option<String>),
    Task(String),
    NewEpic,
    Epic(String),
    Note(String),
}

impl Edit {
    fn heading(&self) -> &'static str {
        match self {
            Self::NewTask(_) => "New task",
            Self::Task(_) => "Edit task",
            Self::NewEpic => "New epic",
            Self::Epic(_) => "Edit epic",
            Self::Note(_) => "Add a note",
        }
    }

    fn action(&self) -> &'static str {
        match self {
            Self::NewTask(_) => "tasks.create",
            Self::Task(_) => "tasks.update",
            Self::NewEpic => "epics.create",
            Self::Epic(_) => "epics.update",
            Self::Note(_) => "tasks.log",
        }
    }

    fn target(&self, data: &Board) -> Option<Value> {
        match self {
            Self::NewTask(_) | Self::NewEpic => Some(json!({})),
            Self::Task(id) | Self::Note(id) => {
                let t = data.tickets.iter().find(|t| t.id == *id)?;
                Some(
                    json!({"id":id,"revision":t.revision,"title":t.title,"description":t.description,
                    "owner":t.owner,"epic":t.epic.as_deref().unwrap_or(""),"priority":t.priority.id(),
                    "status":t.status.id(),"criteria":t.criteria,"dependencies":t.dependencies}),
                )
            }
            Self::Epic(id) => {
                let e = data.epics.iter().find(|e| e.id == *id)?;
                Some(
                    json!({"id":id,"revision":e.revision,"title":e.title,"description":e.description}),
                )
            }
        }
    }
}

struct Field {
    key: &'static str,
    label: &'static str,
    input: Entity<input::Input>,
    _subscription: Subscription,
}

impl Field {
    fn text(key: &str, value: &Value) -> String {
        if let Some(values) = value.as_array() {
            values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(if key == "criteria" { "\n" } else { ", " })
        } else {
            value.as_str().unwrap_or("").to_string()
        }
    }

    fn new(
        key: &'static str,
        label: &'static str,
        hint: &'static str,
        initial: &Value,
        cx: &mut Context<Shell>,
    ) -> Self {
        let text = Self::text(key, &initial[key]);
        let input = cx.new_entity(|cx| {
            let mut control = if matches!(key, "description" | "criteria" | "note") {
                input::Input::multiline_field(label, hint, cx)
            } else {
                input::Input::field(label, hint, content(0.42), cx)
            };
            control.set_text(text, cx);
            control
        });
        Self {
            key,
            label,
            _subscription: cx.observe(&input, |_, _, cx| cx.notify()),
            input,
        }
    }

    fn value(&self, original: &Value, cx: &App) -> Option<Value> {
        let input = self.input.read(cx);
        if input.is_composing() {
            return None;
        }
        let text = input.content.trim();
        // A Bot can supply one multiline criterion. Editing any other
        // field must leave those original item boundaries intact.
        if original.is_array() && text == Self::text(self.key, original) {
            return Some(original.clone());
        }
        Some(match self.key {
            "dependencies" => json!(
                text.split(|c: char| c.is_whitespace() || c == ',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_ascii_uppercase)
                    .collect::<Vec<_>>()
            ),
            "criteria" => json!(
                text.lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            ),
            _ => json!(text),
        })
    }

    fn render(&self) -> Div {
        let selector = format!("work-field-{}", self.key);
        column(5.).child(quiet(self.label)).child(
            div()
                .w_full()
                .min_w_0()
                .debug_selector(move || selector.clone())
                .rounded(px(radius::CONTROL))
                .bg(content(0.055))
                .p_2()
                .child(self.input.clone()),
        )
    }
}

pub(super) struct Draft {
    kind: Edit,
    initial: Value,
    fields: Vec<Field>,
    owner: String,
    /// The team a new epic goes to. Everything else follows its owner.
    team: String,
    epic: String,
    status: String,
    priority: String,
}

impl Draft {
    fn new(
        kind: Edit,
        initial: Value,
        default_owner: Option<String>,
        cx: &mut Context<Shell>,
    ) -> Self {
        let mut fields = Vec::new();
        let mut add = |key, label, hint| fields.push(Field::new(key, label, hint, &initial, cx));
        match &kind {
            Edit::Note(_) => {
                add("note", "Note", "What changed?");
                add("artifact", "Artifact reference (optional)", "Path or link");
            }
            _ => {
                add("title", "Title", "What needs to happen?");
                add("description", "Description", "Context and expected outcome");
                if matches!(kind, Edit::Task(_) | Edit::NewTask(_)) {
                    add(
                        "criteria",
                        "Acceptance criteria",
                        "One requirement per line",
                    );
                    add("dependencies", "Depends on", "Task IDs, e.g. T-7, T-12");
                }
            }
        }
        let epic = match &kind {
            Edit::NewTask(epic) => epic.clone().unwrap_or_default(),
            _ => initial["epic"].as_str().unwrap_or("").to_string(),
        };
        let owner = initial["owner"]
            .as_str()
            .map(str::to_owned)
            .or(default_owner)
            .unwrap_or_default();
        let status = initial["status"]
            .as_str()
            .unwrap_or(Status::Todo.id())
            .into();
        let priority = initial["priority"]
            .as_str()
            .unwrap_or(Priority::Normal.id())
            .into();
        Self {
            kind,
            initial,
            fields,
            owner,
            team: String::new(),
            epic,
            status,
            priority,
        }
    }

    pub(super) fn set_busy(&self, busy: bool, cx: &mut App) {
        for f in &self.fields {
            f.input.update(cx, |input, cx| {
                input.set_read_only(busy);
                cx.notify();
            });
        }
    }

    fn changes(&self, cx: &App) -> Option<Value> {
        let mut patch = serde_json::Map::new();
        let is_new = self.initial.get("id").is_none();
        for field in &self.fields {
            let value = field.value(&self.initial[field.key], cx)?;
            if field.key == "title" && value.as_str() == Some("") {
                return None;
            }
            if value != self.initial[field.key]
                && !(value.as_str() == Some("") && self.initial.get(field.key).is_none())
            {
                patch.insert(field.key.into(), value);
            }
        }
        if matches!(self.kind, Edit::Task(_) | Edit::NewTask(_)) {
            if self.owner.is_empty() {
                return None;
            }
            for (key, value) in [
                ("owner", &self.owner),
                ("epic", &self.epic),
                ("priority", &self.priority),
                ("status", &self.status),
            ] {
                if is_new && key == "status" {
                    continue;
                }
                if self.initial[key].as_str() != Some(value.as_str()) {
                    patch.insert(key.into(), json!(value));
                }
            }
        }
        if patch.is_empty() {
            return None;
        }
        if matches!(self.kind, Edit::NewEpic) && !self.team.is_empty() {
            patch.insert("team".into(), json!(self.team));
        }
        if !is_new {
            patch.insert("id".into(), self.initial["id"].clone());
            // A note only adds to the log. It cannot overwrite anything.
            if !matches!(self.kind, Edit::Note(_)) {
                patch.insert("revision".into(), self.initial["revision"].clone());
            }
        }
        Some(Value::Object(patch))
    }

    fn newer_version(&self, data: &Board) -> Option<Value> {
        let revision = match &self.kind {
            Edit::Task(id) => data.tickets.iter().find(|item| &item.id == id)?.revision,
            Edit::Epic(id) => data.epics.iter().find(|item| &item.id == id)?.revision,
            Edit::Note(_) | Edit::NewTask(_) | Edit::NewEpic => return None,
        };
        (self.initial["revision"].as_u64() != Some(revision)).then(|| self.kind.target(data))?
    }

    /// Reapply only the fields the user actually edited. Keep the next
    /// save separate so the resulting form can be inspected before writing.
    fn keep_edits(&mut self, latest: Value, cx: &mut Context<Shell>) {
        let Some(patch) = self.changes(cx) else {
            return;
        };
        let mut merged = latest.clone();
        for (key, value) in patch.as_object().unwrap() {
            if key != "revision" && key != "id" {
                merged[key] = value.clone();
            }
        }
        *self = Self::new(self.kind.clone(), merged, None, cx);
        self.initial = latest;
    }
}

impl Shell {
    fn start_work_edit(&mut self, edit: Edit, window: &mut Window, cx: &mut Context<Self>) {
        let work = &mut self.pages.board;
        if work.saving || work.edit.is_some() || work.read_error.is_some() {
            return;
        }
        let Some(initial) = work.data.as_ref().and_then(|data| edit.target(data)) else {
            work.error = Some("This item is no longer available.".into());
            cx.notify();
            return;
        };
        let owner = work.filters.owner.clone().or_else(|| {
            // The lead of the team being looked at, or the first team’s.
            let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
            let main = self.workspace.main_bot.as_deref();
            let team = work.filters.team.as_deref().filter(|id| !id.is_empty());
            match roster {
                Some(roster) => roster.lead(team, main).map(str::to_owned),
                None => main.map(str::to_owned),
            }
        });
        let team = work.filters.team.clone().unwrap_or_default();
        let mut draft = Draft::new(edit, initial, owner, cx);
        draft.team = team;
        window.focus(&draft.fields[0].input.focus_handle(cx), cx);
        work.reset_position();
        work.edit = Some(draft);
        cx.notify();
    }

    pub(super) fn work_create_button(&self, edit: Edit, cx: &Context<Self>) -> Div {
        let name = edit.heading();
        let busy = self.pages.board.saving || self.pages.board.read_error.is_some();
        primary_button("work-create", name, busy)
            .debug_selector(|| "work-create".into())
            .child(icon("plus", 13.).text_color(fluid::on_ink()))
            .child(name)
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.start_work_edit(edit.clone(), window, cx)
                }))
            })
    }

    pub(super) fn work_edit_button(
        &self,
        edit: Edit,
        label: &'static str,
        cx: &Context<Self>,
    ) -> Div {
        let id = if matches!(edit, Edit::Note(_)) {
            "work-note"
        } else {
            "work-edit"
        };
        let busy = self.pages.board.saving || self.pages.board.read_error.is_some();
        secondary_button(id, label, false, busy)
            .debug_selector(move || id.into())
            .child(label)
            .when(!busy, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.start_work_edit(edit.clone(), window, cx)
                }))
            })
    }

    pub(super) fn work_editor(&self, draft: &Draft, cx: &Context<Self>) -> Div {
        let work = &self.pages.board;
        let changes = draft.changes(cx);
        let newer = work
            .data
            .as_ref()
            .and_then(|data| draft.newer_version(data));
        let busy = work.saving;
        let editable = !busy && work.read_error.is_none() && work.data.is_some();
        let valid = changes.is_some() && newer.is_none() && editable;
        let save = if busy { "Saving…" } else { "Save" };
        let bar = row()
            .flex_wrap()
            .child(title(draft.kind.heading()))
            .child(
                secondary_button("work-cancel", "Cancel", false, busy)
                    .debug_selector(|| "work-cancel".into())
                    .child("Cancel")
                    .when(!busy, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| {
                            if !this.pages.board.saving {
                                this.pages.board.finish_edit(None);
                                window.focus(&this.focus, cx);
                                cx.notify();
                            }
                        }))
                    }),
            )
            .child(
                primary_button("work-save", save, !valid)
                    .debug_selector(|| "work-save".into())
                    .child(save)
                    .when(valid, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            let Some(draft) = &this.pages.board.edit else {
                                return;
                            };
                            if let Some(input) = draft.changes(cx) {
                                this.save_work(draft.kind.action(), input, cx);
                            }
                        }))
                    }),
            );
        let mut body = column(16.)
            .child(bar)
            .when_some(work.after_edit.as_ref(), |d, id| {
                d.child(
                    quiet(format!("Save or cancel these edits to open {id}."))
                        .debug_selector(|| "work-follow-link".into()),
                )
            })
            .when_some(newer, |d, latest| {
                d.child(self.work_edit_conflict(
                    draft,
                    latest,
                    changes.as_ref().filter(|_| editable),
                    cx,
                ))
            })
            .children(draft.fields.iter().map(Field::render));
        if let Some(data) = &work.data
            && matches!(draft.kind, Edit::NewEpic)
            && self.several_teams(cx)
        {
            let choices = self.work_options(Picker::Team, data, cx);
            body = body.child(
                column(4.)
                    .child(quiet("Team"))
                    .child(row().gap_1().flex_wrap().children(choices.into_iter().map(
                        |(id, title)| {
                            chip(format!("work-edit-Team-{id}"), title, draft.team == id).when(
                                !busy,
                                |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(draft) = &mut this.pages.board.edit {
                                            draft.team = id.clone();
                                            cx.notify();
                                        }
                                    }))
                                },
                            )
                        },
                    ))),
            );
        }
        if let Some(data) = &work.data
            && matches!(draft.kind, Edit::Task(_) | Edit::NewTask(_))
        {
            for (key, label, value) in [
                (Picker::Owner, "Owner", &draft.owner),
                (Picker::Status, "Status", &draft.status),
                (Picker::Priority, "Priority", &draft.priority),
                (Picker::Epic, "Epic", &draft.epic),
            ] {
                if key == Picker::Status && matches!(draft.kind, Edit::NewTask(_)) {
                    continue;
                }
                let mut choices = self.work_options(key, data, cx);
                let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
                if key == Picker::Epic
                    && let Some(roster) = roster
                {
                    let team = roster.team_id(&draft.owner).unwrap_or_default();
                    self.only_team(key, team, data, &mut choices, cx);
                }
                if key == Picker::Status && draft.status != Status::NeedsInput.id() {
                    // Only an open question puts a task in this state.
                    choices.retain(|(id, _)| id != Status::NeedsInput.id());
                }
                if key == Picker::Owner && choices.is_empty() {
                    body = body.child(quiet("Add a Bot to assign the task to before saving."));
                }
                body = body.child(column(4.).child(quiet(label)).child(
                    row().gap_1().flex_wrap().children(choices.into_iter().map(
                        |(id, mut title)| {
                            if key == Picker::Owner
                                && let Some(team) = self.bot_team_tag(&id, cx)
                            {
                                title = format!("{title} · {team}");
                            }
                            chip(format!("work-edit-{label}-{id}"), title, value == &id).when(
                                !busy,
                                |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        let shared = this.app_core.read(cx).bot_roster.read(cx);
                                        let moved = key == Picker::Owner
                                            && this.pages.board.edit.as_ref().is_some_and(
                                                |draft| {
                                                    shared.committed().is_some_and(|roster| {
                                                        !roster.same_team(&draft.owner, &id)
                                                    })
                                                },
                                            );
                                        let work = &mut this.pages.board;
                                        if work.saving {
                                            return;
                                        }
                                        if let Some(draft) = &mut work.edit {
                                            match key {
                                                Picker::Owner => {
                                                    draft.owner = id.clone();
                                                    // Epics stay with their team.
                                                    if moved {
                                                        draft.epic.clear();
                                                    }
                                                }
                                                Picker::Priority => draft.priority = id.clone(),
                                                Picker::Status => draft.status = id.clone(),
                                                Picker::Epic => draft.epic = id.clone(),
                                                Picker::Provider | Picker::Team => return,
                                            }
                                            cx.notify();
                                        }
                                    }))
                                },
                            )
                        },
                    )),
                ));
            }
        }
        body
    }

    fn work_edit_conflict(
        &self,
        draft: &Draft,
        latest: Value,
        edits: Option<&Value>,
        cx: &Context<Self>,
    ) -> Div {
        let mut panel = column(6.)
            .debug_selector(|| "work-newer-version".into())
            .p_3()
            .bg(warning().opacity(0.06))
            .rounded(px(radius::CONTROL))
            .child(heading("This changed while you were editing."))
            .child(quiet("Keep your edits to review them alongside the latest updates, or cancel to discard your draft."));
        for (key, label) in [
            ("title", "title"),
            ("description", "description"),
            ("criteria", "acceptance criteria"),
            ("dependencies", "dependencies"),
            ("owner", "owner"),
            ("epic", "epic"),
            ("status", "status"),
            ("priority", "priority"),
        ] {
            if latest[key] == draft.initial[key] {
                continue;
            }
            let mut value = Field::text(key, &latest[key]);
            if key == "owner" {
                value = self.work_actor(&value, cx);
            }
            if value.is_empty() {
                value = "None".into();
            }
            let overlap = edits
                .and_then(|v| v.get(key))
                .is_some_and(|v| *v != latest[key]);
            panel = panel.child(
                quiet(format!("Latest {label} · {value}"))
                    .when(overlap, |d| d.text_color(warning())),
            );
        }
        panel.when(edits.is_some(), |d| {
            d.child(
                row().child(
                    secondary_button("work-keep-edits", "Keep my edits", false, false)
                        .debug_selector(|| "work-keep-edits".into())
                        .child("Keep my edits")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let work = &mut this.pages.board;
                            if !work.saving
                                && let Some(draft) = &mut work.edit
                            {
                                draft.keep_edits(latest.clone(), cx);
                                window.focus(&draft.fields[0].input.focus_handle(cx), cx);
                                work.reset_position();
                                cx.notify();
                            }
                        })),
                ),
            )
        })
    }
}
