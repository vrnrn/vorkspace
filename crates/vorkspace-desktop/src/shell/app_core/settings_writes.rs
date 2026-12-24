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

    fn commit(&self, store: &Database, layout: &str) -> Result<(), String> {
        let store = locked(store)?;
        store.save_ui_state(layout)?;
        *self.pending.lock().unwrap() = None;
        Ok(())
    }

    pub(super) fn flush(&self, store: &Database) -> Result<(), String> {
        // Read the pending value under the same store lock as durable commits.
        // Never clear a newer layout staged while the disk write was in flight.
        let store = locked(store)?;
        let Some(layout) = self.pending.lock().unwrap().clone() else {
            return Ok(());
        };
        store.save_ui_state(&layout)?;
        let mut pending = self.pending.lock().unwrap();
        if pending
            .as_ref()
            .is_some_and(|value| Arc::ptr_eq(value, &layout))
        {
            *pending = None;
        }
        Ok(())
    }
}

impl Shell {
    /// The deletion transaction writes its own layout. A flush which has already
    /// read the old value holds the store lock and must finish before that commit.
    pub(in crate::shell) fn hold_layout_for_removal(
        &mut self,
        key: String,
        cx: &mut Context<Self>,
    ) {
        self.deleting_project = Some(key);
        self.app_core.as_ref().unwrap().update(cx, |core, _| {
            *core.writes.pending.lock().unwrap() = None;
            core.last_layout = None;
        });
    }

    pub(in crate::shell) fn save_window_state(
        &mut self,
        next: Option<Workspace>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let durable = next.is_some();
        // The completion path publishes the latest navigation in either outcome.
        if self.deleting_project.is_some() {
            return if durable {
                Err("Wait for project removal to finish.".into())
            } else {
                Ok(())
            };
        }
        let workspace = next.as_ref().unwrap_or(&self.workspace);
        let layout = serde_json::to_string(workspace).map_err(|error| error.to_string())?;
        let core = self.app_core.as_ref().expect("initialized shell");
        core.update(cx, |core, cx| {
            if durable {
                core.writes.commit(&core.store, &layout)?;
            } else if core.last_layout.as_deref() == Some(&layout) {
                return Ok::<_, String>(());
            }
            let layout = Arc::new(layout);
            if !durable {
                *core.writes.pending.lock().unwrap() = Some(layout.clone());
                core.flush_settings(cx);
            }
            core.last_layout = Some(layout);
            core.publish_preferences(&workspace.preferences, false, cx);
            Ok(())
        })?;
        if let Some(next) = next {
            self.workspace = next;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::shell) fn latest_window_layout(&self, cx: &App) -> String {
        self.app_core
            .as_ref()
            .unwrap()
            .read(cx)
            .last_layout
            .as_deref()
            .expect("saved layout")
            .clone()
    }
}

impl AppCore {
    pub(in crate::shell) fn flush_pending(&self, cx: &App) -> vorkui::Task<Result<(), String>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_durable_archive_supersedes_the_queued_layout() {
        let database = Arc::new(Mutex::new(
            vorkspace_core::store::Store::test(std::path::Path::new(":memory:")).unwrap(),
        ));
        let writes = SettingsWrites::default();
        *writes.pending.lock().unwrap() = Some(Arc::new(r#"{"project":"/old"}"#.into()));
        let current = r#"{"project":"/new"}"#;
        writes.commit(&database, current).unwrap();
        writes.flush(&database).unwrap();
        assert_eq!(
            locked(&database).unwrap().ui_state().unwrap().as_deref(),
            Some(current)
        );
        assert!(!writes.has_pending());
    }
}
