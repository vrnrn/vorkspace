use super::*;

#[test]
fn streamed_load_retains_rich_payloads_across_append_and_reopen() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let rich = (0..64)
        .map(|i| {
            if i % 3 == 0 {
                json!({
                    "id":format!("block-{i}"), "role":"tool",
                    "text":serde_json::to_string(&crate::tool::ToolCall{
                        input: "🙂 café 漢字\n".repeat(8_000), output:"tool output".into(),
                        ..crate::tool::ToolCall::new("call", "Bash")
                    }).unwrap(),
                    "future":{"ordinal":i},
                })
            } else {
                json!({
                    "id":format!("block-{i}"), "role":if i % 2 == 0 {"user"} else {"assistant"},
                    "text":format!("Saved message {i}: 🙂 café 漢字"),
                    "future":{"ordinal":i},
                    "turn":{"provider":"codex","model":"Saved model","model_id":"saved",
                    "provider_turn_id":format!("turn-{i}"),"duration_ms":i * 10,"started_at":123,
                    "metrics":{"inputTokens":50,"outputTokens":10}},
                })
            }
        })
        .collect::<Vec<_>>();
    for source in [Vec::new(), rich] {
        let id = store.create("codex", "/project").unwrap().id;
        let original = id;
        store.seed_blocks(id, &source).unwrap();
        let mut loaded = store.load(id).unwrap();
        assert_eq!(loaded.rows, blocks::project(&source));
        assert_eq!(
            serde_json::to_value(store.turn_receipts(id).unwrap()).unwrap(),
            serde_json::to_value(project_turns(&source).unwrap()).unwrap()
        );
        let from = loaded.begin("user");
        loaded.append("Continue the same conversation");
        store.write_rows(id, from, &loaded.rows[from..]).unwrap();
        drop(store);
        store = Store::open_vorkspace(&path).unwrap();
        assert_eq!(store.load(id).unwrap().rows, loaded.rows);
        assert_eq!(&store.read_blocks(id).unwrap()[..source.len()], &source);
        store
            .conn
            .execute(
                "UPDATE session_blocks SET block_json=json_set(block_json,'$.future.external',true)
             WHERE session_id=?1 AND position=0",
                [&original],
            )
            .unwrap();
        assert!(store
            .write_rows(id, from, &loaded.rows[from..])
            .unwrap_err()
            .contains("changed elsewhere"));
    }
}

#[test]
fn preference_only_save_never_reads_history_and_retains_extended_context() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("claude", "/project").unwrap().id;
    let original = id;
    store
        .seed_blocks(
            id,
            &[json!({"id":"reply","role":"assistant","text":"body"})],
        )
        .unwrap();
    store
        .conn
        .execute(
            "UPDATE session_blocks SET block_json='unavailable history' WHERE session_id=?1",
            [&original],
        )
        .unwrap();
    let mut settings = Settings {
        effort: Some("low".into()),
        long_context: Some(true),
        ..Default::default()
    };
    store.save_agent_preferences(id, &settings).unwrap();
    settings = store.agent_preferences(id).unwrap().unwrap();
    settings.effort = Some("high".into());
    store.save_agent_preferences(id, &settings).unwrap();
    let saved = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(saved.long_context, Some(true));
    assert_eq!(saved.effort.as_deref(), Some("high"));
    let history: String = store
        .conn
        .query_row(
            "SELECT block_json FROM session_blocks WHERE session_id=?1",
            [&original],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(history, "unavailable history");
}

#[test]
fn indexed_bot_saved_and_unsaved_search_results_share_global_row_indices() {
    use crate::search::{self, Scope, Target};
    use std::sync::{atomic::AtomicBool, Arc};

    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("codex", "/project").unwrap().id;
    let blocks: Vec<_> = (0..40).map(|i| json!({
        "id": format!("block-{i}"), "role": if i % 2 == 0 { "user" } else { "assistant" },
        "text": if i == 0 { "needle in old history".to_owned() } else { format!("Message {i}") }
    })).collect();
    store.replace_blocks(id, &blocks).unwrap();
    let summary = store
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap();
    let mut live = store.load(id).unwrap();
    live.begin("user");
    live.append("needle in unsaved message");
    let flag = Arc::new(AtomicBool::new(false));
    let (saved, truncated) = store.search_sessions("needle", flag.clone()).unwrap();
    assert!(!truncated);
    let local = search::messages(
        &summary,
        &live.rows,
        &search::literal("needle").unwrap(),
        &flag,
    );
    assert!(saved.iter().any(|hit| hit.target
        == Target::Message {
            session: id,
            row: 0
        }));
    assert!(!saved.iter().any(|hit| hit.target
        == Target::Message {
            session: id,
            row: 40
        }));
    let grouped = search::grouped(local.iter().chain(&saved), Scope::Conversations);
    let targets: Vec<_> = grouped.into_iter().map(|hit| hit.target).collect();
    assert_eq!(targets.len(), 2);
    assert!(targets.contains(&Target::Message {
        session: id,
        row: 0
    }));
    assert!(targets.contains(&Target::Message {
        session: id,
        row: 40
    }));
}

