//! The session index holds only metadata. Transcripts load on demand.
use super::*;
use crate::conversation::Assignment;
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

    pub(super) fn assignment(&self, id: i64) -> Option<Assignment> {
        self.assignments.get(&id).copied()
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
        let Some(roster) = self.app_core.read(cx).bot_roster.read(cx).committed() else {
            return;
        };
        let next = roster
            .bots
            .iter()
            .flat_map(|bot| &bot.tasks)
            .filter_map(|task| Assignment::from_task(task).map(|state| (task.session, state)))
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
        for (&id, view) in &self.sessions {
            let assignment = self.directory.assignment(id);
            if view.peek(cx).assignment != assignment {
                view.update(cx, |chat, cx| {
                    chat.assignment = assignment;
                    cx.notify();
                });
            }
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

    #[test]
    fn a_queued_session_survives_navigation_and_declines_manual_turns_until_settlement() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, previous, reserved) = crate::shell::tests::same_project_window(cx);
        window
            .update(cx, |shell, w, cx| {
                let task: vorkspace_core::bot::BotTask =
                    serde_json::from_value(serde_json::json!({
                        "session":reserved,"title":"Test the merge logic","startedAt":1,
                        "queuedPrompt":"Run the regression tests"
                    }))
                    .unwrap();
                assert_eq!(Assignment::from_task(&task), Some(Assignment::Queued));
                shell.install_session_assignments(
                    HashMap::from([(reserved, Assignment::Queued)]),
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
                assert_eq!(chat.read(cx).assignment, Some(Assignment::Queued));
                shell.delete_session(reserved, w, cx);
                assert!(!shell.deleting.contains(&reserved));
                assert!(shell.workspace.tab_of(reserved).is_some());
                shell.error = None;
                assert_eq!(shell.sessions[&previous].read(cx).assignment, None);
            })
            .unwrap();
        for phase in [Assignment::Queued, Assignment::Running] {
            window
                .update(cx, |shell, _, cx| {
                    shell.install_session_assignments(HashMap::from([(reserved, phase)]), cx);
                    let view = shell.sessions[&reserved].clone();
                    view.update(cx, |chat, cx| {
                        assert_eq!(chat.assignment, Some(phase));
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
