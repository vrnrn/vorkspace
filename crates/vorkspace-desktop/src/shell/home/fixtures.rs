use vorkspace_core::{
    bot::{Bot, BotTask, RequestOrigin, Roster, TaskOutcome, TaskResult},
    store::Store,
    time::now_ms,
    transcript::Row,
};

/// Use the actual roster save, acceptance and history writers. Inspection
/// must still work with a cold Bot whose chat has never been opened.
pub(in crate::shell) fn seed(store: &mut Store, project: &str, count: usize) -> (i64, i64) {
    seed_requests(store, project, count, false)
}

pub(in crate::shell) fn seed_capture(store: &mut Store, project: &str) {
    seed_requests(store, project, 2, true);
}

fn seed_requests(store: &mut Store, project: &str, count: usize, failed_build: bool) -> (i64, i64) {
    let mut roster = Roster::default();
    for (name, provider, color, shape) in [
        ("Piper", "codex", 0x6e85e8, "squircle"),
        ("Rowan", "claude", 0xc17755, "circle"),
        ("Sage", "codex", 0x51a581, "tv"),
    ] {
        let session = store.create(provider, project).unwrap().id;
        roster.bots.push(Bot {
            name: name.into(),
            color,
            shape: shape.into(),
            session_id: Some(session),
            projects: vec![project.to_owned()],
            ..Bot::default()
        });
        roster.hidden_sessions.push(session);
    }
    roster.save(store).unwrap();
    let root = roster.bots[0].session_id.unwrap();
    let mut last = 0;
    for index in 0..count {
        let title = [
            "Check the desktop build before release",
            "Investigate the resize regression",
            "Review the new keyboard shortcuts",
        ][index % 3];
        let prompt = format!("release-{index}");
        store
            .deliver_test_prompt(root, index, &prompt, title)
            .unwrap();
        let origin = RequestOrigin {
            session: root,
            message_id: prompt,
        };
        let session = store
            .create_configured(
                "codex",
                project,
                Some("Check keyboard navigation"),
                &Default::default(),
            )
            .unwrap()
            .id;
        let message = format!("check-{index}");
        store
            .deliver_test_prompt(
                session,
                0,
                &message,
                "Check keyboard navigation in both sidebar layouts.",
            )
            .unwrap();
        let (outcome, summary) = if index == 0 && failed_build {
            (
                TaskOutcome::Failed,
                "The test build failed before the keyboard checks could run.",
            )
        } else {
            (
                TaskOutcome::Done,
                "All shortcuts passed in both layouts. Keyboard focus returns to the selected task after a split closes.",
            )
        };
        store
            .write_rows(
                session,
                1,
                &[Row {
                    role: "assistant".into(),
                    text: summary.into(),
                    first: true,
                    sent_at: None,
                }],
            )
            .unwrap();
        let task = BotTask {
            ticket: None,
            queued_prompt: None,
            session,
            request_origin: Some(origin),
            title: "Check keyboard navigation".into(),
            started_at: now_ms().saturating_sub(10000),
            message_id: Some(message),
            peer_request: None,
            peer_hop: 0,
            result: Some(TaskResult {
                outcome,
                finished_at: now_ms(),
                summary: summary.into(),
                end_row: Some(2),
                history_revision: Some(store.session_history_revision(session).unwrap()),
                batch: Some(format!("report-{index}")),
                delivered: true,
            }),
        };
        roster.bots[0].tasks.push(task);
        roster.save(store).unwrap();
        last = session;
    }
    (root, last)
}
