//! The session index holds only metadata. Transcripts load on demand.
use super::*;
use crate::conversation::{Assignment, AssignmentState};
use vorkspace_core::store::SessionSidebarMetadata;

#[derive(Clone, PartialEq)]
pub(super) struct SessionRecord {
    pub summary: Session,
    pub draft: bool,
}

#[derive(Default)]
pub(super) struct SessionDirectory {
    rows: HashMap<i64, SessionRecord>,
    order: Vec<i64>,
    assignments: HashMap<i64, Assignment>,
}

impl SessionDirectory {
    pub(super) fn new(
        sessions: &[Session],
        metadata: &SessionSidebarMetadata,
        internal: &HashSet<i64>,
    ) -> Self {
        let mut directory = Self::default();
        for summary in sessions.iter().filter(|row| !internal.contains(&row.id)) {
            directory.order.push(summary.id);
            directory.set(summary.clone(), metadata.drafts.contains(&summary.id));
        }
        directory
    }

    pub(super) fn ordered(&self) -> &[i64] {
        &self.order
    }

    pub(super) fn assignment(&self, id: i64) -> Option<&Assignment> {
        self.assignments.get(&id)
    }

    #[cfg(test)]
    pub(super) fn summaries(&self) -> impl ExactSizeIterator<Item = &Session> {
        self.rows.values().map(|row| &row.summary)
    }

    pub(super) fn get(&self, id: i64) -> Option<&SessionRecord> {
        self.rows.get(&id)
    }

    pub(super) fn set(&mut self, summary: Session, draft: bool) {
        self.rows
            .insert(summary.id, SessionRecord { summary, draft });
    }

    pub(super) fn edit(&mut self, id: i64, edit: impl FnOnce(&mut SessionRecord)) {
        if let Some(record) = self.rows.get_mut(&id) {
            edit(record);
        }
    }

    pub(super) fn track(&mut self, id: i64) {
        if !self.order.contains(&id) {
            self.order.push(id);
        }
    }

    pub(super) fn promote(&mut self, id: i64) {
        self.order.retain(|&other| other != id);
        self.order.insert(0, id);
    }

    pub(super) fn remove(&mut self, ids: &HashSet<i64>) {
        for id in ids {
            self.rows.remove(id);
            self.assignments.remove(id);
        }
        self.order.retain(|id| !ids.contains(id));
    }
}

impl Shell {
    /// A queued session is already reserved even if its first turn has not
    /// started. Publish changes to open views without loading any histories.
    pub(super) fn sync_session_assignments(&mut self, cx: &mut Context<Self>) {
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        let Some(roster) = shared.committed() else {
            return;
        };
        let paused = shared.work_queue_paused();
        let next = roster
            .bots
            .iter()
            .flat_map(|bot| {
                bot.tasks.iter().filter_map(move |task| {
                    Assignment::from_task(task, bot, paused).map(|info| (task.session, info))
                })
            })
            .collect::<HashMap<_, _>>();
        self.install_session_assignments(next, cx);
    }

    fn install_session_assignments(
        &mut self,
        next: HashMap<i64, Assignment>,
        cx: &mut Context<Self>,
    ) {
        if next == self.directory.assignments {
            return;
        }
        self.directory.assignments = next;
        let mut released = false;
        for (&id, view) in &self.sessions {
            let assignment = self.directory.assignment(id);
            let previous = view.peek(cx).assignment.as_ref();
            if previous != assignment {
                released |= previous.is_some_and(|a| a.state == AssignmentState::Running);
                view.update(cx, |chat, cx| {
                    chat.assignment = assignment.cloned();
                    cx.notify();
                });
            }
        }
        // Settlement can arrive before the reservation is released. Return
        // its history to the inactive budget even if the user never navigates.
        if released {
            self.session_history.trim(&self.sessions, cx);
        }
        self.invalidate_chrome(cx);
        cx.notify();
    }

    pub(super) fn session_summary<'a>(&'a self, id: i64, cx: &'a App) -> Option<&'a Session> {
        self.directory
            .get(id)
            .map(|record| &record.summary)
            .or_else(|| self.sessions.get(&id).map(|view| &view.read(cx).summary))
    }

