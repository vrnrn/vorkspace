use super::*;
use serde_json::json;
use std::{fs, time::Duration};
use vorkspace_core::{
    bot::{
        files::content_hash,
        habits::{Habit, Run},
    },
    schedule,
    time::now_ms,
};

fn due(root: &Path, bot: &str, now: u64) {
    habits::update(root, bot, |list| {
        list[0].next_run_at = now;
        Ok(())
    })
    .unwrap()
}

#[test]
fn a_scheduled_write_advances_the_cursor_once_and_an_external_edit_remains_due() {
    // Exercise live delivery and a closed app recovering from the exact same
    // stored turn after a newer edit, with no provider process or timers.
    for (recover, fail_metadata) in [(false, false), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap();
        let cwd = project.to_str().unwrap();
        let path = project.join("signal.txt");
        let db_path = project.join("demo.db");
        let db = Store::test(&db_path).unwrap();
        let root = vorkspace_core::store::bot_root(&db);
        let chat = db.create("codex", cwd).unwrap();
        let summary = db.create("codex", cwd).unwrap();
        let id = summary.id;
        db.share_for_test(&[cwd]).unwrap();
        let mut roster = bot::Roster::load(&db).unwrap();
        let mut owner = roster.draft();
        owner.session_id = Some(chat.id);
        owner.habit_sessions.push(id);
        owner.name = "Chief".into();
        let owner = roster.create(owner).unwrap().clone();
        roster.save(&db).unwrap();
        let bot = &owner.id;
        let store = Arc::new(Mutex::new(db));
        let now = now_ms() - 1000;
        fs::write(&path, "A").unwrap();
        let mut habit = Habit::new(
            "Signal".into(),
            "Append a note".into(),
            Default::default(),
            now,
        )
        .unwrap();
        habit.next_run_at = now;
        habit.only_when_changed = Some(FileChange::new(cwd.into(), "signal.txt".into()).unwrap());
        let habit = habits::add(&root, bot, habit).unwrap();
        let scan = |store: &Database, at| schedule::scan(store, &root, vec![bot.clone()], at);
        assert!(scan(&store, now).claim.is_none());
        fs::write(&path, "B").unwrap();
        due(&root, bot, now);
        let (_, claimed) = scan(&store, now).claim.unwrap();
        assert_eq!(claimed.id, habit.id);
        schedule::bind_session(&root, bot, &habit.id, now, id).unwrap();

        let key = habit.submission_id(id, now);
        let (tx, rx) = async_channel::unbounded();
        let mut turn = RunningTurn::new(
            TurnInput {
                summary,
                settings: Settings {
                    bot: Some(owner.launch_context(root.clone(), project.join("unused"))),
                    internal_message: true,
                    habit_run_id: Some(key.clone()),
                    ..Default::default()
                },
                prompt: "Append a note".into(),
                compact: false,
                message_id: key,
            },
            store.clone(),
            Arc::new(AtomicBool::new(false)),
            tx,
        );
        let kind = turn.prepare_history().unwrap();
        let (request, _visual) = turn.prepare_request(kind, "unused".into()).unwrap();
        turn.submissions.claim().unwrap();
        turn.record_prompt(&request.settings, None).unwrap();
        let mut tool = ToolCall::new("a", "commandExecution");
        // The CLI can emit both notifications after a fast shell write, even
        // when reporting a duration of 0 ms. Reproduce the observed 5.13 ms
        // gap independently of the speed of this machine.
        let (at, output) = if recover {
            tool.input =
                json!({"cwd":cwd,"command":["/bin/zsh","-lc","printf C > signal.txt"]}).to_string();
            (None, "C")
        } else {
            tool.input = json!({
                "cwd": cwd,
                "command": "/bin/zsh -lc \"printf '%s\\n' 'index checked' >> signal.txt\ncat signal.txt\"",
                "durationMs": 0,
                "exitCode": 0,
            }).to_string();
            (Some(now + 500), "B\nindex checked\n")
        };
        turn.habit_edits
            .as_mut()
            .unwrap()
            .observe(&tool, &request.cwd, at);
        let started = tool.clone();
        fs::write(&path, output).unwrap();
        if let Some(at) = at {
            let modified =
                UNIX_EPOCH + Duration::from_millis(at - 6) + Duration::from_nanos(866_477);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        }
        tool.state = ToolState::Completed;
        turn.habit_edits
            .as_mut()
            .unwrap()
            .observe(&tool, &request.cwd, at);
        let text = if recover {
            "Updated the signal"
        } else {
            "NOTHING_TO_REPORT"
        };
        // Both updates reach the transcript together after the write.
        turn.events(
            vec![
                Event::Tool(Box::new(started)),
                Event::Tool(Box::new(tool)),
                Event::Text(text.into()),
                Event::Done,
            ],
            kind,
            None,
        )
        .unwrap();
        if fail_metadata {
            // All transcript rows committed. A fresh writer points past the
            // accepted prompt, so only saving the final turn metadata fails.
            assert!(!turn.pending.unsaved_rows());
            assert_eq!(
                turn.habit_edits
                    .as_ref()
                    .unwrap()
                    .output(&store, now_ms())
                    .unwrap()
                    .digest,
                content_hash(output)
            );
            turn.pending.writer = Some(locked(&store).unwrap().start_turn_history(id).unwrap());
        }
        turn.finish(Ok(()));
        let last = std::iter::from_fn(|| rx.try_recv().ok()).last().unwrap();
        let outcome = last.settlement().unwrap().outcome;
        if fail_metadata {
            assert_eq!(outcome, TurnOutcome::Failed);
            assert!(last.status.contains("Saving turn metadata failed"));
            let (receipt, _) = locked(&store)
                .unwrap()
                .local_submission_by_message(id, &habit.submission_id(id, now))
                .unwrap()
                .unwrap();
            assert_eq!(receipt.outcome.as_deref(), Some("interrupted"));
            drop(store);
            let reopened = Arc::new(Mutex::new(Store::open_existing(&db_path).unwrap()));
            let result = scan(&reopened, now);
            assert!(result.error.is_none(), "{:?}", result.error);
            assert_eq!(result.recovered.len(), 1);
            assert_eq!(result.recovered[0].2.outcome, "failed");
            let saved = habits::load(&root, bot).unwrap().remove(0);
            let condition = saved.only_when_changed.unwrap();
            assert_eq!(condition.handled, 0);
            assert_eq!(condition.baseline.unwrap().digest, content_hash("A"));
            assert_eq!(condition.pending.unwrap().digest, content_hash("B"));
            assert!(condition.blocked.is_some());
            due(&root, bot, now);
            assert!(scan(&reopened, now).claim.is_none());
            continue;
        }
        assert_eq!(outcome, TurnOutcome::Completed);
        let store = if recover {
            drop(store);
            fs::write(&path, "D").unwrap();
            let reopened = Arc::new(Mutex::new(Store::open_existing(&db_path).unwrap()));
            let result = scan(&reopened, now);
            assert!(result.error.is_none(), "{:?}", result.error);
            assert_eq!(result.recovered.len(), 1);
            assert_eq!(result.recovered[0].2.report.as_deref(), Some(text));
            reopened
        } else {
            schedule::finish(
                &store,
                &root,
                bot,
                &habit.id,
                Run::settled(now, now_ms(), true, None, None),
            )
            .unwrap();
            store
        };
        let saved = habits::load(&root, bot).unwrap().remove(0);
        let condition = saved.only_when_changed.unwrap();
        assert_eq!(condition.handled, 1);
        assert!(condition.pending.is_none() && condition.in_flight.is_none());
        assert_eq!(condition.baseline.unwrap().digest, content_hash(output));
        if !recover {
            due(&root, bot, now);
            assert!(
                scan(&store, now).claim.is_none(),
                "own output cannot trigger the next run"
            );
            fs::write(&path, "B").unwrap();
        }
        due(&root, bot, now);
        let (_, later) = scan(&store, now)
            .claim
            .expect("a later edit, including a revert, must trigger");
        assert_eq!(
            later.only_when_changed.unwrap().in_flight.unwrap().digest,
            content_hash(if recover { "D" } else { "B" })
        );
    }
}

