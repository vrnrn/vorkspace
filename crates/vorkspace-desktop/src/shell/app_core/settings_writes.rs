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
    pub(in crate::shell) fn save_window_state(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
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
    pub(in crate::shell) fn retry_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_need_retry && self.settings_flush.is_none() {
            self.settings_need_retry = false;
            self.flush_settings(cx);
        }
    }

    fn flush_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_flush.is_some() {
            self.settings_flush_again = true;
            return;
        }
        let writes = self.writes.clone();
        let store = self.store.clone();
        let executor = cx.background_executor().clone();
        let work = cx.background_executor().spawn(async move {
            match writes.flush(&store) {
                Ok(expired) => Ok(expired),
                Err(_) => {
                    // No lock is held during the wait. Flush the newest layout,
                    // including edits made since the first write.
                    executor.timer(std::time::Duration::from_millis(250)).await;
                    writes.flush(&store)
                }
            }
        });
        self.settings_flush = Some(cx.spawn(async move |core, cx| {
            let result = work.await;
            let _ = core.update(cx, |core, cx| {
                core.settings_flush = None;
                if result == Ok(true) {
                    core.bot_roster
                        .update(cx, |shared, cx| shared.refresh_team(cx));
                }
                if std::mem::take(&mut core.settings_flush_again) && core.writes.has_pending() {
                    core.flush_settings(cx);
                    return;
                }
                let retry = result.is_err() && core.writes.has_pending();
                if std::mem::replace(&mut core.settings_need_retry, retry) != retry
                    && let Some(window) = core.shell()
                {
                    window.update(cx, |_, cx| cx.notify());
                }
            });
        }));
    }
}