#[test]
fn open_uses_existing_records_and_does_not_rewrite_the_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vorkspace.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let row = store.create("codex", "/project").unwrap();
    assert!(crate::session::valid_id(row.id));
    assert_eq!(store.sessions().unwrap().len(), 1);
    drop(store);
    let original = std::fs::read(&path).unwrap();
    let store = Store::open_vorkspace(&path).unwrap();
    assert_eq!(store.sessions().unwrap()[0].id, row.id);
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

fn saved(store: &Store, blocks: Value) -> i64 {
    let session = store.create("codex", "/project").unwrap();
    let original = session.id;
    let settings = Settings {
        model: Some("model-one".into()),
        effort: Some("high".into()),
        service_tier: Some("fast".into()),
        access: crate::agent::AccessMode::AutoAcceptEdits,
        ..Default::default()
    };
    store.save_agent_preferences(session.id, &settings).unwrap();
    store.conn.execute("UPDATE sessions SET title='Original title',provider_session_id='provider-thread',created_at=100,updated_at=200 WHERE id=?1", [&original]).unwrap();
    store
        .seed_blocks(session.id, blocks.as_array().unwrap())
        .unwrap();
    session.id
}

#[test]
fn saved_model_and_effort_decode_and_round_trip_without_rewriting_the_title() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = saved(&store, json!([]));
    let settings = Settings {
        model: Some("gpt-6.1-sol".into()),
        effort: Some("xhigh".into()),
        service_tier: Some("default".into()),
        ..Default::default()
    };
    store.save_agent_preferences(id, &settings).unwrap();
    store
        .conn
        .execute("UPDATE sessions SET title='Fix sidebar' WHERE id=?1", [id])
        .unwrap();
    let mut settings = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(settings.model.as_deref(), Some("gpt-6.1-sol"));
    assert_eq!(settings.effort.as_deref(), Some("xhigh"));
    settings.effort = Some("high".into());
    store.save_agent_preferences(id, &settings).unwrap();
    let saved = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(saved.model, settings.model);
    assert_eq!(saved.effort, settings.effort);
    let (model, title, controls): (String, String, String) = store
        .conn
        .query_row(
            "SELECT model,title,preferences FROM sessions WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(model, "gpt-6.1-sol");
    assert_eq!(title, "Fix sidebar");
    let controls: Value = parse(&controls).unwrap();
    assert_eq!(controls["effort"], "high");
    assert_eq!(controls["service_tier"], "default");
}