fn tracking() -> Edits {
    let mut condition = FileChange::new("/work".into(), "signal.txt".into()).unwrap();
    condition.in_flight = Some(FileSnapshot {
        digest: content_hash("B"),
        bytes: 1,
        observed_at: 1,
    });
    Edits {
        condition,
        started: HashMap::new(),
        writes: Vec::new(),
    }
}

#[test]
fn only_matching_successful_tools_count_and_a_replay_never_extends_the_window() {
    let cwd = Path::new("/work");
    for (name, input, matches) in [
        (
            "fileChange",
            json!({"path":"first","paths":["first","/work/signal.txt"]}),
            true,
        ),
        ("Write", json!({"file_path":"/work/signal.txt"}), true),
        ("Edit", json!({"file_path":"./signal.txt"}), true),
        ("Edit", json!({"file_path":"/other/signal.txt"}), false),
        ("Read", json!({"file_path":"signal.txt"}), false),
        ("Bash", json!({"command":"printf x >> ./signal.txt"}), true),
        (
            "Bash",
            json!({"command":"cat signal.txt > other.txt"}),
            false,
        ),
        ("Bash", json!({"command":"cat signal.txt"}), false),
        (
            "Bash",
            json!({"command":"test -e signal.txt || printf default > signal.txt"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"test ! -f signal.txt && printf initial > signal.txt; sleep 30; cat signal.txt"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"test ! -f signal.txt && printf initial > signal.txt && cat signal.txt\ntrue"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"if false; then printf default > signal.txt; fi"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"cat <<'EOF'\nprintf default > signal.txt\nEOF"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"cat > signal.txt <<'EOF'\nnew content\nEOF"}),
            true,
        ),
        (
            "Bash",
            json!({"command":"printf x >> signal.txt && cat signal.txt"}),
            true,
        ),
        (
            "Bash",
            json!({"command":"ls -la\ncat signal.txt\nif [ -f README ]; then cat README; fi"}),
            false,
        ),
        ("Bash", json!({"command":"printf '>> signal.txt'"}), false),
        ("Bash", json!({"command":"printf '>>' signal.txt"}), false),
        (
            "Bash",
            json!({"command":"cat signal.txt # >> signal.txt"}),
            false,
        ),
        ("Bash", json!({"command":"printf 'x;y'>>signal.txt"}), true),
        (
            "Bash",
            json!({"command":"printf x >> /other/signal.txt"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"printf x >> signal.txt.bak"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"printf x >> signal.txt","cwd":"/other"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"cd /other && printf x >> signal.txt"}),
            false,
        ),
        (
            "Bash",
            json!({"command":"cd /work && printf x >> signal.txt","cwd":"/other"}),
            true,
        ),
        ("Bash", json!({"command":"tee -a signal.txt"}), true),
        (
            "Bash",
            json!({"command":"sed -i '' s/x/y/ signal.txt"}),
            true,
        ),
        ("Bash", json!({"command":"cp signal.txt other.txt"}), false),
        ("Bash", json!({"command":"mv other.txt signal.txt"}), true),
    ] {
        for state in [
            ToolState::Completed,
            ToolState::Failed,
            ToolState::Cancelled,
        ] {
            let mut tracker = tracking();
            let mut tool = ToolCall::new("123", name);
            tool.input = input.to_string();
            tool.output = ">> signal.txt".into();
            tool.display = Some(json!({"title":"Write signal.txt"}));
            tracker.observe(&tool, cwd, Some(100));
            tool.state = state;
            tracker.observe(&tool, cwd, Some(200));
            tracker.observe(&tool, cwd, Some(500));
            let expected = (matches && tool.state == ToolState::Completed).then_some(100..=200);
            assert_eq!(tracker.writes, expected.as_slice(), "{tool:?}");
        }
    }
}

