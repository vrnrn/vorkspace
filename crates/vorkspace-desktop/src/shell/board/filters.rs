use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Picker {
    Owner,
    Status,
    Epic,
    Priority,
    Provider,
}

impl Picker {
    fn key(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Status => "status",
            Self::Epic => "epic",
            Self::Priority => "priority",
            Self::Provider => "provider",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Owner => "Owner",
            Self::Status => "Status",
            Self::Epic => "Epic",
            Self::Priority => "Priority",
            Self::Provider => "Provider",
        }
    }
}

#[derive(Default)]
pub(super) struct Filters {
    input: Option<(Entity<input::Input>, Subscription)>,
    pub(super) query: String,
    pub(super) picker: Option<Picker>,
    pub(super) owner: Option<String>,
    pub(super) status: Option<Status>,
    pub(super) epic: Option<String>,
    pub(super) priority: Option<Priority>,
    pub(super) provider: Option<String>,
}

impl Filters {
    pub(super) fn clear(&mut self, cx: &mut App) {
        let input = self.input.take();
        if let Some((input, _)) = &input {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        *self = Self {
            input,
            ..Default::default()
        };
    }

    fn current(&self, key: Picker) -> Option<&str> {
        match key {
            Picker::Owner => self.owner.as_deref(),
            Picker::Status => self.status.map(Status::id),
            Picker::Priority => self.priority.map(Priority::id),
            Picker::Epic => self.epic.as_deref(),
            Picker::Provider => self.provider.as_deref(),
        }
    }

    fn choose(&mut self, key: Picker, value: Option<String>) {
        self.picker = None;
        match key {
            Picker::Owner => self.owner = value,
            Picker::Epic => self.epic = value,
            Picker::Provider => self.provider = value,
            Picker::Priority => {
                self.priority = Priority::ALL
                    .into_iter()
                    .find(|p| Some(p.id()) == value.as_deref())
            }
            Picker::Status => {
                self.status = Status::ALL
                    .into_iter()
                    .find(|s| Some(s.id()) == value.as_deref())
            }
        }
    }

    pub(super) fn matches(&self, ticket: &Ticket, epic_names: &HashMap<&str, &str>) -> bool {
        let epic = ticket.epic.as_deref().unwrap_or("");
        self.owner
            .as_ref()
            .is_none_or(|owner| ticket.owner == *owner)
            && self.status.is_none_or(|s| ticket.status == s)
            && self.priority.is_none_or(|p| ticket.priority == p)
            && self.epic.as_deref().is_none_or(|id| epic == id)
            && self.search([
                ticket.title.as_str(),
                &ticket.id,
                &ticket.description,
                epic,
                epic_names.get(epic).copied().unwrap_or(""),
            ])
    }

    pub(super) fn search<'a>(&self, values: impl IntoIterator<Item = &'a str>) -> bool {
        self.query.is_empty()
            || values
                .into_iter()
                .any(|s| s.to_lowercase().contains(&self.query))
    }
}

impl WorkPages {
    fn filters(&self, sessions: bool) -> &Filters {
        if sessions {
            &self.sessions.filters
        } else {
            &self.filters
        }
    }

    fn filters_mut(&mut self, sessions: bool) -> &mut Filters {
        if sessions {
            &mut self.sessions.filters
        } else {
            &mut self.filters
        }
    }

    fn refilter(&mut self, sessions: bool) {
        if sessions {
            self.sessions.page = 0;
            self.sessions.scroll.set_offset(Default::default());
        } else {
            self.reset_range();
        }
    }
}

impl Shell {
    pub(super) fn ensure_work_search(&mut self, sessions: bool, cx: &mut Context<Self>) {
        let filters = self.pages.board.filters_mut(sessions);
        if filters.input.is_some() {
            return;
        }
        let input = cx.new_entity(|cx| {
            let label = if sessions {
                "Search sessions or task IDs"
            } else {
                "Search tasks and epics"
            };
            input::Input::field(label, label, content(0.45), cx)
        });
        let subscription = cx.observe(&input, move |shell, input, cx| {
            let filters = shell.pages.board.filters_mut(sessions);
            let query = input.read(cx).content.trim().to_lowercase();
            if query != filters.query {
                filters.query = query;
                shell.pages.board.refilter(sessions);
                cx.notify();
            }
        });
        filters.input = Some((input, subscription));
    }