    pub(super) fn has_session(&self, id: i64, cx: &App) -> bool {
        self.session_summary(id, cx).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assignment(state: AssignmentState) -> Assignment {
        Assignment {
            owner: "Mira".into(),
            ticket: Some("T-23".into()),
            state,
        }
    }

    #[test]
    fn a_background_follow_up_survives_history_trim_until_dispatch_finishes() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, _, active) = crate::shell::tests::window(cx);
        let ids = window
            .update(cx, |shell, _, cx| {
                let mut ids = Vec::new();
                for i in 0..6 {
                    let mut summary = locked(&shell.store)
                        .unwrap()
                        .create("codex", "/work/cache")
                        .unwrap();
                    let id = summary.id;
                    locked(&shell.store)
                        .unwrap()
                        .write_rows(
                            id,
                            0,
                            &[vorkspace_core::transcript::Row {
                                role: "assistant".into(),
                                text: format!("Checked step {i}"),
                                first: true,
                                sent_at: None,
                            }],
                        )
                        .unwrap();
                    summary.has_messages = true;
                    shell.add(summary, cx);
                    shell.sessions[&id].update(cx, |chat, cx| chat.load(cx));
                    ids.push(id);
                }
                ids
            })
            .unwrap();
        cx.run_until_parked();
        let first = ids[0];
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.workspace.active, Some(active));
                assert!(!shell.sessions[&first].read(cx).history_loaded());
                shell.install_session_assignments(
                    HashMap::from([
                        (first, assignment(AssignmentState::Running)),
                        (ids[1], assignment(AssignmentState::Paused)),
                    ]),
                    cx,
                );
                shell.sessions[&ids[1]].update(cx, |chat, cx| chat.load(cx));
                // The first send restores the payload. Loaded triggers a trim
                // before the queue can deliver its prompt on the next attempt.
                let sent = shell.sessions[&first].update(cx, |chat, cx| {
                    chat.send_task_prompt("Check the change", "follow-up", None, cx)
                });
                assert_eq!(sent, Ok(false));
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert!(
                    shell.sessions[&first].read(cx).history_loaded(),
                    "the next delivery would start loading the same session all over again"
                );
                assert!(
                    !shell.sessions[&ids[1]].read(cx).history_loaded(),
                    "a queue hold must not pin history"
                );
                assert_eq!(shell.workspace.active, Some(active));
                shell.install_session_assignments(HashMap::new(), cx);
                assert!(
                    !shell.sessions[&first].read(cx).history_loaded(),
                    "the completed assignment must release its extra space"
                );
            })
            .unwrap();
    }

    #[test]
    fn a_queued_session_survives_navigation_and_declines_manual_turns_until_settlement() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, previous, reserved) = crate::shell::tests::same_project_window(cx);
        window
            .update(cx, |shell, w, cx| {
                let task: vorkspace_core::bot::BotTask =
                    serde_json::from_value(serde_json::json!({
                        "session":reserved,"title":"Test the merge logic","startedAt":1,"ticket":"T-23",
                        "queuedPrompt":"Run the regression tests"
                    }))
                    .unwrap();
                let owner = vorkspace_core::bot::Bot { name: "Mira".into(), ..Default::default() };
                assert_eq!(Assignment::from_task(&task, &owner, false), Some(assignment(AssignmentState::Queued)));
                assert_eq!(Assignment::from_task(&task, &owner, true), Some(assignment(AssignmentState::Paused)));
                shell.install_session_assignments(
                    HashMap::from([(reserved, assignment(AssignmentState::Queued))]),
                    cx,
                );
                shell.workspace.close(previous);
                shell.open(previous, w, cx);
                assert!(
                    shell.workspace.tab_of(reserved).is_some(),
                    "its blank pane was replaced"
                );
                assert!(shell.sidebar_session_ids(cx).contains(&reserved));
                shell.release_live_session(reserved, cx);
                shell.open(reserved, w, cx);
                let chat = shell.sessions[&reserved].clone();
                assert_eq!(chat.read(cx).assignment, Some(assignment(AssignmentState::Queued)));
                shell.delete_session(reserved, w, cx);
                assert!(!shell.deleting.contains(&reserved));
                assert!(shell.workspace.tab_of(reserved).is_some());
                shell.error = None;
                assert_eq!(shell.sessions[&previous].read(cx).assignment, None);
            })
            .unwrap();
        for phase in [
            AssignmentState::Paused,
            AssignmentState::Queued,
            AssignmentState::Running,
        ] {
            window
                .update(cx, |shell, _, cx| {
                    shell.install_session_assignments(
                        HashMap::from([(reserved, assignment(phase))]),
                        cx,
                    );
                    let view = shell.sessions[&reserved].clone();
                    view.update(cx, |chat, cx| {
                        assert_eq!(chat.assignment, Some(assignment(phase)));
                        chat.toggle_plan(cx);
                        chat.input.update(cx, |input, cx| {
                            input.set_text("/plan".into(), cx);
                            cx.emit(input::Submitted);
                        });
                    });
                })
                .unwrap();
            cx.run_until_parked();
            window
                .update(cx, |shell, _, cx| {
                    let chat = shell.sessions[&reserved].read(cx);
                    assert!(!chat.turn_in_flight());
                    assert!(!chat.settings.plan);
                    assert_eq!(chat.input.read(cx).content, "/plan");
                    assert!(!chat.summary.has_messages);
                })
                .unwrap();
        }
        window
            .update(cx, |shell, _, cx| {
                shell.install_session_assignments(HashMap::new(), cx);
                shell.sessions[&reserved].update(cx, |chat, cx| {
                    assert_eq!(chat.assignment, None);
                    chat.toggle_plan(cx);
                    assert!(chat.settings.plan);
                });
            })
            .unwrap();
    }
}