#[test]
fn a_fast_command_cannot_consume_earlier_changes_or_predate_its_claim() {
    let cwd = Path::new("/work");
    for (start, expected) in [(8, 1), (1000, 984)] {
        let mut tracker = tracking();
        let mut tool = ToolCall::new("fast", "commandExecution");
        tool.input = json!({"command":"printf x >> signal.txt && cat signal.txt","durationMs":0})
            .to_string();
        tracker.observe(&tool, cwd, Some(start));
        tool.state = ToolState::Completed;
        tracker.observe(&tool, cwd, Some(start));
        assert_eq!(tracker.writes.len(), 1);
        assert_eq!(tracker.writes[0], expected..=start);
    }
}

#[test]
fn an_unwitnessed_command_or_a_later_edit_cannot_supply_the_output() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    let path = cwd.join("signal.txt");
    let db = Store::test(&cwd.join("demo.db")).unwrap();
    db.share_for_test(&[cwd.to_str().unwrap()]).unwrap();
    let store = Arc::new(Mutex::new(db));
    let mut tracker = tracking();
    tracker.condition.project = cwd.to_str().unwrap().to_owned();
    let mut tool = ToolCall::new("replay", "commandExecution");
    tool.input = json!({"command": "printf x >> signal.txt", "durationMs":0}).to_string();
    tool.state = ToolState::Completed;
    tracker.observe(&tool, &cwd, Some(500));
    assert!(tracker.writes.is_empty());

    let mut tool = ToolCall::new("edit", "Edit");
    tracker.observe(&tool, &cwd, Some(100));
    tool.input = json!({"file_path":path}).to_string();
    tool.state = ToolState::Completed;
    tracker.observe(&tool, &cwd, Some(200));
    let write = |text, at| {
        fs::write(&path, text).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_millis(at))
            .unwrap();
    };
    write("C", 150);
    assert_eq!(
        tracker.output(&store, 500).unwrap().digest,
        content_hash("C")
    );
    locked(&store)
        .unwrap()
        .share_for_test(&[] as &[&str])
        .unwrap();
    assert!(tracker.output(&store, 500).is_none());
    locked(&store)
        .unwrap()
        .share_for_test(&[cwd.to_str().unwrap()])
        .unwrap();
    write("D", 201);
    tracker.observe(&tool, &cwd, Some(500));
    assert!(tracker.output(&store, 500).is_none());
}
