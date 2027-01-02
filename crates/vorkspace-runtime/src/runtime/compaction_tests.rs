use super::*;
use serde_json::json;
use std::{os::unix::fs::PermissionsExt, path::Path};
use vorkspace_core::{
    bot::{self, Bot, Roster},
    context::Usage,
    tool::{ToolCall, ToolState},
};

fn fixture(root: &Path) -> (Database, Session, Settings, Bot) {
    let store = Store::open_vorkspace(&root.join("sessions.db")).unwrap();
    let mut summary = store.create("codex", root.to_str().unwrap()).unwrap();
    store.share_for_test(&[root.to_str().unwrap()]).unwrap();
    store.provider_id(summary.id, "durable-bot-thread").unwrap();
    summary.provider_id = Some("durable-bot-thread".into());
    let bots = vorkspace_core::store::bot_root(&store);
    let mut roster = Roster::load(&store).unwrap();
    let mut bot = roster.draft();
    bot.name = "Ada".into();
    bot.session_id = Some(summary.id);
    let bot = roster.create(bot).unwrap().clone();
    roster.save(&store).unwrap();
    bot::files::save(
        &bots,
        &bot.id,
        "SOUL.md",
        "Respect the assigned scope.",
        None,
    )
    .unwrap();
    bot::files::save(&bots, &bot.id, "MEMORY.md", "Prefer small patches.", None).unwrap();
    let settings = Settings {
        bot: Some(bot.launch_context(bots, root.join("vorkspace"))),
        ..Default::default()
    };
    (Arc::new(Mutex::new(store)), summary, settings, bot)
}

#[test]
fn failed_compaction_keeps_provider_diagnostics_out_of_the_transcript() {
    let directory = tempfile::tempdir().unwrap();
    let (store, summary, settings, _) = fixture(directory.path());
    let id = summary.id;
    let reason = "Traceback: /private/cli";
    let outcome = manual_compaction::run_using(
        TurnInput {
            summary,
            settings,
            compact: true,
            prompt: String::new(),
            message_id: "failed-compact".into(),
        },
        store.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
        |_| Some("mock-provider".into()),
        |_, _, emit| {
            emit(provider::SessionStep::Claim)?;
            emit(provider::SessionStep::Written)?;
            Err(reason.into())
        },
    );
    assert_eq!(outcome.result.unwrap_err(), reason);
    let saved = locked(&store).unwrap().load(id).unwrap().rows;
    let tool: ToolCall = serde_json::from_str(&saved.last().unwrap().text).unwrap();
    assert!(tool.is_compaction());
    assert_eq!(tool.state, ToolState::Failed);
    assert!(!tool.output.contains("/private/cli"));
}

#[test]
fn manual_compaction_does_not_publish_usage_after_its_binding_changes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let (store, summary, settings, bot) = fixture(root);
    let replacement_usage = Usage {
        used: 50_000,
        window: Some(100_000),
    };
    let id = summary.id;
    let owner = locked(&store).unwrap();
    let draft = json!({"text": "/compact", "cwd": summary.cwd, "attachments": [],
        "selectionStart": 8, "selectionEnd": 8});
    owner
        .save_composer_draft(id, "typed-command", &draft)
        .unwrap();
    drop(owner);
    let outcome = manual_compaction::run_using(
        TurnInput {
            summary,
            settings,
            compact: true,
            prompt: String::new(),
            message_id: "typed-command".into(),
        },
        store.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| {},
        |_| Some("mock-provider".into()),
        |request, _, emit| {
            let launch = request.settings.bot.as_ref().unwrap();
            assert_eq!(launch.id, bot.id);
            assert_eq!(launch.projects, bot.projects);
            assert_eq!(request.provider_id.as_deref(), Some("durable-bot-thread"));
            assert!(request.prompt.is_empty());
            emit(provider::SessionStep::Claim)?;
            emit(provider::SessionStep::Written)?;
            let other = Store::open_vorkspace(&root.join("sessions.db")).unwrap();
            other.provider_id(id, "replacement-thread").unwrap();
            other.save_context_usage(id, &replacement_usage).unwrap();
            emit(provider::SessionStep::Events(vec![Event::Context {
                breakdown: None,
                used: Some(2000),
                window: Some(100_000),
            }]))
        },
    );
    assert!(
        outcome
            .result
            .unwrap_err()
            .contains("conversation changed during compaction")
    );
    assert!(outcome.context.is_none());
    let owner = locked(&store).unwrap();
    assert_eq!(owner.context_usage(id).unwrap(), Some(replacement_usage));
    assert!(owner.composer_draft(id).unwrap().is_none());
    assert_eq!(
        owner.local_submissions(id).unwrap()[0].outcome.as_deref(),
        Some("completed")
    );
}

