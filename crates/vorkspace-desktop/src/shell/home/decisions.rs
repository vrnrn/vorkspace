//! Home links to the conversation that owns a request. Its rows never send
//! decisions or change the deadline of a question.
use super::*;
use crate::conversation::TurnState;
use std::collections::BTreeSet;
use vorkspace_core::process::TurnToken;

/// A provider can reuse request IDs across sessions, turns and reconnects.
/// Keep identities, never copies of the form, its answers or the command.
#[derive(PartialEq, Eq)]
struct Live {
    view: vorkui::EntityId,
    turn: TurnToken,
    questions: Vec<vorkui::EntityId>,
    approvals: Vec<String>,
}

#[derive(PartialEq, Eq)]
pub(in crate::shell) struct Attention {
    session: i64,
    owner: Option<String>,
    live: Option<Live>,
    question: Option<String>,
    hires: Vec<String>,
    reports: Vec<String>,
}

impl Attention {
    /// Ticket questions are saved as "T-123 · question". Keep only the short
    /// reference for display. The session and owner still determine routing.
    fn primary_title(&self, mut name: String) -> String {
        if let Some((key, _)) = self
            .question
            .as_deref()
            .and_then(|text| text.split_once(" · "))
            && vorkspace_core::work::is_ticket_id(key)
        {
            name.push_str(" · ");
            name.push_str(key);
        }
        name
    }

