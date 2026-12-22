use super::*;
use crate::automations::AutomationTrigger;
use chrono::{Local, TimeZone};

fn local_at(value: &str) -> i64 {
    let naive = chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").unwrap();
    Local
        .from_local_datetime(&naive)
        .earliest()
        .unwrap()
        .timestamp_millis()
}
fn save(service: &mut Service, triggers: Vec<AutomationTrigger>) -> Automation {
    let mut draft = AutomationUpsert::new("/repo".into(), "codex".into(), "model".into());
    draft.name = "Review work".into();
    draft.prompt = "Review the change and implement safe fixes.".into();
    draft.triggers = Some(triggers);
    draft.sync_triggers(now_millis());
    service
        .save_definition(draft, DefinitionRevision::New)
        .unwrap()
}

#[test]
fn execution_lease_protects_live_runs_and_recovers_only_after_owner_handoff() {
    use std::os::unix::fs::{symlink, MetadataExt};
    const PROBE: &str = "VORKSPACE_AUTOMATION_EXECUTION_PROBE";
    const RUN: &str = "VORKSPACE_AUTOMATION_EXECUTION_RUN";
    if let Some(path) = std::env::var_os(PROBE) {
        let mut peer = Service::open(Path::new(&path)).unwrap();
        let id = std::env::var(RUN).unwrap();
        let now = now_millis();
        assert!(peer.poll(now).unwrap().is_empty());
        assert!(peer.claim_run(&id, now).unwrap().is_none());
        assert!(peer.update_run(&id, "failed", None, None, now).is_err());
        let automation = peer.list().unwrap().pop().unwrap();
        peer.run_now(&automation.id, automation.updated_at, now)
            .unwrap();
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.sqlite");
    let mut owner = Service::open(&path).unwrap();
    let automation = save(&mut owner, vec![]);
    let now = now_millis();
    let active = owner
        .run_now(&automation.id, automation.updated_at, now)
        .unwrap();
    assert_eq!(
        owner
            .claim_run(&active.run.id, now)
            .unwrap()
            .unwrap()
            .run
            .status,
        "preparing"
    );
    assert!(owner.claim_run(&active.run.id, now).unwrap().is_none());
    let alias = directory.path().join("database-alias.sqlite");
    symlink(&path, &alias).unwrap();
    let mut peer = Service::open(&alias).unwrap();
    assert_eq!(owner.execution_path, peer.execution_path);
    assert!(peer.poll(now).unwrap().is_empty());
    let lock = owner.execution_path.as_ref().unwrap().clone();
    let inode = std::fs::metadata(&lock).unwrap().ino();

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "automations::service::tests::execution_lease_protects_live_runs_and_recovers_only_after_owner_handoff",
            "--nocapture",
        ])
        .env(PROBE, &path)
        .env(RUN, &active.run.id)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let queued = owner.poll(now).unwrap();
    assert_eq!(queued.len(), 1);
    assert_ne!(queued[0].run.id, active.run.id);
    let preparing = owner.claim_run(&queued[0].run.id, now).unwrap().unwrap();
    assert!(owner
        .update_run(
            &active.run.id,
            "running",
            Some("session-1".into()),
            None,
            now
        )
        .is_ok());
    assert!(peer.poll(now).unwrap().is_empty());
    assert_eq!(
        get_run(&peer.conn, &active.run.id).unwrap().status,
        "running"
    );
    drop(owner);

    let recovered = peer.poll(now + 1).unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].run.id, preparing.run.id);
    assert_eq!(recovered[0].run.status, "pending");
    assert_eq!(
        get_run(&peer.conn, &active.run.id).unwrap().status,
        "cancelled"
    );
    assert!(peer
        .update_run(
            &active.run.id,
            "running",
            Some("session-1".into()),
            None,
            now + 2
        )
        .is_err());
    assert!(peer
        .claim_run(&preparing.run.id, now + 2)
        .unwrap()
        .is_some());
    assert_eq!(std::fs::metadata(lock).unwrap().ino(), inode);
}