fn prepare(
    store: &Database,
    summary: &Session,
    settings: &Settings,
) -> (String, BotContextReceipt) {
    let mut receipt = None;
    let prompt = turn_prompt(
        "Continue the work.".into(),
        settings,
        summary,
        summary.provider_id.as_deref(),
        &mut receipt,
        store,
    )
    .unwrap();
    (prompt, receipt.unwrap())
}

fn remember(store: &Database, summary: &Session, receipt: &BotContextReceipt) {
    locked(store)
        .unwrap()
        .save_setting(
            &format!("bot-context:{}", summary.id),
            &receipt.encode(summary.provider_id.as_deref()),
        )
        .unwrap();
}

#[test]
fn native_compaction_preserves_the_thread_and_refreshes_context_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let (store, summary, mut settings, bot) = fixture(root);
    // Finish with an old launch context and a newer, committed folder list.
    let mut current = bot.clone();
    current.name = "Compass".into();
    current.session_id = Some(summary.id);
    let primary = root.join("current").to_string_lossy().into_owned();
    current.projects = vec![primary.clone(), summary.cwd.clone()];
    settings.bot.as_mut().unwrap().projects = current.projects.clone();
    let bots = &root.join("bots");
    {
        let db = locked(&store).unwrap();
        db.share_for_test(&[&primary, &summary.cwd]).unwrap();
        let mut roster = Roster::load(&db).unwrap();
        roster.get_mut(&bot.id).unwrap().name = "Compass".into();
        roster.save(&db).unwrap();
    }
    let mut initial_pointer = summary.clone();
    initial_pointer.provider_id = None;
    bot::home::write_session(bots, &bot, &initial_pointer).unwrap();
    locked(&store)
        .unwrap()
        .save_context_usage(
            summary.id,
            &vorkspace_core::context::Usage {
                used: 95_000,
                window: Some(100_000),
            },
        )
        .unwrap();
    let (initial, receipt) = prepare(&store, &summary, &settings);
    assert!(initial.contains("Prefer small patches."));
    remember(&store, &summary, &receipt);
    let binary = root.join("mock-provider");
    std::fs::write(&binary, r#"#!/usr/bin/env python3
import json, pathlib, sys
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    value = json.loads(line)
    method = value.get('method')
    if method == 'initialize':
        send({'id': value['id'], 'result': {}})
    elif method == 'thread/start':
        raise AssertionError('Existing Bot context was discarded')
    elif method == 'thread/resume':
        assert value['params']['threadId'] == 'durable-bot-thread'
        send({'id': value['id'], 'result': {'thread': {'id': 'durable-bot-thread'}}})
    elif method == 'turn/start':
        path = pathlib.Path('received-prompts.jsonl')
        first = not path.exists()
        with path.open('a') as out:
            out.write(json.dumps(value['params']['input']) + '\n')
        send({'id': value['id'], 'result': {'turn': {'id': 'turn'}}})
        if first:
            for phase, status in [('started', 'inProgress'), ('completed', 'completed')]:
                send({'method': 'item/' + phase, 'params': {'item': {
                    'id': 'compact-1', 'type': 'contextCompaction', 'status': status}}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'answer', 'delta': 'Work preserved.'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
        break
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut saved_rows = Vec::new();
    for turn in 0..4 {
        let pointer_path = bots.join(&bot.id).join("SESSION.md");
        if turn == 2 {
            // A session-pointer write failure must not turn successful work
            // into a failed Bot delivery that could be retried.
            std::fs::remove_file(&pointer_path).unwrap();
            std::fs::create_dir(&pointer_path).unwrap();
        }
        if turn == 1 {
            // A process restart must retain both the compaction and its stale receipt.
            let db = Store::open_vorkspace(&root.join("sessions.db")).unwrap();
            db.share_for_test(&[&primary, &summary.cwd]).unwrap();
            *locked(&store).unwrap() = db;
        }
        if turn == 3 {
            bot::files::save(
                bots,
                &bot.id,
                "MEMORY.md",
                "Use the new release branch. Source: project decision.",
                None,
            )
            .unwrap();
        }
        let (tx, rx) = async_channel::bounded(64);
        let (_controls, control_rx) = std::sync::mpsc::channel();
        run_turn_using(
            TurnInput {
                compact: false,
                message_id: vorkspace_core::session::new_id(),
                summary: summary.clone(),
                prompt: format!("Work {turn}"),
                settings: settings.clone(),
            },
            control_rx,
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
            |_| Some(binary.clone()),
        );
        let updates: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        let finished = updates.last().unwrap();
        assert!(finished.finished());
        assert_eq!(finished.status, "Ready");
        assert_eq!(finished.binding, ProviderBinding::Unchanged);
        if turn == 2 {
            std::fs::remove_dir(&pointer_path).unwrap();
            bot::home::write_session(bots, &current, &summary).unwrap();
        }
        let pointer = std::fs::read_to_string(&pointer_path).unwrap();
        assert!(pointer.contains("-- durable-bot-thread"));
        assert!(pointer.contains(&format!("- {primary} (primary)")));
        assert_eq!(pointer.matches("--add-dir").count(), 2);
        let store = locked(&store).unwrap();
        assert_eq!(
            store.sessions().unwrap()[0].provider_id,
            summary.provider_id
        );
        let rows = store.load(summary.id).unwrap().rows;
        assert_eq!(&rows[..saved_rows.len()], saved_rows.as_slice());
        saved_rows = rows;
    }
    let prompts: Vec<serde_json::Value> =
        std::fs::read_to_string(root.join("received-prompts.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
    let text = |index: usize| prompts[index][0]["text"].as_str().unwrap();
    assert!(
        !text(0).contains("<soul>"),
        "95% usage must not rotate or reintroduce context"
    );
    assert!(text(1).contains("Respect the assigned scope."));
    assert!(text(1).contains("Prefer small patches."));
    assert!(text(1).contains("You are Ada, a persistent Bot"));
    assert!(text(1).contains(&format!("- {primary} (primary)")));
    assert!(
        !text(2).contains("<soul>"),
        "Unchanged context should not repeat on every turn"
    );
    assert!(text(3).contains("Use the new release branch."));
    assert!(!text(3).contains("Prefer small patches."));
    assert!(saved_rows.iter().any(|row| row.text.contains("compact-1")));
    assert_eq!(
        saved_rows
            .iter()
            .filter(|row| row.text == "Work preserved.")
            .count(),
        4
    );
}

#[test]
fn manual_and_uncertain_compactions_refresh_bot_context_without_consuming_input() {
    for state in [
        ToolState::Completed,
        ToolState::Failed,
        ToolState::Cancelled,
        ToolState::Running,
    ] {
        let directory = tempfile::tempdir().unwrap();
        let (store, summary, settings, _) = fixture(directory.path());
        let (_, receipt) = prepare(&store, &summary, &settings);
        remember(&store, &summary, &receipt);
        let draft = json!({"text":"Unsent text","cwd":summary.cwd,"selectionStart":0,"selectionEnd":0,"attachments":[]});
        let mut tool = ToolCall::new("manual-compaction-1", "contextCompaction");
        tool.state = state;
        let row = Row {
            role: "tool".into(),
            text: serde_json::to_string(&tool).unwrap(),
            first: true,
            sent_at: None,
        };
        {
            let mut store = locked(&store).unwrap();
            store
                .write_rows(summary.id, 0, std::slice::from_ref(&row))
                .unwrap();
            store
                .save_composer_draft(summary.id, "draft", &draft)
                .unwrap();
        }
        // Shared storage enriches tool presentation on save. Compare the
        // durable rows before and after preparation, including that metadata.
        let saved = locked(&store).unwrap().load(summary.id).unwrap().rows;
        let (prompt, receipt) = prepare(&store, &summary, &settings);
        assert!(prompt.contains("Respect the assigned scope."));
        assert!(prompt.contains("Prefer small patches."));
        assert!(prompt.ends_with("Continue the work."));
        remember(&store, &summary, &receipt);
        assert_eq!(prepare(&store, &summary, &settings).0, "Continue the work.");
        let store = locked(&store).unwrap();
        assert_eq!(
            store.sessions().unwrap()[0].provider_id,
            summary.provider_id
        );
        assert_eq!(store.load(summary.id).unwrap().rows, saved);
        assert_eq!(
            store.composer_draft(summary.id).unwrap().unwrap().payload,
            draft
        );
    }
}
