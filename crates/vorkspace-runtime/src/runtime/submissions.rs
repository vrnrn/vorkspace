//! Local intent is recorded before provider input. A timeout or cancellation
//! cannot prove that an external effect did not happen, and never permits replay.
use super::*;
use vorkspace_core::store::{ProviderSource, SubmissionInput, SubmissionReceipt};

enum Delivery {
    Unsent,
    Unconfirmed,
    Rejected,
    Accepted,
}

pub(super) struct Submissions {
    store: Database,
    owner: Option<vorkspace_core::store::SubmissionOwner>,
    pub(super) source: ProviderSource,
    initial: Option<String>,
    delivery: Delivery,
    pub(super) input: Option<SubmissionReceipt>,
}
impl Submissions {
    pub(super) fn new(store: Database, summary: &Session, settings: &Settings) -> Self {
        let owner = locked(&store)
            .ok()
            .map(|store| store.local_submission_owner());
        Self {
            store,
            owner,
            source: ProviderSource::new(summary, settings),
            initial: None,
            delivery: Delivery::Unsent,
            input: None,
        }
    }
    fn submission(
        user_turn: &str,
        text: &str,
        attachments: &[std::path::PathBuf],
        settings: Option<&Settings>,
        internal: bool,
    ) -> SubmissionInput {
        let attempt = uuid();
        let metadata: Vec<_> = attachments.iter().map(|path| serde_json::json!({
            "id":path.to_string_lossy(), "name":path.file_name().unwrap_or_default().to_string_lossy(),
            "kind":"file", "mimeType":"application/octet-stream", "size":std::fs::metadata(path).map(|m|m.len()).unwrap_or(0), "path":path.to_string_lossy()
        })).collect();
        SubmissionInput {
            attempt_id: attempt,
            user_turn_id: user_turn.into(),
            payload_json:
                serde_json::json!({"text":text,"attachments":attachments,"settings":settings})
                    .to_string(),
            user_turn: Some(
                serde_json::json!({"id":user_turn,"role":"user","text":text,"attachments":metadata,"localSubmissionOwned":true,"internal":internal}),
            ),
        }
    }
    fn reserve_input(&self, input: SubmissionInput) -> Result<(), String> {
        let reservation = locked(&self.store)?.reserve_submission(&self.source, input)?;
        if !reservation.created {
            return Err("This local attempt was already accepted and was not replayed".into());
        }
        Ok(())
    }
    pub(super) fn reserve_initial(
        &mut self,
        text: &str,
        settings: &Settings,
        message_id: &str,
    ) -> Result<(), String> {
        let mut input = Self::submission(
            message_id,
            text,
            &settings.attachments,
            Some(settings),
            settings.internal_message,
        );
        if settings.plan
            && let Some(turn) = input.user_turn.as_mut()
        {
            turn["intent"] = "plan".into();
        }
        if let Some(run) = &settings.habit_run_id {
            input.attempt_id.clone_from(run);
        }
        let attempt = input.attempt_id.clone();
        self.reserve_input(input)?;
        self.initial = Some(attempt);
        Ok(())
    }
    pub(super) fn reserve_compaction(
        &mut self,
        attempt: &str,
        message_id: &str,
    ) -> Result<(), String> {
        self.reserve_input(SubmissionInput {
            attempt_id: attempt.into(),
            user_turn_id: message_id.into(),
            payload_json: serde_json::json!({"operation": "compact"}).to_string(),
            user_turn: None,
        })?;
        self.initial = Some(attempt.into());
        Ok(())
    }

    pub(super) fn accepted(&mut self) {
        self.delivery = Delivery::Accepted;
    }
    pub(super) fn rejected(&mut self) {
        self.delivery = Delivery::Rejected;
    }
    pub(super) fn claim(&self) -> Result<(), String> {
        let attempt = self
            .initial
            .as_deref()
            .ok_or("Local send was not reserved")?;
        let claimed = locked(&self.store)?.dispatch_submission(&self.source, attempt)?;
        if !claimed.claimed {
            return Err("This message was already sent. It was not repeated.".into());
        }
        Ok(())
    }
    pub(super) fn mark_dispatched(&mut self) {
        self.delivery = Delivery::Unconfirmed;
    }
    pub(super) fn attempt(&self) -> Result<&str, String> {
        self.initial
            .as_deref()
            .ok_or_else(|| "Local send was not reserved".into())
    }