#[test]
fn writes_are_visible_in_session_tables_and_preserve_rich_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vorkspace.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let original = json!([
        {"id":"prompt","role":"user","text":"Original 🙂","sentAt":100,
            "attachments":[{"id":"a","path":"/image.png","mimeType":"image/png","kind":"image","size":50}],
            "turn":{"provider":"codex","model_id":"model-one","model":"Model"},
            "futureMetadata":{"keep":[1,2,3]}},
        {"id":"hidden","role":"user","text":"Internal","internal":true,"unknown":"preserve"},
        {"id":"image","role":"image","text":"","image":{"path":"/generated.png","future":"keep"}},
        {"id":"tool","role":"tool","text":serde_json::to_string(&crate::tool::ToolCall{
            input:"🙂".repeat(30000),display:Some(json!({"locations":[{"path":"/source.rs"}]})),
            ..crate::tool::ToolCall::new("call", "Read")
        }).unwrap()},
        {"id":"reply","role":"assistant","text":"Original reply","opaque":{"future":true}}
    ]);
    let id = saved(&store, original.clone());
    let mut t = store.load(id).unwrap();
    let from = t.rows.len();
    t.begin("user");
    t.append("New turn");
    t.begin("assistant");
    t.append("New reply");
    store.write_rows(id, from, &t.rows[from..]).unwrap();
    let blocks = store.read_blocks(id).unwrap();
    assert_eq!(&blocks[..5], original.as_array().unwrap());
    assert_eq!(blocks[5]["role"], "user");
    assert_eq!(blocks[6]["text"], "New reply");
    t.append(" continued");
    store
        .write_rows(id, t.rows.len() - 1, &t.rows[t.rows.len() - 1..])
        .unwrap();
    let blocks = store.read_blocks(id).unwrap();
    assert_eq!(blocks[6]["text"], "New reply continued");
    assert_eq!(&blocks[..5], original.as_array().unwrap());
    store.title(id, "Renamed").unwrap();
    store.set_pinned(&[id], true).unwrap();
    let mut settings = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(settings.model.as_deref(), Some("model-one"));
    settings.effort = Some("low".into());
    store.save_agent_preferences(id, &settings).unwrap();
    let (title, pinned, controls, provider, model): (String, bool, String, String, String) = store
        .conn
        .query_row(
            "SELECT title,pinned,preferences,provider_session_id,model FROM sessions WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(title, "Renamed");
    assert!(pinned);
    assert_eq!(provider, "provider-thread");
    assert_eq!(model, "model-one");
    let controls: Value = parse(&controls).unwrap();
    assert_eq!(controls["service_tier"], "fast");
    assert_eq!(controls["effort"], "low");
    drop(store);
    let store = Store::open_vorkspace(&path).unwrap();
    assert_eq!(
        store
            .load(id)
            .unwrap()
            .rows
            .iter()
            .filter(|r| r.first && r.role == "user")
            .count(),
        2
    );
}

#[test]
fn concurrent_external_changes_are_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vorkspace.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let id = saved(&store, json!([{"id":"u","role":"user","text":"Original"}]));
    let t = store.load(id).unwrap();
    let other = Connection::open(&path).unwrap();
    let changed = json!([{"id":"u","role":"user","text":"Edited in desktop","futureField":42}]);
    other
        .execute(
            "UPDATE session_blocks SET block_json=?2 WHERE session_id=?1",
            params![id, changed[0].to_string()],
        )
        .unwrap();
    let error = store.write_rows(id, 0, &t.rows).unwrap_err();
    assert!(error.contains("changed elsewhere"));
    assert_eq!(
        store.read_blocks(id).unwrap(),
        changed.as_array().unwrap().clone()
    );
}

#[test]
fn fast_forward_append_in_another_window_allows_saving_drafts_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vorkspace.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let id = saved(&store, json!([{"id":"u","role":"user","text":"Original"}]));
    let _ = store.load(id).unwrap();
    let other = Store::open_vorkspace(&path).unwrap();
    let appended = json!([
        {"id":"u","role":"user","text":"Original"},
        {"id":"a","role":"assistant","text":"New reply from another window"}
    ]);
    other.seed_blocks(id, appended.as_array().unwrap()).unwrap();
    let payload = json!({"cwd":"/project","text":"Unsent prompt","attachments":[],"selectionStart":0,"selectionEnd":0});
    store.save_composer_draft(id, "draft", &payload).unwrap();
    let blocks = store.read_blocks(id).unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["text"], "Original");
    assert_eq!(blocks[1]["text"], "New reply from another window");
    assert!(store.draft_sessions().unwrap().contains(&id));
    let mut settings = store.agent_preferences(id).unwrap().unwrap();
    settings.effort = Some("low".into());
    store.save_agent_preferences(id, &settings).unwrap();
    drop(store);
    let store = Store::open_vorkspace(&path).unwrap();
    assert_eq!(store.read_blocks(id).unwrap(), blocks);
    assert_eq!(
        store
            .agent_preferences(id)
            .unwrap()
            .unwrap()
            .effort
            .as_deref(),
        Some("low")
    );
}