#[test]
fn dispatch_failures_remain_preparing_and_terminal_results_cannot_be_reopened() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.sqlite");
    let mut service = Service::open(&path).unwrap();
    let automation = save(&mut service, vec![]);
    let now = now_millis();
    let due = service
        .run_now(&automation.id, automation.updated_at, now)
        .unwrap();
    service.conn.execute_batch("CREATE TRIGGER reject_preparing BEFORE UPDATE ON automation_runs WHEN json_extract(NEW.run_json, '$.status')='preparing' BEGIN SELECT RAISE(ABORT,'claim rejected'); END;").unwrap();
    assert!(service.claim_run(&due.run.id, now).is_err());
    assert_eq!(
        get_run(&service.conn, &due.run.id).unwrap().status,
        "pending"
    );
    service
        .conn
        .execute_batch("DROP TRIGGER reject_preparing")
        .unwrap();
    service.claim_run(&due.run.id, now).unwrap().unwrap();
    assert!(service
        .update_run(&due.run.id, "running", None, None, now)
        .is_err());
    assert!(service
        .update_run(&due.run.id, "succeeded", None, None, now)
        .is_err());
    service.conn.execute_batch("CREATE TRIGGER reject_running BEFORE UPDATE ON automation_runs WHEN json_extract(NEW.run_json, '$.status')='running' BEGIN SELECT RAISE(ABORT,'dispatch rejected'); END;").unwrap();
    assert!(service
        .update_run(&due.run.id, "running", Some("session-1".into()), None, now)
        .is_err());
    assert_eq!(
        get_run(&service.conn, &due.run.id).unwrap().status,
        "preparing"
    );
    service
        .conn
        .execute_batch("DROP TRIGGER reject_running")
        .unwrap();
    service
        .update_run(&due.run.id, "running", Some("session-1".into()), None, now)
        .unwrap();
    service
        .update_run(&due.run.id, "succeeded", None, None, now + 1)
        .unwrap();
    assert!(service
        .update_run(
            &due.run.id,
            "running",
            Some("session-2".into()),
            None,
            now + 2
        )
        .is_err());
    let settled = get_run(&service.conn, &due.run.id).unwrap();
    assert_eq!(settled.status, "succeeded");
    assert_eq!(settled.session_id.as_deref(), Some("session-1"));
    drop(service);
    let mut reopened = Service::open(&path).unwrap();
    assert!(reopened.poll(now + 3).unwrap().is_empty());
}

#[test]
fn stale_editors_cannot_replace_or_delete_a_newer_definition() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.sqlite");
    let mut first = Service::open(&path).unwrap();
    let mut second = Service::open(&path).unwrap();
    let base = save(&mut first, vec![]);
    let old = DefinitionRevision::Saved(base.updated_at);
    let mut edit = AutomationUpsert::from_automation(&base);
    edit.prompt = "Use the new definition.".into();
    let latest = second.save_definition(edit.clone(), old).unwrap();
    assert!(latest.updated_at > base.updated_at);
    assert_eq!(
        first.save_definition(edit, old).unwrap_err(),
        DEFINITION_CHANGED
    );
    assert_eq!(
        first
            .delete_definition(&base.id, base.updated_at)
            .unwrap_err(),
        DEFINITION_CHANGED
    );
    assert_eq!(
        first
            .set_enabled(&base.id, base.updated_at, false)
            .unwrap_err(),
        DEFINITION_CHANGED
    );
    assert_eq!(
        first
            .run_now(&base.id, base.updated_at, now_millis())
            .unwrap_err(),
        DEFINITION_CHANGED
    );
    let admitted = first
        .run_now(&base.id, latest.updated_at, now_millis())
        .unwrap();
    assert_eq!(admitted.automation.updated_at, latest.updated_at);
    assert_eq!(admitted.automation.prompt, latest.prompt);
    assert_eq!(admitted.run.prompt.as_deref(), Some(latest.prompt.as_str()));
    second
        .delete_definition(&latest.id, latest.updated_at)
        .unwrap();
    assert!(first.list().unwrap().is_empty());
}

#[test]
fn only_time_triggers_can_be_saved_and_retired_runs_never_dispatch() {
    let directory = tempfile::tempdir().unwrap();
    let mut service = Service::open(&directory.path().join("sessions.sqlite")).unwrap();
    let supported = save(&mut service, vec![AutomationTrigger::new("daily")]);
    let now = now_millis();
    for provider in ["github", "gitlab", "jira"] {
        let mut draft = AutomationUpsert::from_automation(&supported);
        draft.triggers = Some(vec![AutomationTrigger {
            kind: provider.into(),
            ..AutomationTrigger::new("daily")
        }]);
        draft.sync_triggers(now);
        assert_eq!(
            service
                .save_definition(draft, DefinitionRevision::Saved(supported.updated_at))
                .unwrap_err(),
            "Invalid automation trigger."
        );
        let old_run = new_run(&supported.id, "event", now, now, "Historical issue prompt");
        write_run(&service.conn, &old_run).unwrap();
    }
    assert!(service.recover(now, now + 1).unwrap().is_empty());
    let history = service.runs(&supported.id).unwrap();
    assert_eq!(history.len(), 3);
    assert!(history.iter().all(|run| run.status == "cancelled"
        && run.error.as_deref() == Some("This trigger is no longer supported.")));

    // A saved event alone must not fall back to the default weekday schedule.
    let legacy = AutomationTrigger {
        kind: "github".into(),
        ..AutomationTrigger::new("weekdays")
    };
    let mut saved = supported.clone();
    saved.next_run_at = now;
    saved.triggers = Some(vec![legacy.clone()]);
    write_automation(&service.conn, &saved).unwrap();
    assert_eq!(service.list().unwrap()[0].trigger_label(), "Manual only");
    assert!(service.claim_due(now).unwrap().is_empty());

    saved.triggers = Some(vec![legacy, AutomationTrigger::new("daily")]);
    write_automation(&service.conn, &saved).unwrap();
    let due = service.claim_due(now).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].run.trigger, "scheduled");
    assert_eq!(due[0].automation.trigger_label(), "Daily at 09:00");
    assert!(service.claim_due(now).unwrap().is_empty());
}

