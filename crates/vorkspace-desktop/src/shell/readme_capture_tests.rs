//! The README's pictures: the real window over made-up work.
use super::*;
use serde_json::{Value, json};
use vorkspace_core::{
    bot::{BotTask, Roster, TaskOutcome, TaskResult},
    store::Store,
    time::now_ms,
    tool::{ToolCall, ToolState},
    transcript::{Row, Transcript},
};

const PROJECT: &str = "ledger";

fn step(transcript: &mut Transcript, name: &str, input: Value, output: &str) {
    transcript.begin("tool");
    let id = format!("step-{}", transcript.rows.len());
    transcript.rows.last_mut().unwrap().text = serde_json::to_string(&ToolCall {
        id,
        name: name.into(),
        input: input.to_string(),
        output: output.into(),
        state: ToolState::Completed,
        display: None,
    })
    .unwrap();
}

fn say(transcript: &mut Transcript, role: &str, text: &str) {
    transcript.begin(role);
    transcript.append(text);
}

fn work(project: &str) -> Vec<Row> {
    let file = |name: &str| format!("{project}/{name}");
    let mut t = Transcript::default();
    say(
        &mut t,
        "user",
        "Find out why the CSV export drops the last row, then fix it.",
    );
    step(
        &mut t,
        "Read",
        json!({"file_path":file("src/export.rs")}),
        "",
    );
    step(
        &mut t,
        "Grep",
        json!({"pattern":"write_record"}),
        "src/export.rs:41",
    );
    say(
        &mut t,
        "assistant",
        "The writer is dropped before its buffer is flushed, so the last row never reaches the disk. I’ll flush it and report a failure instead of hiding it.",
    );
    step(
        &mut t,
        "Edit",
        json!({"file_path":file("src/export.rs"),"old_string":"    Ok(())","new_string":"    writer.flush()?;\n    Ok(())"}),
        "",
    );
    step(
        &mut t,
        "Bash",
        json!({"command":"cargo test export"}),
        "test result: ok. 12 passed",
    );
    say(
        &mut t,
        "assistant",
        "Fixed. Every row is there now, and a failed write shows an error.\n\n```rust\nfor row in rows {\n    writer.write_record(row)?;\n}\nwriter.flush()?;\n```\n\nI added a test that exports one row, 1,000 rows and none at all. All 12 export tests pass.",
    );
    t.rows
}

fn create(db: &Store, provider: &str, title: &str, project: &str) -> i64 {
    let model = if provider == "claude" {
        "claude-opus-5-6"
    } else {
        "gpt-6-sol"
    };
    let settings = vorkspace_core::agent::Settings {
        model: Some(model.into()),
        ..Default::default()
    };
    db.create_configured(provider, project, Some(title), &settings)
        .unwrap()
        .id
}

