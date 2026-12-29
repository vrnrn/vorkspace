//! A local provider and its saved thread binding change in one transaction.
use super::{LocalAgentBinding, Store};
use crate::{
    agent::{ConfigurationPatch, Handoff, ProviderSwitch, Settings},
    provider::Kind,
};

/// Identity of the configuration admitted by a local turn.
#[derive(Clone, Debug)]
pub struct ProviderSource {
    pub session: i64,
    pub project: String,
    pub provider: String,
    pub provider_id: Option<String>,
    pub revision: u64,
}

impl ProviderSource {
    pub fn new(summary: &super::Session, settings: &Settings) -> Self {
        Self {
            session: summary.id,
            project: summary.cwd.clone(),
            provider: summary.provider.clone(),
            provider_id: summary.provider_id.clone(),
            revision: settings.revision,
        }
    }
}

impl Store {
    pub fn provider_source_current(&self, source: &ProviderSource) -> Result<bool, String> {
        self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND harness=?2 AND provider_session_id IS ?3
             AND cwd=?4)",
            rusqlite::params![source.session,source.provider,source.provider_id,source.project],
            |row|row.get(0)
        ).map_err(|e|e.to_string())
    }

    pub(super) fn check_provider_source(&self, source: &ProviderSource) -> Result<(), String> {
        if !self.provider_source_current(source)? {
            return Err("The conversation’s provider, thread or working folder changed. Reopen the conversation before sending.".into());
        }
        Ok(())
    }

    fn feedback_target(
        &self,
        source: &ProviderSource,
    ) -> Result<Option<(LocalAgentBinding, Settings)>, String> {
        Ok(self
            .agent_configuration(source.session)?
            .filter(|(binding, _)| binding.project == source.project))
    }

    /// Bind a provider's newly observed thread only to its admitted source.
    /// The read, ownership check and write share the SQLite writer transaction.
    pub fn record_provider_session(
        &self,
        source: &ProviderSource,
        next_id: &str,
        reset_context: bool,
    ) -> Result<bool, String> {
        let tx = self.write_transaction()?;
        let changed = self.bind_session(source, Some(next_id), reset_context)?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(changed)
    }

    /// Only an explicit missing-session reply ends a thread. The divider and
    /// the cleared binding must survive a crash together, including on /compact.
    pub fn end_missing_session(
        &self,
        source: &ProviderSource,
        rows: &mut Vec<super::Row>,
        writer: &mut super::TurnHistory,
    ) -> Result<bool, String> {
        if source.session != writer.session || source.provider_id.is_none() {
            return Err("No matching session to end.".into());
        }
        let tx = self.write_transaction()?;
        let changed = self.bind_session(source, None, true)?;
        if changed {
            rows.push(super::Row {
                role: crate::transcript::SESSION_BOUNDARY.into(),
                text: "The previous session is gone. Your next message starts a fresh session."
                    .into(),
                first: true,
                sent_at: Some(crate::time::now_ms()),
            });
        }
        if !rows.is_empty() {
            if let Err(error) =
                self.write_history_rows(tx, source.session, 0, rows, None, Some(writer))
            {
                if changed {
                    rows.pop();
                }
                return Err(error);
            }
        }
        Ok(changed)
    }

    fn bind_session(
        &self,
        source: &ProviderSource,
        next_id: Option<&str>,
        reset_context: bool,
    ) -> Result<bool, String> {
        let Some((binding, mut settings)) = self.feedback_target(source)? else {
            return Ok(false);
        };
        if let Some(pending) = settings.pending_provider_switch.as_mut().filter(|pending| {
            pending.from == source.provider
                && pending.cwd == source.project
                && pending.provider_id == source.provider_id
        }) {
            pending.provider_id = next_id.map(str::to_owned);
            self.save_agent_preferences(source.session, &settings)?;
        } else if binding.provider == source.provider && binding.provider_id == source.provider_id {
            self.update_session(
                "UPDATE sessions SET provider_session_id=?2,
                    context_used=CASE WHEN ?3 THEN NULL ELSE context_used END,
                    context_window=CASE WHEN ?3 THEN NULL ELSE context_window END
                 WHERE id=?1",
                rusqlite::params![source.session, next_id, reset_context],
            )?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// Provider feedback can update its selected or outgoing binding, never a newer choice.
    pub fn record_provider_configuration(
        &self,
        source: &ProviderSource,
        patch: &ConfigurationPatch,
    ) -> Result<bool, String> {
        let tx = self.write_transaction()?;
        let Some((binding, mut settings)) = self.feedback_target(source)? else {
            return Ok(false);
        };
        if let Some(pending) = settings.pending_provider_switch.as_mut().filter(|pending| {
            pending.from == source.provider
                && pending.cwd == source.project
                && pending.provider_id == source.provider_id
        }) {
            patch.apply_to_switch(pending);
        } else if binding.provider == source.provider
            && binding.provider_id == source.provider_id
            && settings.revision == source.revision
        {
            patch.apply(&mut settings);
        } else {
            return Ok(false);
        }
        self.save_agent_preferences(source.session, &settings)?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(true)
    }

    #[track_caller]
    pub fn configure_agent(
        &self,
        id: i64,
        provider: &str,
        settings: &Settings,
    ) -> Result<(), String> {
        let tx = self.write_transaction()?;
        let (binding, saved) = self
            .agent_configuration(id)?
            .ok_or("Conversation no longer exists")?;
        if saved.revision > settings.revision {
            return Ok(());
        }
        if binding.provider != provider {
            return Err("The provider changed before these settings could be saved.".into());
        }
        // GUI snapshots can predate provider feedback or handoff settlement.
        // Provider selection, feedback and explicit dismissal own these fields.
        let mut settings = settings.clone();
        settings.pending_provider_switch = saved.pending_provider_switch;
        settings.handoff = saved.handoff;
        self.save_agent_preferences(id, &settings)?;
        tx.commit().map_err(|error| error.to_string())
    }

    pub fn dismiss_local_provider_handoff(
        &self,
        id: i64,
        provider: &str,
        displayed: &Settings,
    ) -> Result<(), String> {
        let tx = self.write_transaction()?;
        let (binding, mut saved) = self
            .agent_configuration(id)?
            .ok_or("Conversation no longer exists")?;
        if binding.provider != provider {
            return Ok(());
        }
        let same_switch = saved
            .pending_provider_switch
            .as_ref()
            .zip(displayed.pending_provider_switch.as_ref())
            .is_some_and(|(saved, shown)| saved.from == shown.from && saved.cwd == shown.cwd);
        let same_handoff = saved.handoff.is_some() && saved.handoff == displayed.handoff;
        if same_switch || same_handoff {
            saved.pending_provider_switch = None;
            saved.handoff = None;
            saved.revision = saved.revision.max(displayed.revision);
            self.save_agent_preferences(id, &saved)?;
        }
        tx.commit().map_err(|error| error.to_string())
    }

    /// The prompt transaction also validates the dispatch receipt. A provider
    /// selection after that claim may change the settings for the next turn.
    pub(super) fn save_turn_preferences(
        &self,
        source: &ProviderSource,
        settings: &Settings,
    ) -> Result<(), String> {
        let Some((binding, mut saved)) = self.feedback_target(source)? else {
            return self.check_provider_source(source);
        };
        if binding.provider != source.provider
            || binding.provider_id != source.provider_id
            || saved.revision > settings.revision
        {
            return Ok(());
        }
        let clear_plan = settings.plan && saved.plan;
        let clear_limit = settings.usage_limit.is_none() && saved.usage_limit.is_some();
        if clear_plan || clear_limit {
            saved.plan &= !clear_plan;
            if clear_limit {
                saved.usage_limit = None;
            }
            self.save_agent_preferences(source.session, &saved)?;
        }
        Ok(())
    }

    /// Select the next provider without losing the admitted provider's thread.
    /// Consult the saved binding inside the transaction so an earlier view
    /// cannot discard a thread ID the old worker has just learned.
    pub fn select_local_provider(
        &self,
        id: i64,
        expected_provider: &str,
        provider: Kind,
        mut next: Settings,
    ) -> Result<(Settings, Option<String>), String> {
        // The picker commits before publishing the new provider. Wait at most
        // one frame for a writer here, never the normal five-second save budget.
        self.require_writable()?;
        self.conn
            .busy_timeout(std::time::Duration::from_millis(8))
            .map_err(|error| error.to_string())?;
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        );
        self.conn
            .busy_timeout(crate::database::SAVE_WAIT)
            .map_err(|error| error.to_string())?;
        let tx = tx.map_err(|error| match error.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy) => {
                "The chat is saving. Choose the provider again in a moment.".to_owned()
            }
            _ => error.to_string(),
        })?;
        let (current, saved) = self
            .agent_configuration(id)?
            .ok_or("Conversation no longer exists")?;
        if current.provider != expected_provider
            || current.provider == provider.id()
            || saved.revision >= next.revision
        {
            return Err("The saved provider changed. Reopen the conversation to retry.".into());
        }
        let pending = saved.pending_provider_switch;
        let binding = match pending {
            Some(pending) if pending.from == provider.id() => {
                if pending.cwd != current.project {
                    return Err(
                        "The conversation’s working folder changed. Reopen the conversation to retry."
                            .into(),
                    );
                }
                if next.model == pending.model {
                    next.long_context = pending.long_context;
                    next.effort = pending.effort;
                    next.fast = pending.fast;
                    next.service_tier = pending.service_tier;
                    next.thinking = pending.thinking;
                }
                next.pending_provider_switch = None;
                next.handoff = None;
                pending.provider_id
            }
            Some(pending) => {
                next.pending_provider_switch = Some(pending);
                None
            }
            None => {
                if next.pending_provider_switch.is_some() {
                    next.pending_provider_switch = Some(ProviderSwitch {
                        from: current.provider.clone(),
                        cwd: current.project,
                        model: saved.model,
                        long_context: saved.long_context,
                        effort: saved.effort,
                        fast: saved.fast,
                        service_tier: saved.service_tier,
                        thinking: saved.thinking,
                        provider_id: current.provider_id,
                    });
                }
                None
            }
        };
        self.change_provider(id, provider.id())?;
        let previous = Kind::require(expected_provider)?;
        self.replace_title(
            id,
            &format!("New {} session", previous.label()),
            &format!("New {} session", provider.label()),
        )?;
        if let Some(binding) = &binding {
            self.provider_id(id, binding)?;
        }
        self.save_agent_preferences(id, &next)?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok((next, binding))
    }

    /// Retire only the outgoing switch or manual recap the destination accepted.
    pub fn settle_local_provider_handoff(
        &self,
        id: i64,
        provider: &str,
        source: Option<&ProviderSwitch>,
        prepared: &Handoff,
    ) -> Result<bool, String> {
        let tx = self.write_transaction()?;
        let (binding, mut settings) = self
            .agent_configuration(id)?
            .ok_or("Conversation no longer exists")?;
        if binding.provider != provider {
            return Ok(false);
        }
        match source {
            Some(source)
                if binding.project == source.cwd
                    && prepared.from == source.from
                    && settings
                        .pending_provider_switch
                        .as_ref()
                        .is_some_and(|current| {
                            current.from == source.from
                                && current.cwd == source.cwd
                                && current.provider_id == source.provider_id
                        }) =>
            {
                settings.pending_provider_switch = None;
            }
            None if settings.pending_provider_switch.is_none()
                && settings.handoff.as_ref() == Some(prepared) =>
            {
                settings.handoff = None;
            }
            _ => return Ok(false),
        }
        self.save_agent_preferences(id, &settings)?;
        tx.commit().map_err(|error| error.to_string())?;
        Ok(true)
    }

    #[cfg(test)]
    fn local_agent_binding(&self, id: i64) -> Result<Option<LocalAgentBinding>, String> {
        Ok(self.agent_configuration(id)?.map(|(binding, _)| binding))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bot_session_replacement_discards_only_the_current_owners_usage() {
        use crate::{agent::Settings, context::Usage};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("sessions.db");
        let store = Store::test(&path).unwrap();
        let session = store.create("codex", "/project").unwrap();
        let settings = Settings::default();
        store.save_agent_preferences(session.id, &settings).unwrap();
        store.provider_id(session.id, "original").unwrap();
        let usage = Usage {
            used: 95_000,
            window: Some(100_000),
        };
        store.save_context_usage(session.id, &usage).unwrap();
        let original = store.test_source(session.id).unwrap();
        for (provider, expected) in [
            ("claude", Some("original")),
            ("codex", Some("superseded-thread")),
            ("codex", None),
        ] {
            assert!(!store
                .record_provider_session(
                    &ProviderSource {
                        provider: provider.into(),
                        provider_id: expected.map(str::to_owned),
                        ..original.clone()
                    },
                    "wrong-thread",
                    true
                )
                .unwrap());
            let saved = store.session(session.id).unwrap().unwrap();
            assert_eq!(saved.provider_id.as_deref(), Some("original"));
            assert_eq!(store.context_usage(session.id).unwrap(), Some(usage));
        }
        assert!(store
            .record_provider_session(&original, "replacement", true)
            .unwrap());
        let saved = store.session(session.id).unwrap().unwrap();
        assert_eq!(saved.provider_id.as_deref(), Some("replacement"));
        assert_eq!(store.context_usage(session.id).unwrap(), None);
        let source = store.test_source(session.id).unwrap();
        let replacement_usage = Usage {
            used: 4_200,
            window: Some(272_000),
        };
        assert!(store
            .save_context_usage_if_owner(&source, &replacement_usage)
            .unwrap());
        for stale in [Some("original"), None] {
            let saved = store
                .save_context_usage_if_owner(
                    &crate::store::ProviderSource {
                        provider_id: stale.map(str::to_owned),
                        ..source.clone()
                    },
                    &usage,
                )
                .unwrap();
            assert!(!saved);
            assert_eq!(
                store.context_usage(session.id).unwrap(),
                Some(replacement_usage)
            );
        }
        let mut writer = store.start_turn_history(session.id).unwrap();
        let mut rows = Vec::new();
        assert!(store
            .end_missing_session(&source, &mut rows, &mut writer)
            .unwrap());
        assert!(!store
            .end_missing_session(&source, &mut Vec::new(), &mut writer)
            .unwrap());
        assert!(!store
            .save_context_usage_if_owner(&source, &replacement_usage)
            .unwrap());
        drop(store);
        let reopened = Store::test(&path).unwrap();
        assert_eq!(
            reopened.session(session.id).unwrap().unwrap().provider_id,
            None
        );
        assert_eq!(reopened.context_usage(session.id).unwrap(), None);
        assert_eq!(reopened.load(session.id).unwrap().rows, rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].role, "session-boundary");
    }

    #[test]
    fn observed_threads_preserve_replacements_and_follow_only_the_exact_outgoing_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agent.db");
        let open = { Store::test };
        let store = open(&path).unwrap();
        let id = store.create("omp", "/project").unwrap().id;
        let peer = open(&path).unwrap();
        let settings = Settings {
            revision: 3,
            ..Default::default()
        };
        store.save_agent_preferences(id, &settings).unwrap();
        store.provider_id(id, "source-thread").unwrap();
        let source = |provider_id: Option<&str>| ProviderSource {
            session: id,
            provider: "omp".into(),
            project: "/project".into(),
            provider_id: provider_id.map(str::to_owned),
            revision: 3,
        };
        store
            .save_context_usage(
                id,
                &crate::context::Usage {
                    used: 9000,
                    window: Some(10000),
                },
            )
            .unwrap();
        assert!(store
            .record_provider_session(&source(Some("source-thread")), "observed-thread", true)
            .unwrap());
        assert_eq!(
            peer.local_agent_binding(id)
                .unwrap()
                .unwrap()
                .provider_id
                .as_deref(),
            Some("observed-thread")
        );
        assert_eq!(peer.context_usage(id).unwrap(), None);
        assert_eq!(peer.agent_preferences(id).unwrap().unwrap().revision, 3);

        peer.provider_id(id, "replacement-thread").unwrap();
        assert!(!store
            .record_provider_session(&source(Some("observed-thread")), "stale-thread", true)
            .unwrap());
        assert_eq!(
            peer.local_agent_binding(id)
                .unwrap()
                .unwrap()
                .provider_id
                .as_deref(),
            Some("replacement-thread")
        );
        peer.save_agent_preferences(id, &settings).unwrap();
        peer.select_local_provider(id, "omp", Kind::Claude, selection(Kind::Omp, 4))
            .unwrap();
        assert!(!store
            .record_provider_session(
                &source(Some("observed-thread")),
                "stale-outgoing-thread",
                false
            )
            .unwrap());
        assert!(store
            .record_provider_session(
                &source(Some("replacement-thread")),
                "outgoing-thread",
                false
            )
            .unwrap());
        let selected = peer.local_agent_binding(id).unwrap().unwrap();
        assert_eq!(selected.provider, "claude");
        assert_eq!(selected.provider_id, None);
        let saved = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.revision, 4);
        assert_eq!(
            saved
                .pending_provider_switch
                .unwrap()
                .provider_id
                .as_deref(),
            Some("outgoing-thread")
        );
    }

    #[test]
    fn provider_feedback_preserves_new_choices_and_updates_the_exact_outgoing_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agent.db");
        let open = { Store::test };
        let store = open(&path).unwrap();
        let id = store.create("omp", "/project").unwrap().id;
        store.provider_id(id, "source-thread").unwrap();
        let settings = Settings {
            revision: 3,
            thinking: Some(false),
            service_tier: Some("fast".into()),
            fast: true,
            ..Default::default()
        };
        store.save_agent_preferences(id, &settings).unwrap();
        let source = || ProviderSource {
            session: id,
            provider: "omp".into(),
            project: "/project".into(),
            provider_id: Some("source-thread".into()),
            revision: 3,
        };
        let patch = ConfigurationPatch {
            model: Some("fixture/observed".into()),
            effort: Some("off".into()),
            fast: Some(false),
        };
        assert!(store
            .record_provider_configuration(&source(), &patch)
            .unwrap());
        let peer = open(&path).unwrap();
        let observed = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(observed.revision, 3);
        assert_eq!(observed.model.as_deref(), Some("fixture/observed"));
        assert!(!observed.fast);
        assert_eq!(observed.effort.as_deref(), Some("off"));
        assert_eq!(observed.service_tier.as_deref(), Some("fast"));
        assert_eq!(observed.thinking, Some(false));

        let mut newer = observed;
        newer.revision = 4;
        newer.model = Some("fixture/deliberate".into());
        newer.effort = Some("high".into());
        newer.fast = true;
        peer.save_agent_preferences(id, &newer).unwrap();
        assert!(!store
            .record_provider_configuration(&source(), &patch)
            .unwrap());
        let saved = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.model, newer.model);
        assert_eq!(saved.effort, newer.effort);
        assert!(saved.fast);
        let moved = ProviderSource {
            project: "/other-project".into(),
            revision: 4,
            ..source()
        };
        assert!(!store
            .record_provider_session(&moved, "foreign", true)
            .unwrap());
        assert!(!store.record_provider_configuration(&moved, &patch).unwrap());
        let changed_thread = ProviderSource {
            provider_id: Some("replacement-thread".into()),
            revision: 4,
            ..source()
        };
        assert!(!store
            .record_provider_configuration(&changed_thread, &patch)
            .unwrap());

        let next = Settings {
            revision: 5,
            model: Some("next-model".into()),
            pending_provider_switch: Some(ProviderSwitch {
                from: "omp".into(),
                cwd: "/project".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        peer.select_local_provider(id, "omp", Kind::Claude, next)
            .unwrap();
        assert!(store
            .record_provider_configuration(&source(), &patch)
            .unwrap());
        let selected = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(selected.model.as_deref(), Some("next-model"));
        assert!(!selected.fast);
        assert_eq!(selected.revision, 5);
        let pending = selected.pending_provider_switch.unwrap();
        assert_eq!(pending.provider_id.as_deref(), Some("source-thread"));
        assert_eq!(pending.model.as_deref(), Some("fixture/observed"));
        assert!(!pending.fast);
        assert_eq!(pending.effort.as_deref(), Some("off"));
    }

    #[test]
    fn a_failed_provider_observation_rolls_back_scalar_and_native_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agent.db");
        let store = Store::open_vorkspace(&path).unwrap();
        let id = store.create("omp", "/project").unwrap().id;
        let settings = Settings {
            revision: 3,
            ..Default::default()
        };
        store.save_agent_preferences(id, &settings).unwrap();
        store.conn.execute_batch("CREATE TRIGGER fail_observation BEFORE UPDATE OF preferences ON sessions BEGIN SELECT RAISE(ABORT, 'fixture failure'); END;").unwrap();
        let patch = ConfigurationPatch {
            model: Some("fixture/rejected".into()),
            fast: Some(true),
            ..Default::default()
        };
        assert!(store
            .record_provider_configuration(
                &ProviderSource {
                    session: id,
                    provider: "omp".into(),
                    project: "/project".into(),
                    provider_id: None,
                    revision: 3,
                },
                &patch
            )
            .is_err());
        let peer = Store::open_vorkspace(&path).unwrap();
        let saved = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.model, settings.model);
        assert_eq!(saved.fast, settings.fast);
        assert_eq!(saved.revision, settings.revision);
    }

    fn selection(from: Kind, revision: u64) -> Settings {
        Settings {
            revision,
            model: Some("chosen-model".into()),
            pending_provider_switch: Some(ProviderSwitch {
                from: from.id().into(),
                cwd: "/project".into(),
                provider_id: Some("stale-view-thread".into()),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn selection_commits_model_and_exact_outgoing_binding_or_rolls_back_both() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("self.db");
        let store = Store::open_vorkspace(&path).unwrap();
        let id = store.create("claude", "/project").unwrap().id;
        store.provider_id(id, "latest-outgoing-thread").unwrap();
        let original = Settings {
            revision: 1,
            model: Some("original-model".into()),
            effort: Some("high".into()),
            long_context: Some(true),
            ..Default::default()
        };
        store.save_agent_preferences(id, &original).unwrap();
        assert_eq!(
            store
                .agent_preferences(id)
                .unwrap()
                .unwrap()
                .effort
                .as_deref(),
            Some("high")
        );
        store.conn.execute_batch("CREATE TRIGGER reject_configuration BEFORE UPDATE OF preferences ON sessions BEGIN SELECT RAISE(ABORT,'forced failure'); END;").unwrap();

        assert!(store
            .select_local_provider(id, "claude", Kind::Codex, selection(Kind::Claude, 2))
            .is_err());
        let peer = Store::read_vorkspace(&path).unwrap();
        assert_eq!(
            peer.local_agent_binding(id).unwrap(),
            Some(LocalAgentBinding {
                project: "/project".into(),
                provider: "claude".into(),
                provider_id: Some("latest-outgoing-thread".into()),
            })
        );
        assert_eq!(peer.agent_preferences(id).unwrap().unwrap().revision, 1);
        store
            .conn
            .execute_batch("DROP TRIGGER reject_configuration")
            .unwrap();

        let writer = Store::open_vorkspace(&path).unwrap();
        let transaction = writer.write_transaction().unwrap();
        assert!(store
            .select_local_provider(id, "claude", Kind::Codex, selection(Kind::Claude, 2))
            .unwrap_err()
            .contains("chat is saving"));
        let busy: u64 = store
            .conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(busy, crate::database::SAVE_WAIT.as_millis() as u64);
        drop(transaction);

        let (selected, binding) = store
            .select_local_provider(id, "claude", Kind::Codex, selection(Kind::Claude, 2))
            .unwrap();
        assert!(binding.is_none());
        assert_eq!(
            selected
                .pending_provider_switch
                .as_ref()
                .unwrap()
                .provider_id
                .as_deref(),
            Some("latest-outgoing-thread")
        );
        store.configure_agent(id, "claude", &original).unwrap();
        assert_eq!(
            peer.local_agent_binding(id).unwrap(),
            Some(LocalAgentBinding {
                project: "/project".into(),
                provider: "codex".into(),
                provider_id: None
            })
        );
        let saved = peer.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.revision, 2);
        assert_eq!(saved.model.as_deref(), Some("chosen-model"));
        assert_eq!(saved.pending_provider_switch.unwrap().from, "claude");

        let mut return_to_claude = selection(Kind::Codex, 3);
        return_to_claude.model = original.model;
        let (reverted, binding) = store
            .select_local_provider(id, "codex", Kind::Claude, return_to_claude)
            .unwrap();
        assert_eq!(binding.as_deref(), Some("latest-outgoing-thread"));
        assert!(reverted.pending_provider_switch.is_none());
        assert_eq!(reverted.long_context, Some(true));
        assert_eq!(
            peer.local_agent_binding(id).unwrap(),
            Some(LocalAgentBinding {
                project: "/project".into(),
                provider: "claude".into(),
                provider_id: binding
            })
        );
    }

    #[test]
    fn settings_saved_from_a_stale_picker_keep_outgoing_provider_feedback() {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("omp", "/project").unwrap();
        let source = ProviderSource::new(&session, &Settings::default());
        let initial_feedback = ConfigurationPatch {
            model: Some("model-before-switch".into()),
            ..Default::default()
        };
        assert!(store
            .record_provider_configuration(&source, &initial_feedback)
            .unwrap());

        let id = session.id;
        let (mut picker, _) = store
            .select_local_provider(id, "omp", Kind::Claude, selection(Kind::Omp, 1))
            .unwrap();
        assert_eq!(
            picker
                .pending_provider_switch
                .as_ref()
                .unwrap()
                .model
                .as_deref(),
            Some("model-before-switch")
        );
        assert!(store
            .record_provider_session(&source, "outgoing-thread", false)
            .unwrap());
        let bound_source = ProviderSource {
            provider_id: Some("outgoing-thread".into()),
            ..source
        };
        let later_feedback = ConfigurationPatch {
            model: Some("model-after-switch".into()),
            effort: Some("high".into()),
            fast: Some(true),
        };
        assert!(store
            .record_provider_configuration(&bound_source, &later_feedback)
            .unwrap());

        picker.revision = 2;
        picker.access = crate::agent::AccessMode::ReadOnly;
        store.configure_agent(id, "claude", &picker).unwrap();
        let saved = store.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.access, crate::agent::AccessMode::ReadOnly);
        let pending = saved.pending_provider_switch.unwrap();
        assert_eq!(pending.provider_id.as_deref(), Some("outgoing-thread"));
        assert_eq!(pending.model, later_feedback.model);
        assert!(pending.fast);

        // An unavailable destination cannot accept a recap. The old source
        // stays resumable even if settings changed while trying the destination.
        let mut return_to_original = selection(Kind::Claude, 3);
        return_to_original.model = later_feedback.model;
        let (restored, binding) = store
            .select_local_provider(id, "claude", Kind::Omp, return_to_original)
            .unwrap();
        assert_eq!(binding.as_deref(), Some("outgoing-thread"));
        assert!(restored.fast);
        assert_eq!(restored.effort.as_deref(), Some("high"));
    }

    #[test]
    fn stale_settings_cannot_restore_a_handoff_and_explicit_dismiss_still_works() {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let id = store.create("codex", "/project").unwrap().id;
        let (mut picker, _) = store
            .select_local_provider(id, "codex", Kind::Claude, selection(Kind::Codex, 1))
            .unwrap();
        let handoff = Handoff {
            from: "codex".into(),
            brief: "A recap".into(),
        };
        let pending = picker.pending_provider_switch.as_ref().unwrap();
        let stale = ProviderSwitch {
            provider_id: Some("wrong-thread".into()),
            ..pending.clone()
        };
        assert!(!store
            .settle_local_provider_handoff(id, "claude", Some(&stale), &handoff)
            .unwrap());
        assert!(store
            .settle_local_provider_handoff(id, "claude", Some(pending), &handoff)
            .unwrap());

        picker.revision = 2;
        store.configure_agent(id, "claude", &picker).unwrap();
        let settled = store.agent_preferences(id).unwrap().unwrap();
        assert!(settled.pending_provider_switch.is_none());
        assert!(settled.handoff.is_none());

        let mut manual = Settings {
            handoff: Some(handoff.clone()),
            ..Default::default()
        };
        let manual_id = store
            .create_configured("claude", "/project", None, &manual)
            .unwrap()
            .id;
        assert!(store
            .settle_local_provider_handoff(manual_id, "claude", None, &handoff)
            .unwrap());
        manual.revision = 1;
        store.configure_agent(manual_id, "claude", &manual).unwrap();
        assert!(store
            .agent_preferences(manual_id)
            .unwrap()
            .unwrap()
            .handoff
            .is_none());

        let (shown, _) = store
            .select_local_provider(id, "claude", Kind::Omp, selection(Kind::Claude, 4))
            .unwrap();
        let mut newer = shown.clone();
        newer.revision = 5;
        newer.model = Some("newer-user-choice".into());
        store.configure_agent(id, "omp", &newer).unwrap();
        store
            .dismiss_local_provider_handoff(id, "omp", &shown)
            .unwrap();
        let dismissed = store.agent_preferences(id).unwrap().unwrap();
        assert!(dismissed.pending_provider_switch.is_none());
        assert_eq!(dismissed.model, newer.model);
        assert_eq!(dismissed.revision, newer.revision);
    }

    #[test]
    fn a_claimed_prompt_can_save_after_switch_without_changing_the_next_turn() {
        use crate::{
            store::{Prompt, SubmissionInput},
            transcript::Transcript,
        };

        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        let id = session.id;
        let old = Settings {
            plan: true,
            ..Default::default()
        };
        let source = ProviderSource::new(&session, &old);
        let reserve = |attempt: &str| {
            store
                .reserve_submission(
                    &source,
                    SubmissionInput {
                        attempt_id: attempt.into(),
                        user_turn_id: attempt.into(),
                        payload_json: "{}".into(),
                        user_turn: Some(
                            serde_json::json!({"id":attempt,"role":"user","text":"hello"}),
                        ),
                    },
                )
                .unwrap();
        };
        reserve("claimed");
        reserve("still-reserved");
        assert!(
            store
                .dispatch_submission(&source, "claimed")
                .unwrap()
                .claimed
        );
        let mut writer = store.start_turn_history(id).unwrap();
        let mut next = selection(Kind::Codex, 1);
        next.plan = true;
        store
            .select_local_provider(id, "codex", Kind::Claude, next)
            .unwrap();
        assert!(store
            .dispatch_submission(&source, "still-reserved")
            .is_err());

        let mut turn = Transcript::default();
        turn.begin("user");
        turn.append("hello");
        let receipt = crate::agent::TurnInfo::default();
        let write = |source, attempt, writer: &mut crate::store::TurnHistory| {
            store.write_turn_rows(
                id,
                0,
                &turn.rows,
                Some(Prompt::Initial {
                    source,
                    attempt,
                    title: None,
                    settings: &old,
                    receipt: &receipt,
                }),
                writer,
            )
        };
        assert!(write(&source, "still-reserved", &mut writer).is_err());
        let changed_project = ProviderSource {
            project: "/different".into(),
            ..source.clone()
        };
        assert!(write(&changed_project, "claimed", &mut writer).is_err());
        write(&source, "claimed", &mut writer).unwrap();
        assert_eq!(store.load(id).unwrap().rows, turn.rows);
        let saved = store.agent_preferences(id).unwrap().unwrap();
        assert_eq!(saved.model.as_deref(), Some("chosen-model"));
        assert!(saved.plan);
        assert_eq!(saved.pending_provider_switch.unwrap().from, "codex");
    }

    #[test]
    fn delayed_handoff_settlement_cannot_clear_a_new_provider_selection() {
        let store = Store::test(std::path::Path::new(":memory:")).unwrap();
        let id = store.create("codex", "/project").unwrap().id;
        let (selected, _) = store
            .select_local_provider(id, "codex", Kind::Claude, selection(Kind::Codex, 1))
            .unwrap();
        let source = selected.pending_provider_switch.unwrap();
        let ready = Handoff {
            from: "codex".into(),
            brief: "A prepared recap".into(),
        };
        store
            .select_local_provider(id, "claude", Kind::Omp, selection(Kind::Claude, 2))
            .unwrap();
        assert!(!store
            .settle_local_provider_handoff(id, "claude", Some(&source), &ready)
            .unwrap());
        let successor = store.agent_preferences(id).unwrap().unwrap();
        assert_eq!(successor.revision, 2);
        assert_eq!(successor.pending_provider_switch.unwrap().from, "codex");
    }
}