    pub(super) fn work_options(
        &self,
        key: Picker,
        data: &Board,
        cx: &App,
    ) -> Vec<(String, String)> {
        match key {
            Picker::Owner => self
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .into_iter()
                .flat_map(|roster| &roster.bots)
                .map(|bot| (bot.id.clone(), bot.label()))
                .collect(),
            Picker::Status => Status::ALL
                .into_iter()
                .map(|s| (s.id().into(), s.label().into()))
                .collect(),
            Picker::Priority => Priority::ALL
                .into_iter()
                .map(|p| (p.id().into(), p.label().into()))
                .collect(),
            Picker::Epic => std::iter::once((String::new(), "No epic".to_string()))
                .chain(
                    data.epics
                        .iter()
                        .map(|epic| (epic.id.clone(), epic.title.clone())),
                )
                .collect(),
            Picker::Provider => Kind::ALL
                .into_iter()
                .map(|p| (p.id().into(), p.label().into()))
                .collect(),
        }
    }

    pub(super) fn work_filters(&self, data: &Board, sessions: bool, cx: &Context<Self>) -> Div {
        let work = &self.pages.board;
        let f = work.filters(sessions);
        let prefix = if sessions { "sessions" } else { "work" };
        let fields: &[Picker] = if sessions {
            &[Picker::Owner, Picker::Provider]
        } else if work.view == View::Epics {
            &[]
        } else {
            &[
                Picker::Owner,
                Picker::Status,
                Picker::Epic,
                Picker::Priority,
            ]
        };
        let mut bar = row().flex_wrap().gap_1().child(
            div()
                .flex_1()
                .min_w(px(164.))
                .px_2()
                .py_1()
                .rounded(px(radius::CONTROL))
                .bg(content(0.045))
                .flex()
                .items_center()
                .gap_2()
                .child(icon("search", 13.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(f.input.as_ref().unwrap().0.clone()),
                ),
        );
        let mut choices = None;
        for &key in fields {
            let active = f.current(key);
            let name = format!("{prefix}-filter-{}", key.key());
            let open = f.picker == Some(key);
            let options = if active.is_some() || open {
                let mut options = self.work_options(key, data, cx);
                if sessions && key == Picker::Owner {
                    options.insert(0, (String::new(), "You".to_string()));
                }
                options
            } else {
                vec![]
            };
            let label = active.map_or_else(
                || key.name().into(),
                |value| {
                    options
                        .iter()
                        .find(|(id, _)| id == value)
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| "Unavailable".into())
                },
            );
            bar = bar.child(
                chip(name.clone(), label, open || active.is_some())
                    .max_w(px(160.))
                    .child(icon("chevron-down", 11.))
                    .aria_expanded(open)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let f = this.pages.board.filters_mut(sessions);
                        f.picker = (f.picker != Some(key)).then_some(key);
                        cx.notify();
                    })),
            );
            if open {
                let options = std::iter::once((None, "Any".to_string()))
                    .chain(options.into_iter().map(|(id, label)| (Some(id), label)));
                choices = Some(row().flex_wrap().gap_1().child(quiet(key.name())).children(
                    options.map(|(value, label)| {
                        let id = format!("{name}-{}", value.as_deref().unwrap_or("all"));
                        chip(id, label, active == value.as_deref()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.pages
                                    .board
                                    .filters_mut(sessions)
                                    .choose(key, value.clone());
                                this.pages.board.refilter(sessions);
                                cx.notify();
                            },
                        ))
                    }),
                ));
            }
        }
        if !f.query.is_empty() || fields.iter().any(|key| f.current(*key).is_some()) {
            bar = bar.child(
                chip(format!("{prefix}-clear-filters"), "Clear", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.pages.board.filters_mut(sessions).clear(cx);
                        this.pages.board.refilter(sessions);
                        cx.notify();
                    },
                )),
            );
        }
        column(8.).child(bar).children(choices)
    }
}