#[test]
fn configuring_the_same_provider_preserves_its_resume_id() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = saved(&store, json!([]));
    let settings = store.agent_preferences(id).unwrap().unwrap();
    store.configure_agent(id, "codex", &settings).unwrap();
    assert_eq!(
        store.sessions().unwrap()[0].provider_id.as_deref(),
        Some("provider-thread")
    );
    assert!(store.configure_agent(id, "invalid", &settings).is_err());
    assert_eq!(store.session(id).unwrap().unwrap().provider, "codex");
    store.change_provider(id, "claude").unwrap();
    assert_eq!(store.sessions().unwrap()[0].provider, "claude");
    assert!(store.sessions().unwrap()[0].provider_id.is_none());
}

#[test]
fn preference_edits_keep_turn_metadata_in_the_saved_transcript() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let blocks = json!([
        {"id":"prompt","role":"user","text":"Work","turn":{"provider":"codex","model_id":"saved","model":"Saved model"}},
        {"id":"reply","role":"assistant","text":"Done"}
    ]);
    let id = saved(&store, blocks.clone());
    let mut preferences = store.agent_preferences(id).unwrap().unwrap();
    preferences.effort = Some("high".into());
    store.save_agent_preferences(id, &preferences).unwrap();
    let saved = store.agent_preferences(id).unwrap().unwrap();
    assert_eq!(saved.effort.as_deref(), Some("high"));
    assert_eq!(store.turn_receipts(id).unwrap()[&1].model, "Saved model");
    assert_eq!(
        store.read_blocks(id).unwrap(),
        blocks.as_array().unwrap().as_slice()
    );
}

#[test]
fn local_history_load_merges_saved_receipts_and_keeps_rows_when_preferences_fail() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = saved(
        &store,
        json!([
            {"id":"prompt","role":"user","text":"Saved request","turn":{"provider_turn_id":"source-turn","duration_ms":42,"provider":"codex","model":"Saved model"}},
            {"id":"reply","role":"assistant","text":"Saved response"}
        ]),
    );
    store
        .save_agent_preferences(id, &Settings::default())
        .unwrap();
    let expected = store.turn_receipts(id).unwrap();
    let loaded = store.load_local_history(id).unwrap();
    assert_eq!(loaded.transcript.rows, store.load(id).unwrap().rows);
    assert_eq!(loaded.revision, store.session_history_revision(id).unwrap());
    let turn = &loaded.turns[&1];
    assert_eq!(turn, &expected[&1]);
    assert_eq!(turn.provider_turn_id.as_deref(), Some("source-turn"));
    assert_eq!(turn.model, "Saved model");
    assert_eq!(turn.duration_ms, Some(42));

    store
        .conn
        .execute(
            "UPDATE sessions SET preferences=json_set(preferences,'$.effort',1)",
            [],
        )
        .unwrap();
    let damaged = store.load_local_history(id).unwrap();
    assert!(damaged.settings.is_err());
    assert_eq!(damaged.turns, loaded.turns);
    assert_eq!(damaged.transcript.rows, loaded.transcript.rows);
}