#[test]
#[ignore = "Requires Metal and VORKSPACE_README_CAPTURE_DIR"]
fn readme_capture() {
    let output =
        std::path::PathBuf::from(std::env::var_os("VORKSPACE_README_CAPTURE_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let scratch = tempfile::tempdir().unwrap();
    let folder = scratch.path().canonicalize().unwrap().join(PROJECT);
    std::fs::create_dir(&folder).unwrap();
    let project = folder.to_str().unwrap();
    let mut db = Store::test(&scratch.path().join("readme.sqlite")).unwrap();
    db.initialize_main_bot(Some(project)).unwrap();
    let mut roster = Roster::load(&db).unwrap();
    let chief = roster.bots[0].id.clone();
    let chat = create(&db, "claude", "Chief", project);
    roster.bots[0].session_id = Some(chat);
    roster.hidden_sessions.push(chat);
    let mut team = vec![];
    for (name, color, shape) in [
        ("Rowan", 0xc17755, "circle"),
        ("Sage", 0x51a581, "tv"),
        ("Piper", 0x6e85e8, "squircle"),
    ] {
        let mut bot = roster.draft();
        (bot.name, bot.color, bot.shape) = (name.into(), color, shape.into());
        team.push(roster.create(bot).unwrap().id.clone());
    }
    roster.save(&db).unwrap();

    db.edit_work("epics.create", &json!({"title":"Ledger 1.4"}))
        .unwrap();
    for (title, owner, status, priority) in [
        (
            "Keep the last row in CSV exports",
            &chief,
            "in-review",
            "high",
        ),
        (
            "Try to break the new export",
            &team[1],
            "in-progress",
            "high",
        ),
        ("Write the release note", &team[2], "todo", "normal"),
        (
            "Import bank statements as PDF",
            &team[0],
            "in-progress",
            "normal",
        ),
        ("Show totals in the sidebar", &team[0], "todo", "low"),
        (
            "Remember the last export folder",
            &team[0],
            "done",
            "normal",
        ),
        (
            "Check dates in other time zones",
            &team[1],
            "done",
            "normal",
        ),
        (
            "Pick an accent for overdue bills",
            &chief,
            "blocked",
            "normal",
        ),
    ] {
        let (_, id) = db
            .edit_work_item(
                "tasks.create",
                &json!({"title":title,"owner":owner,"epic":"E-1","priority":priority}),
            )
            .unwrap();
        db.edit_work("tasks.update", &json!({"id":id,"status":status}))
            .unwrap();
    }

    let mut sessions = vec![];
    for (provider, title, summary, seconds) in [
        (
            "claude",
            "Fix the last row",
            "Fixed in export.rs. All 12 export tests pass.",
            94,
        ),
        (
            "codex",
            "Test odd files",
            "Empty files, emoji and 1,000 rows all export correctly.",
            61,
        ),
    ] {
        let id = create(&db, provider, title, project);
        db.write_rows(id, 0, &work(project)).unwrap();
        let now = now_ms();
        roster.get_mut(&chief).unwrap().tasks.push(BotTask {
            ticket: Some("T-1".into()),
            session: id,
            title: title.into(),
            started_at: now - seconds * 1000,
            request_origin: None,
            queued_prompt: None,
            message_id: None,
            peer_request: None,
            peer_hop: 0,
            result: Some(TaskResult {
                outcome: TaskOutcome::Done,
                finished_at: now,
                summary: summary.into(),
                end_row: None,
                history_revision: None,
                batch: None,
                delivered: true,
            }),
        });
        sessions.push((id, title));
    }
    roster.save(&db).unwrap();
    let card = |(id, title): (i64, &str)| {
        json!({"id":format!("card-{id}"),"type":"task","session":id,"ticket":"T-1","title":title})
            .to_string()
    };
    let mut t = Transcript::default();
    say(
        &mut t,
        "user",
        "The CSV export loses the last row. Can you fix it?",
    );
    say(
        &mut t,
        "assistant",
        "Yes. One session will find the cause and fix it, and a second will try to break the fix. You can keep talking to me while they work.",
    );
    for session in sessions.clone() {
        t.begin("bot-card");
        t.rows.last_mut().unwrap().text = card(session);
    }
    say(
        &mut t,
        "assistant",
        "It’s fixed. The last row was still in memory when the file closed. Empty files, emoji and 1,000 rows all came out right.\n\n**T-1** is ready for you to check.",
    );
    db.write_rows(chat, 0, &t.rows).unwrap();

    let summaries = db.sessions().unwrap();
    let mut state = Workspace {
        main_bot: Some(chief.clone()),
        project: project.into(),
        ..Workspace::default()
    };
    state.add_project(project);
    state.task_panel_open = false;
    state.sidebar_visible = false;
    let saved = serde_json::to_string(&state).unwrap();
    let cwd = project.to_owned();
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    let window = cx
        .open_window(vorkui::size(px(1180.), px(760.)), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(Arc::new(Mutex::new(db)), summaries, cwd, Some(saved), cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    let fixed = sessions[0].0;
    window
        .update(&mut cx, |shell, window, cx| {
            let bots = shell.bot_manager();
            bots.update(cx, |bots, cx| bots.open(&chief, window, cx));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |shell, window, cx| {
            let chat = shell.workspace.active.unwrap();
            shell.open(fixed, window, cx);
            shell.workspace.place(fixed, chat, Edge::Right);
            shell.open(chat, window, cx);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(&mut cx, |shell, _, cx| {
            let transcript = shell.sessions[&fixed].read(cx).transcript.clone();
            transcript.update(cx, |view, cx| view.open_work(1, cx));
        })
        .unwrap();
    for name in ["team", "tasks"] {
        if name == "tasks" {
            cx.simulate_window_resize(window.into(), vorkui::size(px(1180.), px(520.)));
            window
                .update(&mut cx, |shell, window, cx| {
                    shell.show_board(None, window, cx)
                })
                .unwrap();
            cx.run_until_parked();
            let visual = &mut vorkui::VisualTestContext::from_window(window.into(), &mut cx);
            let board = visual.debug_bounds("work-view-Board").unwrap();
            visual.simulate_click(board.center(), Default::default());
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, &mut cx);
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
    }
}