    fn summary(&self) -> String {
        let (questions, approvals) = self
            .live
            .as_ref()
            .map_or((0, 0), |live| (live.questions.len(), live.approvals.len()));
        [
            (questions + usize::from(self.question.is_some()), "question"),
            (approvals, "approval"),
            (self.hires.len(), "hiring request"),
            (self.reports.len(), "undelivered report"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" }))
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

impl Shell {
    pub(in crate::shell) fn attention(&self, session: i64, cx: &App) -> Option<Attention> {
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let roster = shared.committed();
        let primary = roster.and_then(|r| r.of_session(session));
        let owner = primary.or_else(|| {
            let roster = roster?;
            roster.of_task(session).or_else(|| {
                roster
                    .bots
                    .iter()
                    .find(|b| b.habit_sessions.contains(&session))
            })
        });
        let question = primary.and_then(|_| shared.questions().get(&session).cloned());
        let hires: Vec<_> = shared
            .team()
            .proposals
            .iter()
            .filter(|proposal| {
                proposal.source.session == session
                    && primary
                        .is_some_and(|bot| proposal.candidate.created_by.as_ref() == Some(&bot.id))
            })
            .map(|proposal| proposal.id.clone())
            .collect();
        let reports: Vec<_> = shared
            .report_retries()
            .iter()
            .filter(|retry| {
                retry.session == session && primary.is_some_and(|bot| retry.bot == bot.id)
            })
            .map(|retry| retry.attempt.clone())
            .collect();
        let live = self.notification_chat(session, cx).and_then(|view| {
            let chat = view.read(cx);
            let turn = chat.decision_turn()?;
            let (questions, approvals) = chat.pending_control_ids();
            (!questions.is_empty() || !approvals.is_empty()).then_some(Live {
                view: view.entity_id(),
                turn,
                questions,
                approvals,
            })
        });
        (live.is_some() || question.is_some() || !hires.is_empty() || !reports.is_empty()).then(
            || Attention {
                session,
                owner: owner.map(|bot| bot.id.clone()),
                live,
                question,
                hires,
                reports,
            },
        )
    }

    pub(in crate::shell) fn open_attention(
        &mut self,
        row: &Attention,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.active.is_some() || self.pages.settings.is_some() {
            return;
        }
        if self.attention(row.session, cx).as_ref() != Some(row) {
            self.pages.home.feedback = Some("This request changed. Check the list again.");
            cx.notify();
            return;
        }
        self.pages.home.feedback = None;
        self.home_chat(row.session, window, cx);
        if self.pages.home.feedback.is_none()
            && let Some(live) = &row.live
            && let Some(view) = self.notification_chat(row.session, cx)
            && view.entity_id() == live.view
            && view.read(cx).decision_turn().as_ref() == Some(&live.turn)
        {
            view.update(cx, |chat, cx| chat.reveal_decision(window, cx));
        }
    }

    /// Saved Bot decisions can outlive their live provider and the chat view.
    fn attention_sessions(&self, cx: &App) -> BTreeSet<i64> {
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let mut sessions = self.notification_state.pending_input_sessions.clone();
        sessions.extend(shared.questions().keys().copied());
        sessions.extend(shared.report_retries().iter().map(|r| r.session));
        sessions.extend(shared.team().proposals.iter().map(|p| p.source.session));
        sessions
    }

    pub(super) fn inbox(&mut self, cx: &mut Context<Self>) -> Div {
        let focus = self
            .pages
            .home
            .inbox_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let mut unavailable = shared.committed().is_none();
        let mut rows = Vec::new();
        for session in self.attention_sessions(cx) {
            let view = self.notification_chat(session, cx);
            let chat = view.as_ref().map(|v| v.read(cx));
            let Some(row) = self.attention(session, cx) else {
                if let Some(chat) = chat.filter(|chat| chat.turn_state() == TurnState::Reconnecting)
                {
                    rows.push(
                        quiet(format!("{} · Reconnecting…", chat.display_title()))
                            .truncate()
                            .debug_selector(|| "home-reconnecting".into()),
                    );
                } else {
                    unavailable = true;
                }
                continue;
            };
            let bot = row
                .owner
                .as_deref()
                .and_then(|id| shared.committed()?.get(id));
            let title = chat.map(|chat| chat.display_title()).unwrap_or_default();
            let source = match bot {
                Some(bot) if bot.session_id == Some(session) => row.primary_title(bot.label()),
                Some(bot) if bot.habit_sessions.contains(&session) => {
                    format!("{} · Habit · {title}", bot.label())
                }
                Some(bot) => {
                    let task = bot.tasks.iter().find(|s| s.session == session);
                    let ticket = task
                        .and_then(|s| s.ticket.as_deref())
                        .map(|id| format!(" · {id}"))
                        .unwrap_or_default();
                    let task_title = task
                        .map(|s| s.title.trim())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&title);
                    format!("{}{ticket} · {task_title}", bot.label())
                }
                None => match chat {
                    Some(chat) if !chat.summary.cwd.is_empty() => {
                        format!("{title} · {}", project_name(&chat.summary.cwd))
                    }
                    Some(_) => title,
                    None => {
                        unavailable = true;
                        continue;
                    }
                },
            };
            let avatar = bot
                .map(|bot| crate::avatar::bot_avatar(bot, "needs-you", 22.))
                .unwrap_or_else(|| {
                    icon("message-square", 16.)
                        .text_color(content(0.7))
                        .into_any_element()
                });
            let mut summary = row.summary();
            if let Some(team) = bot.and_then(|bot| self.bot_team_tag(&bot.id, cx)) {
                summary = format!("{summary} · {team}");
            }
            let key = format!("home-attention-{session}");
            rows.push(
                button(
                    SharedString::from(key.clone()),
                    format!("Open {source}, {summary}"),
                    true,
                )
                .debug_selector(move || key.clone())
                .map(list_row)
                .border_t_1()
                .border_color(content(0.055))
                .child(avatar)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(source),
                        )
                        .child(quiet(summary).flex_shrink_0().truncate()),
                )
                .child(icon("chevron-right", 12.).text_color(content(0.5)))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.open_attention(&row, window, cx)),
                ),
            );
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(section_header("Needs you", Some(self.pending_home_count())))
            .track_focus(&focus)
            .role(Role::Group)
            .aria_label("Needs you")
            .debug_selector(|| "home-inbox".into())
            .when_some(self.pages.home.feedback, |d, message| {
                d.child(quiet(message).text_color(warning()))
            })
            .when(unavailable, |d| {
                d.child(
                    quiet("Some conversations are unavailable.")
                        .debug_selector(|| "home-unavailable".into())
                        .text_color(warning()),
                )
            })
            .when(rows.is_empty() && !unavailable, |d| {
                d.child(
                    div()
                        .debug_selector(|| "home-clear".into())
                        .flex()
                        .items_center()
                        .gap_2()
                        .py(px(14.))
                        .px_1()
                        .rounded(px(radius::CONTROL))
                        .child(icon("check-circle", 16.).text_color(content(0.55)))
                        .child(quiet("No one needs your input.")),
                )
            })
            .children(rows)
            .children(self.unread_replies(cx))
    }

