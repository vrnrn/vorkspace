use super::*;
use serde_json::json;
#[test]
fn admission_survives_reopen_and_cannot_replay_an_unknown_effect_or_changed_payload() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    let input = json!({"to":"Reviewer","message":"Check the report"});
    assert_eq!(
        store
            .admit_app_command(caller, "pending", "bots.send", &input)
            .unwrap(),
        AppCommandAdmission::Admitted
    );
    drop(store);
    let store = Store::open_vorkspace(&path).unwrap();
    assert!(store
        .admit_app_command(caller, "pending", "bots.send", &input)
        .unwrap_err()
        .contains("unconfirmed"));
    assert!(store
        .admit_app_command(
            caller,
            "pending",
            "bots.send",
            &json!({"to":"Reviewer","message":"Check another report"})
        )
        .unwrap_err()
        .contains("different"));
    assert!(store
        .admit_app_command(caller, "pending", "habits.add", &input)
        .unwrap_err()
        .contains("different"));
}
#[test]
fn completed_results_are_durable_beyond_prior_cache_eviction_and_scoped_to_original_caller() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.db");
    let store = Store::open_vorkspace(&path).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    let other = store.create("codex", "/project").unwrap().id;
    for i in 0..300 {
        let request = format!("command-{i}");
        let input = json!({"id":i});
        assert_eq!(
            store
                .admit_app_command(caller, &request, "habits.add", &input)
                .unwrap(),
            AppCommandAdmission::Admitted
        );
        store
            .finish_app_command(
                caller,
                &request,
                "habits.add",
                &input,
                &Ok(json!({"saved":i})),
            )
            .unwrap();
    }
    drop(store);
    let store = Store::open_vorkspace(&path).unwrap();
    assert_eq!(
        store
            .admit_app_command(caller, "command-0", "habits.add", &json!({"id":0}))
            .unwrap(),
        AppCommandAdmission::Completed(Ok(json!({"saved":0})))
    );
    assert_eq!(
        store
            .admit_app_command(other, "command-0", "habits.add", &json!({"id":0}))
            .unwrap(),
        AppCommandAdmission::Admitted
    );
}
#[test]
fn failed_admission_never_authorizes_an_effect_and_failed_completion_stays_unconfirmed() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    store.conn.execute_batch("CREATE TRIGGER refuse_admit BEFORE INSERT ON app_command_receipts BEGIN SELECT RAISE(ABORT,'storage failed'); END").unwrap();
    assert!(store
        .admit_app_command(caller, "blocked", "habits.add", &json!({}))
        .is_err());
    assert_eq!(
        store
            .conn
            .query_row("SELECT count(*) FROM app_command_receipts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    store
        .conn
        .execute_batch("DROP TRIGGER refuse_admit")
        .unwrap();
    store
        .admit_app_command(caller, "unknown", "habits.add", &json!({}))
        .unwrap();
    store.conn.execute_batch("CREATE TRIGGER refuse_result BEFORE UPDATE ON app_command_receipts BEGIN SELECT RAISE(ABORT,'storage failed'); END").unwrap();
    assert!(store
        .finish_app_command(
            caller,
            "unknown",
            "habits.add",
            &json!({}),
            &Ok(json!({"accepted":true}))
        )
        .is_err());
    assert!(store
        .admit_app_command(caller, "unknown", "habits.add", &json!({}))
        .unwrap_err()
        .contains("unconfirmed"));
}
#[test]
fn only_one_connection_can_admit_the_same_effect() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("db");
    let first = Store::open_vorkspace(&path).unwrap();
    let caller = first.create("codex", "/project").unwrap().id;
    let second = Store::open_vorkspace(&path).unwrap();
    assert_eq!(
        first
            .admit_app_command(caller, "once", "habits.add", &json!({}))
            .unwrap(),
        AppCommandAdmission::Admitted
    );
    assert!(second
        .admit_app_command(caller, "once", "habits.add", &json!({}))
        .unwrap_err()
        .contains("unconfirmed"));
    first
        .finish_app_command(caller, "once", "habits.add", &json!({}), &Ok(json!(12)))
        .unwrap();
    assert_eq!(
        second
            .admit_app_command(caller, "once", "habits.add", &json!({}))
            .unwrap(),
        AppCommandAdmission::Completed(Ok(json!(12)))
    );
}
#[test]
fn cold_hidden_and_habit_targets_are_protected_at_the_mutation_owner() {
    use crate::bot::Roster;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("db");
    let mut store = Store::open_vorkspace(&path).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    let target = store.create("codex", "/project").unwrap().id;
    let outside = store.create("codex", "/outside").unwrap().id;
    assert!(store.check_app_target(caller, caller, "/project").is_err());
    assert!(store.check_app_target(caller, outside, "/project").is_err());
    let mut roster = Roster {
        hidden_sessions: vec![target],
        ..Default::default()
    };
    roster.save(&store).unwrap();
    drop(store);
    store = Store::open_vorkspace(&path).unwrap();
    assert!(store.check_app_target(caller, target, "/project").is_err());
    roster.hidden_sessions.clear();
    let bot = roster
        .create(crate::bot::Bot {
            name: "Test bot".into(),
            ..roster.draft(vec!["/project".into()])
        })
        .unwrap()
        .id
        .clone();
    roster.get_mut(&bot).unwrap().session_id = Some(caller);
    roster.get_mut(&bot).unwrap().habit_sessions.push(target);
    roster.save(&store).unwrap();
    assert!(store.check_app_target(caller, target, "/project").is_err());
    roster.get_mut(&bot).unwrap().habit_sessions.clear();
    roster.save(&store).unwrap();
    assert!(store.check_app_target(caller, target, "/project").is_ok());
    assert!(store.session(caller).unwrap().is_some());
}
#[test]
fn bot_assignments_and_session_ownership_guard_folder_commands() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    let mut roster = crate::bot::Roster::default();
    let bot = roster
        .create(crate::bot::Bot {
            name: "Test bot".into(),
            ..roster.draft(vec!["/project".into(), "/assigned".into()])
        })
        .unwrap()
        .id
        .clone();
    roster.get_mut(&bot).unwrap().session_id = Some(caller);
    roster.hidden_sessions.push(caller);
    roster.save(&store).unwrap();
    for (project, allowed) in [
        ("/project", true),
        ("/assigned", true),
        ("/unassigned", false),
    ] {
        let target = store.create("codex", project).unwrap().id;
        assert_eq!(
            store.check_app_target(caller, target, project).is_ok(),
            allowed
        );
    }
    let internal = store.create("codex", "/project").unwrap().id;
    let other = roster
        .create(crate::bot::Bot {
            name: "Test bot".into(),
            ..roster.draft(vec!["/project".into()])
        })
        .unwrap()
        .id
        .clone();
    roster.get_mut(&other).unwrap().session_id = Some(internal);
    roster.save(&store).unwrap();
    assert!(
        store
            .check_app_target(caller, internal, "/project")
            .is_err(),
        "Bot ownership protects the target inside an assigned project"
    );
    assert!(store.check_app_target(caller, caller, "/project").is_err());
}
#[test]
fn admission_does_not_commit_a_post_insert_corrupted_receipt() {
    let store = Store::test(std::path::Path::new(":memory:")).unwrap();
    let caller = store.create("codex", "/project").unwrap().id;
    store.conn.execute_batch("CREATE TRIGGER corrupt_receipt AFTER INSERT ON app_command_receipts BEGIN UPDATE app_command_receipts SET fingerprint='different' WHERE caller_session_id=NEW.caller_session_id AND request_id=NEW.request_id; END").unwrap();
    assert!(store
        .admit_app_command(caller, "corrupt", "habits.add", &json!({}))
        .is_err());
    assert_eq!(
        store
            .conn
            .query_row("SELECT count(*) FROM app_command_receipts", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
#[test]
fn canonical_object_order_reuses_the_same_fingerprint() {
    let a: Value = serde_json::from_str(r#"{"x":1,"nested":{"a":1,"b":2}}"#).unwrap();
    let b: Value = serde_json::from_str(r#"{"nested":{"b":2,"a":1},"x":1}"#).unwrap();
    assert_eq!(fingerprint("habits.add", &a), fingerprint("habits.add", &b));
}
