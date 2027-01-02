//! All working sessions and direct conversations share this index. The
//! existing session directory owns ordinary sessions. Primary Bot chats are
//! deliberately outside it, so only read their small headers while visible.
use super::*;

#[derive(Default)]
pub(super) struct Browser {
    pub(super) filters: filters::Filters,
    pub(super) page: usize,
    pub(super) scroll: ScrollHandle,
    pub(super) chats: Option<Chats>,
}

#[derive(Default)]
pub(super) struct Chats {
    rows: Vec<Session>,
    error: Option<String>,
}

impl Chats {
    pub(super) fn read(reader: &vorkspace_core::store::Store, ids: Vec<i64>) -> Self {
        let mut chats = Self::default();
        for id in ids {
            match reader.session(id) {
                Ok(Some(row)) => chats.rows.push(row),
                Ok(None) => {}
                Err(error) => chats.error = Some(error),
            }
        }
        chats
    }
}

impl Shell {
    pub(in crate::shell) fn show_sessions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_work_page(AppPane::Sessions, window, cx);
    }

    pub(in crate::shell) fn sessions_page(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_work_search(true, cx);
        let work = &self.pages.board;
        let sessions = &work.sessions;
        let width = self.work_width(id);
        let create = if self.workspace.project.is_empty() {
            "Add folder…"
        } else {
            "New session"
        };
        let mut page = column(16.).child(
            row().child(title("Sessions")).child(
                primary_button("sessions-new", create, false)
                    .debug_selector(|| "sessions-new".into())
                    .child(icon("plus", 13.).text_color(fluid::on_ink()))
                    .child(create)
                    .on_click(cx.listener(|this, _, _, cx| this.create(this.default_kind(), cx))),
            ),
        );
        if let Some(error) = &work.read_error {
            page = page.child(self.read_failure("tasks", error, cx));
        } else if let Some(error) = sessions.chats.as_ref().and_then(|c| c.error.as_ref()) {
            page = page.child(self.read_failure("Bot chats", error, cx));
        }
        let scroll = if sessions.chats.is_some() || work.read_error.is_some() {
            // A damaged ticket must not hide independent conversations.
            let empty = Board::default();
            let data = work.data.as_ref().unwrap_or(&empty);
            page = page
                .child(self.work_filters(data, true, cx))
                .child(self.session_index(data, cx));
            sessions.scroll.clone()
        } else {
            // A short loading frame must not clamp the saved list position.
            page = page.child(quiet("Loading sessions…"));
            ScrollHandle::new()
        };
        surface("all-sessions", "Sessions", width, &scroll)
            .child(page_frame(width).child(page))
            .into_any_element()
    }

    fn session_index(&self, data: &Board, cx: &Context<Self>) -> Div {
        let sessions = &self.pages.board.sessions;
        let f = &sessions.filters;
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let tickets = data
            .tickets
            .iter()
            .flat_map(|t| t.sessions.iter().map(move |s| (s.id, (t, s))))
            .collect::<HashMap<_, _>>();
        let mut owners = roster.map(|r| r.task_owners()).unwrap_or_default();
        for bot in roster.into_iter().flat_map(|r| &r.bots) {
            if let Some(id) = bot.session_id {
                owners.insert(id, bot.id.as_str());
            }
        }
        let mut rows = Vec::new();
        let ordinary = self.directory.ordered().iter().map(|id| {
            let meta = self.session_metadata(*id, cx);
            (meta.summary, meta.responding(), meta.needs_approval())
        });
        // A primary chat can receive its first message in a split pane
        // without changing any tickets. Prefer the open chat's header.
        let chats = sessions
            .chats
            .as_ref()
            .map_or(&[][..], |c| c.rows.as_slice());
        let views: Vec<_> = chats
            .iter()
            .map(|s| self.notification_chat(s.id, cx))
            .collect();
        let bots = chats.iter().zip(&views).map(|(summary, view)| {
            let chat = view.as_ref().map(|v| v.peek(cx));
            (
                chat.map_or(summary, |v| &v.summary),
                chat.is_some_and(Conversation::responding),
                chat.is_some_and(Conversation::needs_approval),
            )
        });
        for (s, busy, waiting) in ordinary.chain(bots) {
            if (!s.has_messages && !busy && self.directory.assignment(s.id).is_none())
                || self.deleting.contains(&s.id)
                || f.provider
                    .as_ref()
                    .is_some_and(|value| *value != s.provider)
            {
                continue;
            }
            let ticket = tickets.get(&s.id).copied();
            let owner = ticket
                .map(|(_, ws)| ws.bot.as_str())
                .or_else(|| owners.get(&s.id).copied());
            if f.owner
                .as_deref()
                .is_some_and(|who| who != owner.unwrap_or(""))
            {
                continue;
            }
            // The user’s own session belongs with the team whose folder it is in.
            let team = match (owner, roster) {
                (Some(owner), Some(roster)) => match (ticket, roster.get(owner)) {
                    (Some((ticket, _)), None) => ticket.team.as_deref(),
                    _ => roster.team_id(owner),
                },
                (None, Some(roster)) if f.team.is_some() => {
                    match roster.team_for_path(std::path::Path::new(&s.cwd)) {
                        Some(team) => team,
                        None => continue,
                    }
                }
                _ => None,
            };
            if !f.in_team(team) {
                continue;
            }
            if !f.search([
                s.title.as_str(),
                s.cwd.as_str(),
                ticket.map_or("", |(t, _)| &t.id),
                ticket.map_or("", |(t, _)| &t.title),
            ]) {
                continue;
            }
            rows.push((s, busy, waiting, owner, ticket, team));
        }
        if rows.is_empty() {
            return overview::empty(
                "No matching sessions",
                "Start a conversation or adjust your filters.",
            );
        }
        // The unique session ID breaks ties, so no stable-sort buffer is needed.
        rows.sort_unstable_by_key(|(s, busy, waiting, ..)| {
            std::cmp::Reverse((*waiting, *busy, s.updated_at, s.id))
        });
        let (skip, controls) = self.work_page_controls(rows.len(), true, cx);
        column(2.)
            .children(rows.into_iter().skip(skip).take(PAGE).map(
                |(s, busy, waiting, owner, ticket, team)| {
                    let id = s.id;
                    let name =
                        owner.map_or_else(|| "You".to_string(), |id| self.work_actor(id, cx));
                    let status = if waiting {
                        "Needs input"
                    } else if busy {
                        "Working"
                    } else if let Some(assignment) = self.directory.assignment(id) {
                        assignment.label()
                    } else {
                        ticket.map_or("Idle", |(_, ws)| ws.state.as_str())
                    };
                    let mut label =
                        format!("{name} · {} · {status}", Kind::from_id(&s.provider).label());
                    if let Some(team) = owner.and_then(|_| self.team_tag(team, cx)) {
                        label = format!("{team} · {label}");
                    }
                    if let Some(reason) = ticket
                        .filter(|_| status == "Queued")
                        .and_then(|(t, _)| t.waiting_on(&data.tickets))
                    {
                        label.push_str(&format!(" · {reason}"));
                    }
                    let selector = format!("sessions-row-{id}");
                    let open = button(
                        SharedString::from(selector.clone()),
                        format!("{} · {label}", s.title),
                        true,
                    )
                    .debug_selector(move || selector.clone())
                    .map(list_row)
                    .flex_1()
                    .child(provider_icon(&s.provider, 16.))
                    .child(
                        column(3.)
                            .flex_1()
                            .child(heading(s.title.clone()).truncate())
                            .child(quiet(label).truncate()),
                    )
                    .child(quiet(vorkspace_core::time::relative(
                        s.updated_at,
                        vorkspace_core::time::now_ms(),
                    )))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.work_session(id, window, cx)),
                    );
                    row().child(open).when_some(ticket, |d, (t, _)| {
                        let target = t.id.clone();
                        d.child(
                            chip(format!("sessions-task-{id}"), target.clone(), true)
                                .aria_label(format!("Open task {target}"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_work_ticket(target.clone(), window, cx);
                                })),
                        )
                    })
                },
            ))
            .children(controls)
    }
}