    /// Sessions that ended out of sight, failures first. The logo shows their
    /// colour everywhere, so Home has to say which ones it means.
    fn unread_replies(&self, cx: &mut Context<Self>) -> Option<Div> {
        const SHOWN: usize = 5;
        let ids = self.unread_sessions(cx);
        if ids.is_empty() {
            return None;
        }
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let rows = ids.iter().take(SHOWN).map(|&id| {
            let result = self.workspace.unread_outcomes[&id];
            let source = if let Some(bot) = roster.and_then(|r| r.of_session(id)) {
                bot.label()
            } else {
                let session = self.session_metadata(id, cx);
                let title = session.display_title();
                match session.summary.cwd.as_str() {
                    "" => title,
                    cwd => format!("{title} · {}", project_name(cwd)),
                }
            };
            // A session closed since then keeps its result, not its text.
            let chat = self.notification_chat(id, cx);
            let live = chat.as_ref().map(|view| view.peek(cx));
            let detail = match result {
                Completion::Failed => live.filter(|chat| chat.turn_failed()).map_or_else(
                    || vorkspace_core::transcript::INTERRUPTED_REPLY.into(),
                    |chat| chat.failure_text().to_owned(),
                ),
                Completion::Unconfirmed => result.label().to_owned(),
                Completion::Done => {
                    let reply = live.map(|chat| chat.notification_reply_body(cx));
                    let line = reply
                        .iter()
                        .flat_map(|reply| reply.lines())
                        .find(|line| !line.trim().is_empty());
                    line.map_or_else(|| "Finished".into(), |line| line.trim().to_owned())
                }
            };
            let key = format!("home-unread-{id}");
            button(
                SharedString::from(key.clone()),
                format!("Open {source}, {detail}"),
                true,
            )
            .debug_selector(move || key.clone())
            .map(list_row)
            .border_t_1()
            .border_color(content(0.055))
            .child(icon(result.icon(), 16.).text_color(result.color()))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(source),
                    )
                    .child(quiet(detail).flex_shrink_0().truncate()),
            )
            .child(icon("chevron-right", 12.).text_color(content(0.5)))
            .on_click(cx.listener(move |this, _, window, cx| this.home_chat(id, window, cx)))
        });
        let rows: Vec<_> = rows.collect();
        let more = ids.len().saturating_sub(SHOWN);
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .mt_3()
                .debug_selector(|| "home-unread".into())
                .child(section_header("To read", Some(ids.len())))
                .children(rows)
                .when(more > 0, |d| {
                    d.child(
                        page::link("home-unread-more", "View all sessions")
                            .child(format!("{more} more"))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.show_sessions(window, cx)),
                            ),
                    )
                }),
        )
    }

    /// Failures, unconfirmed results, then replies. Newest first within each group.
    pub(in crate::shell) fn unread_sessions(&self, cx: &App) -> Vec<i64> {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let mut ids: Vec<_> = self
            .workspace
            .unread_outcomes
            .keys()
            .copied()
            .filter(|id| {
                !self.deleting.contains(id)
                    && (self.has_session(*id, cx)
                        || roster.and_then(|r| r.of_session(*id)).is_some())
            })
            .collect();
        ids.sort_by_key(|id| {
            let updated = self
                .sessions
                .get(id)
                .map(|chat| chat.peek(cx).summary.updated_at)
                .or_else(|| self.directory.get(*id).map(|s| s.summary.updated_at))
                .or_else(|| {
                    self.notification_chat(*id, cx)
                        .map(|chat| chat.peek(cx).summary.updated_at)
                })
                .unwrap_or_default();
            (
                self.workspace.unread_outcomes[id],
                std::cmp::Reverse(updated),
                *id,
            )
        });
        ids
    }

    /// Requests take priority, including on a session that also has an unread result.
    pub(in crate::shell) fn show_next_waiting(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let requests = self.attention_sessions(cx);
        let mut waiting: Vec<_> = requests
            .iter()
            .copied()
            .chain(
                self.unread_sessions(cx)
                    .into_iter()
                    .filter(|id| !requests.contains(id)),
            )
            .collect();
        waiting.retain(|id| !self.notice_session_visible(*id, cx));
        // An unanswered request stays in the list. Step past it, and start
        // over once everything has had a turn.
        let stepped = &mut self.notification_state.stepped;
        let fresh = waiting.iter().find(|id| !stepped.contains(id)).copied();
        if fresh.is_none() {
            stepped.clear();
        }
        match fresh.or_else(|| waiting.first().copied()) {
            Some(id) => {
                self.notification_state.stepped.insert(id);
                self.show_notice_target(Target(id), window, cx);
            }
            None => self.announce("Nothing is waiting".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_questions_and_proposals_share_a_short_private_label() {
        let mut row = Attention {
            session: 42,
            owner: Some("bot".into()),
            live: None,
            question: Some("T-18 · Which signing identity should I use?".into()),
            hires: vec!["a".into(), "b".into()],
            reports: vec!["attempt".into()],
        };
        assert_eq!(row.primary_title("Chief".into()), "Chief · T-18");
        assert_eq!(
            row.summary(),
            "1 question · 2 hiring requests · 1 undelivered report"
        );
        row.question = Some("T-secret · private question".into());
        assert_eq!(row.primary_title("Chief".into()), "Chief");
    }
}
