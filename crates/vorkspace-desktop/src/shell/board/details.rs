use super::editor::Edit;
use super::overview::{Progress, priority_label};
use super::*;
use vorkspace_core::bot::RequestOrigin;
use vorkspace_core::work::Entry;

/// Keep the stored log intact. In the detail pane an immediate launch reads
/// as one event, even if another session posted progress between the two.
fn visible_log(log: &[Entry]) -> impl Iterator<Item = (usize, &Entry)> {
    let mut following = HashMap::new();
    log.iter().enumerate().rev().filter(move |(_, entry)| {
        let Some(session) = entry.session else {
            return true;
        };
        let Some(next) = following.insert(session, *entry) else {
            return true;
        };
        let Some(title) = entry.text.strip_prefix("Queued · ") else {
            return true;
        };
        !(next.actor == entry.actor
            && next.text.strip_prefix("Running · ") == Some(title)
            && next.at.checked_sub(entry.at).is_some_and(|ms| ms <= 2_000))
    })
}

impl Shell {
    pub(super) fn work_details(
        &self,
        data: &Board,
        selected: &Detail,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let work = &self.pages.board;
        let back = match work.path().nth_back(1) {
            Some(Detail::Ticket(id) | Detail::Epic(id)) => id.clone(),
            None if work.view == View::Epics => "Epics".into(),
            None => "Tasks".into(),
        };
        let breadcrumb = button("work-back", format!("Back to {back}"), true)
            .debug_selector(|| "work-back".into())
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(13.))
            .text_color(content(0.65))
            .hover(|s| s.text_color(content(1.)))
            .child(icon("chevron-left", 12.))
            .child(back)
            .on_click(cx.listener(|this, _, _, cx| {
                this.pages.board.back();
                cx.notify();
            }));
        let (id, detail) = match selected {
            Detail::Ticket(id) => (
                id,
                data.tickets
                    .iter()
                    .find(|t| &t.id == id)
                    .map(|ticket| self.ticket_detail(data, ticket, cx)),
            ),
            Detail::Epic(id) => (
                id,
                data.epics
                    .iter()
                    .find(|epic| &epic.id == id)
                    .map(|epic| self.epic_detail(data, epic, width, cx)),
            ),
        };
        column(18.)
            .child(
                row()
                    .child(breadcrumb)
                    .child(quiet(" / "))
                    .child(quiet(id.clone()))
                    .child(div().flex_1())
                    .when(detail.is_some(), |d| {
                        d.children(self.work_done_button(data, selected, cx)).child(
                            self.work_edit_button(
                                match selected {
                                    Detail::Ticket(id) => Edit::Task(id.clone()),
                                    Detail::Epic(id) => Edit::Epic(id.clone()),
                                },
                                "Edit",
                                cx,
                            ),
                        )
                    }),
            )
            .child(detail.unwrap_or_else(|| quiet("This item is no longer available.")))
    }

    /// Teammates stop at In review. The user and the main Bot accept the work.
    fn work_done_button(&self, data: &Board, selected: &Detail, cx: &Context<Self>) -> Option<Div> {
        let Detail::Ticket(id) = selected else {
            return None;
        };
        let ticket = data.tickets.iter().find(|t| t.id == *id)?;
        if ticket.status.closed() || ticket.status == Status::NeedsInput {
            return None;
        }
        let work = &self.pages.board;
        let busy = work.saving || work.read_error.is_some() || work.edit.is_some();
        let input = json!({"id": id, "revision": ticket.revision, "status": Status::Done});
        Some(
            secondary_button("work-done", "Mark this task done", false, busy)
                .debug_selector(|| "work-done".into())
                .child("Mark done")
                .when(!busy, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.save_work("tasks.update", input.clone(), cx)
                    }))
                }),
        )
    }

    fn ticket_detail(&self, data: &Board, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let owner = self.work_actor(&ticket.owner, cx);
        let mut meta = row()
            .flex_wrap()
            .gap_3()
            .child(status_mark(ticket.status))
            .child(priority_label(ticket.priority))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(self.work_bot(&ticket.owner, cx), |d, b| {
                        d.child(crate::avatar::bot_avatar(b, "idle", 16.))
                    })
                    .child(quiet(format!("Owned by {owner}"))),
            );
        if let Some(epic) = &ticket.epic {
            let label = data
                .epics
                .iter()
                .find(|e| e.id == *epic)
                .map_or_else(|| epic.clone(), |e| format!("{epic} · {}", e.title));
            let id = epic.clone();
            meta = meta.child(
                chip("work-parent-epic".into(), label, true)
                    .child(icon("chevron-right", 11.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pages.board.visit(Detail::Epic(id.clone()));
                        cx.notify();
                    })),
            );
        }
        let mut body = column(18.).child(
            column(10.)
                .child(title(ticket.title.clone()).flex_none())
                .child(meta)
                .when(!ticket.description.is_empty(), |d| {
                    d.child(body_text(ticket.description.clone()))
                })
                .when_some(ticket.origin.as_ref(), |d, origin| {
                    d.child(row().child(self.work_origin(origin, cx)))
                }),
        );
        if !ticket.criteria.is_empty() {
            body = body.child(
                section("Acceptance criteria").children(ticket.criteria.iter().map(|item| {
                    row()
                        .items_start()
                        .child(
                            div()
                                .mt(px(8.))
                                .size(px(4.))
                                .rounded_full()
                                .bg(content(0.5)),
                        )
                        .child(body_text(item.clone()).flex_1().min_w_0())
                })),
            );
        }
        if !ticket.dependencies.is_empty() {
            body = body.child(
                section("Depends on").children(ticket.dependencies.iter().map(|id| {
                    let Some(parent) = data.tickets.iter().find(|t| t.id == *id) else {
                        return quiet(format!("{id} · Unavailable"));
                    };
                    let id = id.clone();
                    let selector = format!("work-dependency-{id}");
                    button(
                        SharedString::from(selector.clone()),
                        format!("{id} · {}", parent.title),
                        true,
                    )
                    .debug_selector(move || selector.clone())
                    .map(list_row)
                    .child(quiet(id.clone()))
                    .child(heading(parent.title.clone()).flex_1().truncate())
                    .child(status_mark(parent.status))
                    .child(icon("chevron-right", 12.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pages.board.visit(Detail::Ticket(id.clone()));
                        cx.notify();
                    }))
                })),
            );
        }
        if !ticket.artifacts.is_empty() {
            body = body.child(section("Artifacts").children(
                ticket.artifacts.iter().enumerate().map(|(i, artifact)| {
                    let text = artifact.clone();
                    row()
                        .items_start()
                        .child(icon("file", 15.))
                        .child(body_text(text.clone()).flex_1().min_w_0())
                        .child(
                            crate::controls::icon_button(
                                ("work-copy-artifact", i),
                                "Copy artifact reference",
                                true,
                            )
                            .child(icon("copy", 14.))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                            }),
                        )
                }),
            ));
        }
        let sessions = section(format!("Sessions · {}", ticket.sessions.len()))
            .when(ticket.sessions.is_empty(), |d| {
                d.child(quiet("No working sessions yet."))
            })
            .children(ticket.sessions.iter().rev().map(|session| {
                let id = session.id;
                let queued = session.state == "Queued";
                let mut label = format!(
                    "{} · {} · {}",
                    self.work_actor(&session.bot, cx),
                    Kind::from_id(&session.provider).label(),
                    session.state
                );
                if let Some(reason) = ticket.waiting_on(&data.tickets).filter(|_| queued) {
                    label.push_str(&format!(" · {reason}"));
                }
                let selector = format!("work-session-{id}");
                let open = button(
                    SharedString::from(selector.clone()),
                    format!("{} · {label}", session.title),
                    true,
                )
                .debug_selector(move || selector.clone())
                .map(list_row)
                .flex_1()
                .child(provider_icon(&session.provider, 16.))
                .child(
                    column(2.)
                        .flex_1()
                        .child(heading(session.title.clone()).truncate())
                        .child(quiet(label)),
                )
                .child(icon("chevron-right", 12.))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.work_session(id, window, cx)),
                );
                row().child(open).when(queued, |d| {
                    let selector = format!("work-cancel-session-{id}");
                    d.child(
                        chip(selector, "Cancel", true)
                            .aria_label(format!("Cancel queued session {}", session.title))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_queued_session(id, cx)
                            })),
                    )
                })
            }));
        body.child(sessions).child(self.work_timeline(ticket, cx))
    }

    fn work_origin(&self, origin: &RequestOrigin, cx: &Context<Self>) -> Div {
        let origin = origin.clone();
        chip("work-origin".into(), "Original request", false)
            .child(icon("external-link", 12.))
            .on_click(
                cx.listener(move |this, _, _, cx| this.reveal_work_origin(origin.clone(), cx)),
            )
    }

    // Resolve the accepted prompt at click time. An edited or removed
    // message must never take the reader to a different request.
    fn reveal_work_origin(&mut self, origin: RequestOrigin, cx: &mut Context<Self>) {
        let session = origin.session;
        let store = self.store.clone();
        let revision = self.navigation_revision;
        let source = cx
            .background_executor()
            .spawn(async move { locked(&store)?.bot_request_prompt(&origin, 1) });
        self.pages.board.jump = Some(cx.spawn(async move |this, cx| {
            let answer = source.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.pages.board.jump = None;
                if !shell.pages.board.visible
                    || shell.pages.settings.is_some()
                    || shell.navigation_revision != revision
                {
                    return;
                }
                if let Ok(Some(found)) = answer
                    && found.session == session
                    && shell.can_open_session(session, None, cx)
                {
                    shell.pages.board.error = None;
                    shell.open_search_session(
                        session,
                        Some((found.start_row, String::new())),
                        window,
                        cx,
                    );
                } else {
                    shell.pages.board.error =
                        Some("The original request changed or is no longer available.".into());
                    cx.notify();
                }
            });
        }));
    }

    fn work_timeline(&self, ticket: &Ticket, cx: &Context<Self>) -> Div {
        let count = self.pages.board.log_count.max(PAGE);
        let loaded = self
            .pages
            .board
            .log
            .as_ref()
            .filter(|loaded| loaded.ticket == ticket.id);
        let (first, log) =
            loaded.map_or((0, &[][..]), |loaded| (loaded.from as usize, &loaded.log));
        let mut entries = visible_log(log).take(count + 1).collect::<Vec<_>>();
        let has_more = entries.len() > count || first > 0;
        entries.truncate(count);
        column(14.)
            .border_t_1()
            .border_color(content(0.09))
            .pt_4()
            .child(
                row()
                    .child(heading("Work log").flex_1())
                    .child(self.work_edit_button(Edit::Note(ticket.id.clone()), "Add note", cx)),
            )
            .when(log.is_empty(), |d| {
                d.child(quiet(if ticket.entries == 0 {
                    "No activity yet."
                } else {
                    "Loading…"
                }))
            })
            .children(entries.into_iter().map(|(i, entry)| {
                let event = activity::session_event(entry, log.get(i + 1));
                let label = chrono::DateTime::from_timestamp_millis(entry.at as i64)
                    .map(|date| {
                        date.with_timezone(&chrono::Local)
                            .format("%b %-d, %Y · %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let actor = self.work_actor(&entry.actor, cx);
                let caption = row()
                    .flex_wrap()
                    .when_some(self.work_bot(&entry.actor, cx), |d, b| {
                        d.child(crate::avatar::bot_avatar(b, "idle", 15.))
                    })
                    .child(heading(actor).text_size(px(13.)))
                    .when_some(event.as_ref(), |d, event| {
                        let color = match event.state {
                            "Failed" => danger(),
                            "Stopped" => warning(),
                            "Completed" => success(),
                            "Running" => accent_color(),
                            _ => content(0.66),
                        };
                        d.child(quiet(event.state.to_owned()).text_color(color))
                    })
                    .when_some(entry.session, |d, id| {
                        let title = event.as_ref().map_or("Open session", |e| e.title);
                        let action = event.as_ref().map_or_else(
                            || format!("Open session {id}"),
                            |e| format!("Open session {id}, {} · {}", e.title, e.state),
                        );
                        d.child(
                            chip(
                                format!("work-log-session-{}", first + i),
                                title.to_owned(),
                                false,
                            )
                            .aria_label(action)
                            .text_color(content(0.9))
                            .child(icon("chevron-right", 10.))
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.work_session(id, window, cx),
                            )),
                        )
                    })
                    .child(quiet(label));
                let text = match event {
                    Some(e) => e.preview,
                    None => Some(entry.text.clone()),
                };
                column(5.).child(caption).children(text.map(body_text))
            }))
            .when(has_more, |d| {
                d.child(
                    chip("work-older-log".into(), "Show older activity", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.pages.board.log_count += PAGE;
                            cx.notify();
                        }),
                    ),
                )
            })
    }

    fn epic_detail(&self, data: &Board, epic: &Epic, width: f32, cx: &Context<Self>) -> Div {
        let tickets = data
            .tickets
            .iter()
            .filter(|t| t.epic.as_deref() == Some(&epic.id))
            .collect::<Vec<_>>();
        column(16.)
            .child(title(epic.title.clone()).flex_none())
            .when(!epic.description.is_empty(), |d| {
                d.child(body_text(epic.description.clone()))
            })
            .when_some(epic.origin.as_ref(), |d, origin| {
                d.child(row().child(self.work_origin(origin, cx)))
            })
            .child(Progress::for_epic(data, &epic.id).render())
            .child(
                row()
                    .child(heading("Tasks").flex_1())
                    .child(self.work_create_button(Edit::NewTask(Some(epic.id.clone())), cx)),
            )
            .child(self.ticket_list(&tickets, width, cx))
    }
}

