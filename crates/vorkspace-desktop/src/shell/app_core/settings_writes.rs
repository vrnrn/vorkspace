//! A single pending layout. Navigation never waits for an earlier background save.
use super::*;

#[derive(Default)]
pub(super) struct SettingsWrites {
    pending: Mutex<Option<Arc<String>>>,
}

impl SettingsWrites {
    fn has_pending(&self) -> bool {
        self.pending.lock().unwrap().is_some()
    }

    pub(super) fn flush(&self, store: &Database) -> Result<bool, String> {
        // Read the pending value under the store lock, as project removal clears it.
        // Never clear a newer layout staged while the disk write was in flight.
        let store = locked(store)?;
        let Some(layout) = self.pending.lock().unwrap().clone() else {
            return Ok(false);
        };
        let expired = store.save_ui_state_with_hires(&layout)?;
        let mut pending = self.pending.lock().unwrap();
        if pending
            .as_ref()
            .is_some_and(|value| Arc::ptr_eq(value, &layout))
        {
            *pending = None;
        }
        Ok(expired)
    }
}

impl Shell {
    /// The deletion transaction writes its own layout. A flush which has already
    /// read the old value holds the store lock and must finish before that commit.
    #[cfg(test)]
    pub(in crate::shell) fn hold_layout_for_removal(
        &mut self,
        key: String,
        cx: &mut Context<Self>,
    ) {
        self.deleting_project = Some(key);
        self.app_core.update(cx, |core, _| {
            *core.writes.pending.lock().unwrap() = None;
            core.last_layout = None;
        });
    }

    pub(in crate::shell) fn save_window_state(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // Project removal publishes the latest navigation when it completes.
        if self.deleting_project.is_some() {
            return Ok(());
        }
        let layout = serde_json::to_string(&self.workspace).map_err(|error| error.to_string())?;
        self.app_core.update(cx, |core, cx| {
            if core.last_layout.as_deref() == Some(&layout) {
                return;
            }
            let layout = Arc::new(layout);
            *core.writes.pending.lock().unwrap() = Some(layout.clone());
            core.flush_settings(cx);
            core.last_layout = Some(layout);
            core.publish_preferences(&self.workspace.preferences, false, cx);
        });
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::shell) fn latest_window_layout(&self, cx: &App) -> String {
        self.app_core
            .read(cx)
            .last_layout
            .as_deref()
            .expect("saved layout")
            .clone()
    }
}

impl AppCore {
    pub(in crate::shell) fn flush_pending(&self, cx: &App) -> vorkui::Task<Result<bool, String>> {
        let writes = self.writes.clone();
        let store = self.store.clone();
        cx.background_executor()
            .spawn(async move { writes.flush(&store) })
    }

    pub(super) fn flush_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_flush.is_some() {
            self.settings_flush_again = true;
            return;
        }
        let work = self.flush_pending(cx);
        self.settings_flush = Some(cx.spawn(async move |core, cx| {
            let result = work.await;
            let _ = core.update(cx, |core, cx| {
                core.settings_flush = None;
                if result == Ok(true) {
                    core.bot_roster
                        .update(cx, |shared, cx| shared.refresh_team(cx));
                }
                if let Err(error) = result {
                    core.last_layout = None;
                    if let Some(window) = core.shell() {
                        window.update(cx, |shell, cx| {
                            shell.error =
                                Some(format!("Could not save workspace settings: {error}"));
                            cx.notify();
                        });
                    }
                }
                if std::mem::take(&mut core.settings_flush_again) && core.writes.has_pending() {
                    core.flush_settings(cx);
                }
            });
        }));
    }
}