    pub(super) fn dispatch_input(
        &mut self,
        message: &vorkspace_core::agent::LiveInput,
    ) -> Result<(), String> {
        if self.input.is_some() {
            return Err("The previous message is still awaiting confirmation.".into());
        }
        let input = Self::submission(
            &message.id,
            &message.text,
            &message.attachments,
            None,
            message.internal,
        );
        let mut receipt =
            locked(&self.store)?.begin_live_input(&self.source, self.attempt()?, input)?;
        receipt.user_turn = None;
        self.input = Some(receipt);
        Ok(())
    }
    pub(super) fn confirm_input(&mut self) {
        if let Some(input) = &mut self.input {
            input.outcome = Some("completed".into());
            if locked(&self.store)
                .and_then(|store| {
                    store.settle_local_submission(&input.attempt_id, "completed", None)
                })
                .is_ok()
            {
                self.input = None;
            }
        }
    }

    pub(super) fn fail_input(
        &mut self,
        id: &str,
        error: &str,
        uncertain: bool,
    ) -> Result<(), String> {
        if let Some(input) = self.input.as_mut().filter(|i| i.user_turn_id == id) {
            input.outcome = Some(if uncertain { "uncertain" } else { "failed" }.into());
            input.error = Some(error.to_owned());
            locked(&self.store)?.fail_live_input(input, error, uncertain)?;
            self.input = None;
        }
        Ok(())
    }
    pub(super) fn finish(
        &mut self,
        result: &Result<(), String>,
        provider_completed: bool,
    ) -> Result<(), String> {
        // Setup can stop before entering the streaming loop. It still owns
        // its reservation and must wait for a contended final write.
        if self.initial.is_some() || self.input.is_some() {
            locked(&self.store)?.begin_settlement()?;
        }
        let mut errors = Vec::new();
        if let Some(attempt) = self.initial.as_ref() {
            let (outcome, error) = match result {
                Ok(()) => ("completed", None),
                Err(_) if provider_completed => ("completed", None),
                Err(error) => match self.delivery {
                    Delivery::Unsent | Delivery::Rejected => ("failed", Some(error.clone())),
                    // Acknowledged input stays delivered even if Stop or a
                    // provider failure prevents a complete answer.
                    Delivery::Accepted => ("interrupted", Some(error.clone())),
                    Delivery::Unconfirmed => (
                        "uncertain",
                        Some(format!(
                            "{error}. The provider may have received the message. It was not repeated."
                        )),
                    ),
                },
            };
            match locked(&self.store)
                .and_then(|store| store.settle_local_submission(attempt, outcome, error))
            {
                Ok(_) => self.initial = None,
                Err(error) => errors.push(error),
            }
        }
        if let Some(input) = &self.input {
            match locked(&self.store).and_then(|store| {
                if let Some(outcome) = input.outcome.as_deref() {
                    store
                        .settle_local_submission(&input.attempt_id, outcome, input.error.clone())
                        .map(|_| ())
                } else {
                    store.fail_live_input(
                        input,
                        "The turn ended without a delivery confirmation.",
                        true,
                    )
                }
            }) {
                Ok(()) => self.input = None,
                Err(error) => errors.push(error),
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(" · "))
        }
    }
}
impl Drop for Submissions {
    fn drop(&mut self) {
        if self.initial.is_none() && self.input.is_none() {
            return;
        }
        if let Some(owner) = &self.owner {
            if let Some(attempt) = &self.initial {
                owner.release(attempt);
            }
            if let Some(input) = &self.input {
                owner.release(&input.attempt_id);
            }
            // The GUI cannot see releases from a still-running helper. Recover
            // here while the owning process can distinguish this stopped worker.
            if let Ok(store) = self.store.try_lock() {
                let _ = store.session_submission_recovery(self.source.session);
            }
        }
    }
}
fn uuid() -> String {
    // VorkUI already depends on the core ID generator; no global/user identity.
    vorkspace_core::bot::new_id()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preflight_failure_is_retryable_but_dispatched_unknown_effects_never_replay() {
        let db = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let session = summary.id;
        let store = Arc::new(Mutex::new(db));
        let settings = Settings::default();
        let mut failed = Submissions::new(store.clone(), &summary, &Settings::default());
        failed
            .reserve_initial("hello", &settings, "stable-prompt")
            .unwrap();
        failed.finish(&Err("CLI missing".into()), false).unwrap();
        assert_eq!(
            locked(&store).unwrap().local_submissions(session).unwrap()[0]
                .outcome
                .as_deref(),
            Some("failed")
        );
        let mut interrupted = Submissions::new(store.clone(), &summary, &Settings::default());
        interrupted
            .reserve_initial("hello", &settings, "stable-prompt")
            .unwrap();
        interrupted.claim().unwrap();
        interrupted.mark_dispatched();
        interrupted
            .finish(&Err("Disconnected".into()), false)
            .unwrap();
        let recovery = locked(&store)
            .unwrap()
            .latest_unconfirmed_submission(session)
            .unwrap()
            .unwrap();
        assert_eq!(recovery.user_turn.unwrap()["text"], "hello");
        let mut retry = Submissions::new(store.clone(), &summary, &Settings::default());
        assert!(
            retry
                .reserve_initial("hello", &settings, "stable-prompt")
                .unwrap_err()
                .contains("not replayed")
        );
        locked(&store)
            .unwrap()
            .acknowledge_local_submission(session, &recovery.attempt_id)
            .unwrap();
        assert!(
            locked(&store)
                .unwrap()
                .latest_unconfirmed_submission(session)
                .unwrap()
                .is_none()
        );
        assert!(
            retry
                .reserve_initial("hello", &settings, "stable-prompt")
                .is_err()
        );
    }
    fn running(store: &Database, summary: &Session) -> Submissions {
        let settings = Settings::default();
        let mut submissions = Submissions::new(store.clone(), summary, &settings);
        submissions
            .reserve_initial("Start", &settings, "initial")
            .unwrap();
        submissions.claim().unwrap();
        submissions.mark_dispatched();
        submissions
    }

    #[test]
    fn a_planning_turn_keeps_its_intent_on_follow_ups() {
        let db = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let store = Arc::new(Mutex::new(db));
        let settings = Settings {
            plan: true,
            ..Default::default()
        };
        let mut submissions = Submissions::new(store.clone(), &summary, &settings);
        submissions
            .reserve_initial("Plan it", &settings, "first")
            .unwrap();
        submissions.claim().unwrap();
        submissions.mark_dispatched();
        submissions
            .dispatch_input(&vorkspace_core::agent::LiveInput {
                id: "second".into(),
                text: "Include tests".into(),
                ..Default::default()
            })
            .unwrap();
        let receipts = locked(&store)
            .unwrap()
            .local_submissions(summary.id)
            .unwrap();
        assert_eq!(receipts.len(), 2);
        for receipt in receipts {
            assert_eq!(receipt.user_turn.unwrap()["intent"], "plan");
        }
    }

    #[test]
    fn refusal_keeps_the_same_draft_retryable_but_lost_confirmation_does_not() {
        let db = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let id = summary.id;
        let draft = serde_json::json!({"cwd":summary.cwd,"text":"next","attachments":[],"selectionStart":0,"selectionEnd":0});
        db.save_composer_draft(id, "next-id", &draft).unwrap();
        let message = vorkspace_core::agent::LiveInput {
            id: "next-id".into(),
            text: "next".into(),
            ..Default::default()
        };
        let store = Arc::new(Mutex::new(db));
        let mut submissions = running(&store, &summary);
        submissions.dispatch_input(&message).unwrap();
        submissions
            .fail_input(&message.id, "Refused", false)
            .unwrap();
        {
            let db = locked(&store).unwrap();
            assert_eq!(db.composer_draft(id).unwrap().unwrap().id, message.id);
            assert!(db.latest_unconfirmed_submission(id).unwrap().is_none());
        }
        submissions.dispatch_input(&message).unwrap();
        submissions.finish(&Ok(()), true).unwrap();
        assert!(submissions.dispatch_input(&message).is_err());
        let db = locked(&store).unwrap();
        assert!(db.composer_draft(id).unwrap().is_none());
        assert_eq!(
            db.latest_unconfirmed_submission(id)
                .unwrap()
                .unwrap()
                .user_turn_id,
            message.id
        );
    }

    #[test]
    fn unconfirmed_input_keeps_its_recovery_metadata_and_blocks_replay() {
        let db = Store::test(std::path::Path::new(":memory:")).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let session = summary.id;
        let store = Arc::new(Mutex::new(db));
        let message = vorkspace_core::agent::LiveInput {
            id: "team-message".into(),
            text: "turn left".into(),
            attachments: vec!["/private/cached.png".into()],
            ..Default::default()
        };
        let mut submissions = running(&store, &summary);
        submissions.dispatch_input(&message).unwrap();
        submissions
            .fail_input(&message.id, "Acknowledgement timed out.", true)
            .unwrap();
        let recovery = locked(&store)
            .unwrap()
            .latest_unconfirmed_submission(session)
            .unwrap()
            .unwrap();
        assert_eq!(
            recovery.user_turn.unwrap()["attachments"][0]["path"],
            "/private/cached.png"
        );
        assert!(submissions.dispatch_input(&message).is_err());
    }

    #[test]
    fn reopening_keeps_internal_receipts_out_of_composer_recovery() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.db");
        let db = Store::open_vorkspace(&path).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let session = summary.id;
        let draft = serde_json::json!({"cwd":"/project","text":"My next draft","attachments":[],"selectionStart":0,"selectionEnd":0});
        db.save_composer_draft(session, "my-draft", &draft).unwrap();
        let store = Arc::new(Mutex::new(db));
        let mut live = running(&store, &summary);
        for (id, internal) in [("human-send", false), ("peer-live", true)] {
            let message = vorkspace_core::agent::LiveInput {
                id: id.into(),
                text: id.into(),
                internal,
                ..Default::default()
            };
            live.dispatch_input(&message).unwrap();
            live.fail_input(id, "Acknowledgement timed out.", true)
                .unwrap();
            assert!(live.dispatch_input(&message).is_err());
        }
        live.finish(&Ok(()), true).unwrap();
        drop(live);

        let internal_settings = Settings {
            internal_message: true,
            ..Default::default()
        };
        let mut opening = Submissions::new(store.clone(), &summary, &internal_settings);
        opening
            .reserve_initial("Peer prompt", &internal_settings, "peer-start")
            .unwrap();
        opening.claim().unwrap();
        opening.mark_dispatched();
        opening.finish(&Err("Disconnected".into()), false).unwrap();
        assert!(
            opening
                .reserve_initial("Peer prompt", &internal_settings, "peer-start")
                .is_err()
        );
        drop(opening);
        drop(store);

        let reopened = Store::open_vorkspace(&path).unwrap();
        let recovery = reopened
            .session_submission_recovery(session)
            .unwrap()
            .unwrap();
        assert_eq!(recovery.user_turn_id, "human-send");
        assert_eq!(
            reopened.composer_draft(session).unwrap().unwrap().payload,
            draft
        );
        reopened
            .acknowledge_local_submission(session, &recovery.attempt_id)
            .unwrap();
        assert!(
            reopened
                .latest_unconfirmed_submission(session)
                .unwrap()
                .is_none()
        );
        for id in ["peer-live", "peer-start"] {
            let (receipt, _) = reopened
                .local_submission_by_message(session, id)
                .unwrap()
                .unwrap();
            assert_eq!(receipt.phase, "uncertain");
            assert_eq!(receipt.user_turn.unwrap()["internal"], true);
        }
    }
}

#[cfg(test)]
mod unwind_tests {
    use super::*;
    #[test]
    fn poisoned_store_mutex_does_not_retain_a_finished_workers_claim() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.db");
        let db = Store::open_vorkspace(&path).unwrap();
        let summary = db.create("codex", "/project").unwrap();
        let session = summary.id;
        let db = Arc::new(Mutex::new(db));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut submissions = Submissions::new(db.clone(), &summary, &Settings::default());
            submissions
                .reserve_initial(
                    "Preserved while unwinding",
                    &Settings::default(),
                    "during-unwind",
                )
                .unwrap();
            submissions.claim().unwrap();
            submissions.mark_dispatched();
            let _guard = locked(&db).unwrap();
            panic!("Controlled worker panic while owning the store lock");
        }));
        assert!(result.is_err());
        assert!(db.is_poisoned());
        let reopened = Store::open_vorkspace(&path).unwrap();
        reopened.recover_local_submissions().unwrap();
        let receipt = reopened
            .latest_unconfirmed_submission(session)
            .unwrap()
            .unwrap();
        assert_eq!(
            receipt.user_turn.unwrap()["text"],
            "Preserved while unwinding"
        );
    }
}