#[test]
fn search_and_read_only_connections_use_the_same_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vorkspace.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let id = saved(
        &store,
        json!([{"id":"u","role":"user","text":"A searchable message"}]),
    );
    let reader = Store::read_vorkspace(store.database_path()).unwrap();
    let (hits, _) = reader
        .search_sessions(
            "searchable",
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .unwrap();
    assert!(!hits.is_empty());
    assert!(reader.title(id, "Must not write").is_err());
    store.delete(id).unwrap();
    assert_eq!(
        store
            .conn
            .query_row("SELECT count(*) FROM sessions WHERE id=?1", [id], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn saved_turn_receipts_restore_exact_model_timing_metrics_and_projected_offsets() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let source = json!([
        {"id":"hidden","role":"system","text":"","future":true},
        {"id":"first","role":"user","text":"Saved prompt","sentAt":90,
         "turn":{"started_at":100,"completed_at":9600,"duration_ms":9500,"provider_turn_id":"provider-turn",
           "provider":"claude","model_id":"actual-claude-model","model":"Saved Model",
           "metrics":{"inputTokens":100,"outputTokens":20,"cacheReadTokens":40,"cacheHitPercent":40}},
         "attachments":[{"id":"file","path":"/report.html"}]},
        {"id":"answer","role":"assistant","text":"Saved answer"},
        {"id":"second","role":"user","text":"Completion","internal":true,"turn":{"started_at":20000,"completed_at":20000,"duration_ms":0,
         "provider":"codex","model_id":"actual-model","model":"Actual Model"}},
        {"id":"reply","role":"assistant","text":"Done"},
        {"id":"unmeasured","role":"user","text":"Unknown model"},
        {"id":"unmeasured-answer","role":"assistant","text":"Old answer"}
    ]);
    let id = saved(&store, source.clone());
    let before = store.session_history_revision(id).unwrap();
    let history = store.load(id).unwrap();
    let receipts = store.turn_receipts(id).unwrap();
    let first = history
        .rows
        .iter()
        .rposition(|row| row.role == "user" && row.text == "Saved prompt")
        .unwrap()
        + 1;
    let second = history
        .rows
        .iter()
        .position(|row| row.role == "bot-system")
        .unwrap()
        + 1;
    assert!(second > 3, "attachment metadata contributes to row offsets");
    let receipt = &receipts[&first];
    assert_eq!(receipt.provider, "claude");
    assert_eq!(receipt.model, "Saved Model");
    assert_eq!(receipt.model_id.as_deref(), Some("actual-claude-model"));
    assert_eq!(receipt.provider_turn_id.as_deref(), Some("provider-turn"));
    assert_eq!(receipt.started_at, Some(100));
    assert_eq!(receipt.duration_ms, Some(9500));
    assert_eq!(receipt.completed_at, Some(9600));
    assert_eq!(receipt.metrics.unwrap().cache_hit_percent, Some(40.));
    assert_eq!(receipt.metrics.unwrap().cache_write_tokens, 0);
    assert_eq!(
        history.rows[first - 1].sent_at,
        Some(90),
        "send and start times remain distinct"
    );
    assert!(
        receipts[&second].duration_ms.is_some(),
        "measured zero is present"
    );
    assert_eq!(receipts[&second].completed_at, Some(20000));
    assert_eq!(
        receipts.len(),
        2,
        "missing model/time are not fabricated from the current picker"
    );
    assert_eq!(
        store.read_blocks(id).unwrap(),
        source.as_array().unwrap().clone()
    );
    assert_eq!(store.session_history_revision(id).unwrap(), before);
}

#[test]
fn fresh_native_turn_receipts_persist_source_fields_without_changing_saved_provenance() {
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let mut transcript = Transcript::default();
    let prompt = transcript.begin("user");
    transcript.rows[prompt].sent_at = Some(100);
    transcript.append("New request");
    let turn = transcript.begin("assistant");
    transcript.append("Answer");
    let mut settings = Settings::default();
    let mut receipt = crate::agent::TurnInfo {
        provider: "codex".into(),
        model: "Chosen Model".into(),
        started_at: Some(100),
        ..Default::default()
    };
    let mut writer = store.start_turn_history(session.id).unwrap();
    let source = crate::store::ProviderSource::new(&session, &settings);
    store
        .reserve_submission(
            &source,
            crate::store::SubmissionInput {
                attempt_id: "request".into(),
                user_turn_id: "prompt".into(),
                payload_json: json!({"text":"New request"}).to_string(),
                user_turn: Some(json!({"id":"prompt","role":"user","text":"New request"})),
            },
        )
        .unwrap();
    assert!(
        store
            .dispatch_submission(&source, "request")
            .unwrap()
            .claimed
    );
    store
        .write_turn_rows(
            session.id,
            0,
            &transcript.rows,
            Some(crate::store::Prompt::Initial {
                source: &source,
                attempt: "request",
                title: session.first_prompt_title("  New\n request  ").as_deref(),
                settings: &settings,
                receipt: &receipt,
            }),
            &mut writer,
        )
        .unwrap();
    assert_eq!(
        store.session(session.id).unwrap().unwrap().title,
        "New request"
    );
    let initial = store.read_blocks(session.id).unwrap();
    assert_eq!(initial[0]["turn"]["started_at"], 100);
    assert!(
        initial[0]["turn"]["duration_ms"].is_null(),
        "a live turn has no invented duration"
    );
    receipt.model_id = Some("actual-model".into());
    receipt.provider_turn_id = Some("provider-turn".into());
    receipt.duration_ms = Some(5000);
    receipt.completed_at = Some(5100);
    receipt.metrics = Some(crate::agent::TurnMetrics {
        input_tokens: 25,
        output_tokens: 10,
        ..Default::default()
    });
    store
        .save_turn_info(session.id, turn, &receipt, &mut writer)
        .unwrap();
    let source = store.read_blocks(session.id).unwrap();
    assert_eq!(source[0]["turn"]["model_id"], "actual-model");
    assert_eq!(source[0]["turn"]["provider_turn_id"], "provider-turn");
    assert_eq!(source[0]["turn"]["duration_ms"], 5000);
    assert_eq!(source[0]["turn"]["metrics"]["outputTokens"], 10);
    let restored = store.turn_receipts(session.id).unwrap();
    assert_eq!(restored[&turn].completed_at, Some(5100));
    assert_eq!(store.load(session.id).unwrap().rows, transcript.rows);
    settings.model = Some("new-picker-value".into());
    receipt.model = "Wrong later picker".into();
    store
        .save_turn_info(session.id, turn, &receipt, &mut writer)
        .unwrap();
    store.save_agent_preferences(session.id, &settings).unwrap();
    assert_eq!(
        store.read_blocks(session.id).unwrap(),
        source,
        "existing source turn provenance is immutable"
    );
    assert_eq!(
        store.turn_receipts(session.id).unwrap()[&turn].model,
        "Chosen Model"
    );
}

#[test]
fn first_app_command_preserves_an_active_scalar_history_guard_and_append() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let session = store.create("codex", "/project").unwrap();
    let id = session.id;
    let source = json!([{"id":"saved-user","role":"user","text":"Keep this prompt","future":{"opaque":"retained"}}]);
    store.seed_blocks(id, source.as_array().unwrap()).unwrap();
    let mut history = store.load(id).unwrap();
    let from = history.begin("assistant");
    history.append("Saved partial answer");
    store.write_rows(id, from, &history.rows[from..]).unwrap();
    let schema: i64 = store
        .conn
        .query_row("PRAGMA schema_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        store
            .admit_app_command(
                id,
                "first-effect",
                "bots.send",
                &json!({"to":"Reviewer","message":"Saved"})
            )
            .unwrap(),
        crate::store::AppCommandAdmission::Admitted
    );
    store
        .finish_app_command(
            id,
            "first-effect",
            "bots.send",
            &json!({"to":"Reviewer","message":"Saved"}),
            &Ok(json!({"accepted":true})),
        )
        .unwrap();
    let draft = json!({"cwd":"/project","text":"Keep newer input","selectionStart":0,"selectionEnd":0,"attachments":[]});
    store.save_composer_draft(id, "draft", &draft).unwrap();
    assert_eq!(
        store
            .conn
            .query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        schema
    );
    let from = history.begin("assistant");
    history.append("Appended after the command");
    store.write_rows(id, from, &history.rows[from..]).unwrap();
    drop(store);
    let reopened = Store::open_vorkspace(&path).unwrap();
    assert_eq!(reopened.load(id).unwrap().rows, history.rows);
    assert_eq!(
        reopened.read_blocks(id).unwrap()[0]["future"],
        json!({"opaque":"retained"})
    );
}

#[test]
fn deleting_a_session_removes_only_its_own_metadata() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let child = store.create("codex", "/project").unwrap().id;
    let other = store.create("codex", "/project").unwrap().id;
    let prefixes = ["bot-context"];
    for prefix in prefixes {
        store
            .save_setting(&format!("{prefix}:{child}"), "remove child metadata")
            .unwrap();
        store
            .save_setting(&format!("{prefix}:{other}"), "keep other metadata")
            .unwrap();
        store
            .save_setting(&format!("{prefix}:{child}0"), "keep boundary lookalike")
            .unwrap();
    }
    store
        .save_setting("unrelated-setting", "keep unknown")
        .unwrap();
    store.delete(child).unwrap();
    assert!(store.session(child).unwrap().is_none());
    assert!(store.session(other).unwrap().is_some());
    drop(store);
    let store = Store::open_vorkspace(&path).unwrap();
    for prefix in prefixes {
        assert!(store
            .setting(&format!("{prefix}:{child}"))
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .setting(&format!("{prefix}:{other}"))
                .unwrap()
                .as_deref(),
            Some("keep other metadata")
        );
        assert_eq!(
            store
                .setting(&format!("{prefix}:{child}0"))
                .unwrap()
                .as_deref(),
            Some("keep boundary lookalike")
        );
    }
    assert_eq!(
        store.setting("unrelated-setting").unwrap().as_deref(),
        Some("keep unknown")
    );
}