#[test]
fn schedules_skip_weekends_and_advance_exact_occurrence_boundaries() {
    let hourly = AutomationTrigger {
        minute: 15,
        ..AutomationTrigger::new("hourly")
    };
    assert_eq!(
        hourly.next_at(local_at("2026-09-19T10:20:00")),
        local_at("2026-09-19T11:15:00")
    );
    assert_eq!(
        hourly.next_at(local_at("2026-09-19T10:15:00")),
        local_at("2026-09-19T11:15:00")
    );
    let weekdays = AutomationTrigger::new("weekdays");
    assert_eq!(
        weekdays.next_at(local_at("2026-09-18T10:00:00")),
        local_at("2026-09-21T09:00:00")
    );
    let daily = AutomationTrigger {
        time: "18:00".into(),
        ..AutomationTrigger::new("daily")
    };
    assert_eq!(
        daily.next_at(local_at("2026-09-19T10:00:00")),
        local_at("2026-09-19T18:00:00")
    );
    assert_eq!(
        daily.next_at(local_at("2026-09-19T18:00:00")),
        local_at("2026-09-20T18:00:00")
    );
    assert_eq!(
        next_run_at(&[weekdays, daily], local_at("2026-09-19T10:00:00")),
        local_at("2026-09-19T18:00:00")
    );
}

#[test]
fn recovery_returns_pending_prompts_and_cancels_interrupted_running_runs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sessions.sqlite");
    let mut service = Service::open(&path).unwrap();
    let automation = save(&mut service, vec![]);
    let now = now_millis();
    let pending = service
        .run_now(&automation.id, automation.updated_at, now)
        .unwrap()
        .run;
    let running = service
        .run_now(&automation.id, automation.updated_at, now + 1)
        .unwrap()
        .run;
    service.claim_run(&running.id, now + 2).unwrap().unwrap();
    service
        .update_run(
            &running.id,
            "running",
            Some("session-1".into()),
            None,
            now + 2,
        )
        .unwrap();
    drop(service);
    let mut service = Service::open(&path).unwrap();
    let recovery = service.recover(now + 10, now + 20).unwrap();
    assert_eq!(recovery.len(), 1);
    assert_eq!(recovery[0].run.id, pending.id);
    assert_eq!(
        recovery[0].run.prompt.as_deref(),
        Some(automation.prompt.as_str())
    );
    let history = service.runs(&automation.id).unwrap();
    let interrupted = history.iter().find(|run| run.id == running.id).unwrap();
    assert_eq!(interrupted.status, "cancelled");
    assert_eq!(interrupted.session_id.as_deref(), Some("session-1"));
    assert!(interrupted
        .error
        .as_deref()
        .unwrap()
        .contains("Interrupted"));
}

#[test]
fn due_poll_preserves_successful_claims_when_a_later_transaction_fails() {
    let directory = tempfile::tempdir().unwrap();
    let mut service = Service::open(&directory.path().join("sessions.sqlite")).unwrap();
    let mut healthy = save(&mut service, vec![AutomationTrigger::new("daily")]);
    let mut failing = save(&mut service, vec![AutomationTrigger::new("daily")]);
    let now = now_millis();
    healthy.next_run_at = now - 1;
    failing.next_run_at = now - 1;
    healthy.updated_at = now + 1;
    failing.updated_at = now;
    write_automation(&service.conn, &healthy).unwrap();
    write_automation(&service.conn, &failing).unwrap();
    service.conn.execute_batch(&format!(
            "CREATE TRIGGER reject_one_automation_run BEFORE INSERT ON automation_runs
             WHEN NEW.automation_id = '{}' BEGIN SELECT RAISE(ABORT, 'temporary write failure'); END;",
            failing.id
        )).unwrap();

    let claimed = service.claim_due(now).unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].automation.id, healthy.id);
    assert_eq!(claimed[0].run.status, "pending");
    assert_eq!(
        get(&service.conn, &failing.id)
            .unwrap()
            .unwrap()
            .next_run_at,
        now - 1
    );
    assert!(service.runs(&failing.id).unwrap().is_empty());

    service
        .conn
        .execute_batch("DROP TRIGGER reject_one_automation_run;")
        .unwrap();
    let retried = service.claim_due(now).unwrap();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].automation.id, failing.id);
    assert_eq!(service.runs(&healthy.id).unwrap().len(), 1);
}