fn body_text(text: String) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(21.))
        .text_color(content(0.8))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_launch_folds_only_the_same_sessions_immediate_queue_entry() {
        let entry = |at, session, text: &str| Entry {
            at,
            session,
            actor: "river".into(),
            text: text.into(),
        };
        let log = [
            entry(0, Some(1), "Queued · Merge"),
            entry(1, Some(2), "Queued · Merge"),
            entry(2, Some(1), "Running · Merge"),
            entry(2_002, Some(2), "Running · Merge"), // A real wait.
            entry(2_003, Some(3), "Queued · Save"),
            entry(2_004, Some(3), "Stopped · Save"),
            entry(2_005, Some(3), "Running · Save"),
            entry(2_006, Some(4), "Queued · Publish"),
            entry(2_007, Some(4), "Running · Verify"),
            entry(2_008, None, "Queued · Test"),
            entry(2_009, Some(5), "Queued · Test"),
            entry(4_009, Some(5), "Running · Test"), // Inclusive boundary.
            entry(4_010, Some(6), "Queued · Test"),
        ];
        assert_eq!(
            visible_log(&log).map(|(i, _)| i).collect::<Vec<_>>(),
            [12, 11, 9, 8, 7, 6, 5, 4, 3, 2, 1]
        );
        assert_eq!(log.len(), 13);
        assert_eq!(log[0].text, "Queued · Merge");
    }
}