#[test]
fn failed_session_delete_retains_settings_and_transcript_together() {
    let mut db = Store::test(Path::new(":memory:")).unwrap();
    let id = db.create("codex", "/project").unwrap().id;
    db.seed_blocks(
        id,
        &[json!({"id":"first","role":"user","text":"Keep this"})],
    )
    .unwrap();
    let key = format!("bot-context:{id}");
    db.save_setting(&key, "retained").unwrap();
    db.conn.execute_batch("CREATE TEMP TRIGGER fail_delete BEFORE DELETE ON sessions BEGIN SELECT RAISE(ABORT,'injected'); END").unwrap();
    assert!(db.delete(id).is_err());
    assert_eq!(db.load(id).unwrap().rows[0].text, "Keep this");
    assert_eq!(db.setting(&key).unwrap().as_deref(), Some("retained"));
}

#[test]
fn claude_totals_commit_with_the_charge_and_are_scoped_to_the_saved_thread() {
    use crate::agent::{usage::Meter, TurnInfo};
    let mut store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("claude", "/repo").unwrap().id;
    store
        .seed_blocks(
            id,
            &[json!({"role":"user","id":"p","text":"Run the tests"})],
        )
        .unwrap();
    let mut writer = store.start_turn_history(id).unwrap();
    let mut info = TurnInfo {
        provider: "claude".into(),
        started_at: Some(10),
        completed_at: Some(20),
        ..Default::default()
    };
    let totals = vec![Meter {
        model: "claude-opus-5-6".into(),
        tokens: [10, 2, 3, 4],
        extended_writes: 1,
    }];
    info.record_claude_usage(
        store.claude_totals(&mut writer, "one", false).unwrap(),
        Some(totals.clone()),
        Meter::default(),
    );
    store.fail_setting_for_test(Some(("claude-usage/", "write failed")));
    assert_eq!(
        store.save_turn_info(id, 1, &info, &mut writer).unwrap_err(),
        "write failed"
    );
    assert!(store.turn_receipts(id).unwrap().is_empty());
    let mut check = store.start_turn_history(id).unwrap();
    assert!(store
        .claude_totals(&mut check, "one", true)
        .unwrap()
        .is_none());
    store.fail_setting_for_test(None);
    store.save_turn_info(id, 1, &info, &mut writer).unwrap();
    assert_eq!(store.turn_receipts(id).unwrap()[&1].billing, totals);
    assert!(store
        .claude_totals(&mut check, "two", true)
        .unwrap()
        .is_none());
    assert_eq!(
        store.claude_totals(&mut check, "one", true).unwrap(),
        &Some(totals)
    );
    let other = store.create("claude", "/repo").unwrap().id;
    assert!(store
        .claude_totals(&mut store.start_turn_history(other).unwrap(), "one", true)
        .unwrap()
        .is_none());
    store.delete(id).unwrap();
    assert!(store
        .setting(&format!("claude-usage/{id}/one"))
        .unwrap()
        .is_none());
}

#[test]
fn a_deferred_prompt_save_cannot_freeze_the_first_background_result() {
    use crate::agent::{usage::Meter, TurnInfo};
    let store = Store::test(Path::new(":memory:")).unwrap();
    let id = store.create("claude", "/repo").unwrap().id;
    let mut info = TurnInfo {
        provider: "claude".into(),
        ..Default::default()
    };
    let mut totals = Some(Vec::new());
    let reading = || Meter {
        tokens: [10, 0, 0, 3],
        ..Default::default()
    };
    info.record_claude_usage(&mut totals, None, reading());
    store
        .seed_blocks(
            id,
            &[json!({"role":"user","id":"p","text":"Run the tests","turn":info})],
        )
        .unwrap();
    info.record_claude_usage(&mut totals, None, reading());
    info.completed_at = Some(100);
    store.seed_turn(id, 1, info.clone()).unwrap();
    let final_info = store.turn_receipts(id).unwrap().remove(&1).unwrap();
    assert_eq!(final_info.metrics.unwrap().output_tokens, 6);
    assert_eq!(final_info.billing, info.billing);
    info.record_claude_usage(&mut totals, None, reading());
    store.seed_turn(id, 1, info).unwrap();
    assert_eq!(store.turn_receipts(id).unwrap()[&1], final_info);
}
