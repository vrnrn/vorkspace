//! App services with longer lifetimes than individual views and tabs.
mod notifications;
mod preferences;
mod reminders;
pub(super) use reminders::ReminderEdit;
mod scheduler;
mod sessions;
mod settings_writes;

use self::settings_writes::SettingsWrites;
use super::*;
use crate::bots::{PreparedRoster, SharedRoster};
use gpui::{AppContext as _, EventEmitter, WeakEntity};

#[derive(Default)]
pub(crate) struct PreparedCore {
    data_dir: Option<std::path::PathBuf>,
    roster: Option<PreparedRoster>,
    reminders: Vec<vorkspace_core::store::Reminder>,
}

impl PreparedCore {
    pub(crate) fn read(store: &vorkspace_core::store::Store) -> Self {
        Self {
            data_dir: store.data_dir().map(std::path::Path::to_path_buf),
            roster: Some(PreparedRoster::read(store)),
            reminders: store.reminders().unwrap_or_default(),
        }
    }
}

pub(crate) struct AppCore {
    pub(super) store: Database,
    data_dir: Option<std::path::PathBuf>,
    writes: Arc<SettingsWrites>,
    settings_flush: Option<gpui::Task<()>>,
    settings_flush_again: bool,
    pub(super) bot_roster: Entity<SharedRoster>,
    pub(super) checkouts: Entity<crate::git_status::CheckoutCatalog>,
    pub(super) quick_shortcut: crate::composer::quick_composer::Shortcut,
    scheduler_clock: Option<gpui::Task<()>>,
    reminders: reminders::ReminderSchedule,
    pub(super) notification_permission: crate::notifications::delivery::Permission,
    notification_permission_probe: Option<gpui::Task<()>>,
    notification_clicks: Option<gpui::Task<()>>,
    automation_service: Option<super::automation_runs::ServiceHandle>,
    automation_opening: Option<gpui::Task<()>>,
    session_deletions: HashSet<i64>,
    pub(super) project_deletions: Arc<Mutex<HashSet<String>>>,
    metadata_writes: HashSet<i64>,
    pub(super) session_installs: crate::session_install::Registry,
    shell: Option<WeakEntity<Shell>>,
    last_layout: Option<Arc<String>>,
    /// The agent app bridge: one socket for the application.
    pub(crate) bridge: Option<vorkspace_core::bot::bridge::Server>,
}

/// Isolated stores in tests have independent service lifetimes.
#[derive(Default)]
struct Installed(HashMap<usize, Entity<AppCore>>);
impl gpui::Global for Installed {}

pub(crate) fn bot_write_barriers(cx: &mut App) -> Vec<async_channel::Receiver<()>> {
    let rosters = cx
        .try_global::<Installed>()
        .map(|installed| {
            installed
                .0
                .values()
                .map(|core| core.read(cx).bot_roster.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    rosters
        .into_iter()
        .filter_map(|roster| roster.update(cx, |roster, cx| roster.write_barrier(cx)))
        .collect()
}

pub(crate) fn reminder_write_barriers(cx: &mut App) -> Vec<async_channel::Receiver<()>> {
    let cores = cx
        .try_global::<Installed>()
        .map(|installed| installed.0.values().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    cores
        .into_iter()
        .filter_map(|core| core.update(cx, |core, _| core.reminder_write_barrier()))
        .collect()
}

fn store_key(store: &Database) -> usize {
    Arc::as_ptr(store) as *const () as usize
}

impl AppCore {
    /// The application's core, created on first use from saved definitions.
    pub(crate) fn get(store: &Database, cx: &mut App) -> Entity<AppCore> {
        let key = store_key(store);
        if let Some(core) = cx.try_global::<Installed>().and_then(|i| i.0.get(&key)) {
            return core.clone();
        }
        let prepared = locked(store)
            .map(|db| PreparedCore::read(&db))
            .unwrap_or_default();
        Self::install(store, prepared, cx)
    }

    pub(crate) fn install(
        store: &Database,
        prepared: PreparedCore,
        cx: &mut App,
    ) -> Entity<AppCore> {
        let key = store_key(store);
        if let Some(core) = cx.try_global::<Installed>().and_then(|i| i.0.get(&key)) {
            return core.clone();
        }
        let PreparedCore {
            data_dir,
            roster,
            reminders,
        } = prepared;
        let writes = Arc::new(SettingsWrites::default());
        let quit_writes = writes.clone();
        let quit_store = store.clone();
        cx.on_app_quit(move |cx| {
            let writes = quit_writes.clone();
            let store = quit_store.clone();
            cx.background_executor().spawn(async move {
                if let Err(error) = writes.flush(&store) {
                    eprintln!("Could not save workspace settings on quit: {error}");
                }
            })
        })
        .detach();
        let bot_roster = match roster {
            Some(roster) => SharedRoster::install_prepared(store.clone(), roster, cx),
            None => SharedRoster::install(store.clone(), cx),
        };
        let checkouts = cx.new(|_| crate::git_status::CheckoutCatalog::default());
        let core = cx.new(|_| AppCore {
            store: store.clone(),
            data_dir,
            writes,
            settings_flush: None,
            settings_flush_again: false,
            bot_roster,
            checkouts,
            quick_shortcut: Default::default(),
            scheduler_clock: None,
            reminders: reminders::ReminderSchedule::new(reminders),
            notification_permission: crate::notifications::delivery::Permission::Unsupported,
            notification_permission_probe: None,
            notification_clicks: None,
            automation_service: None,
            automation_opening: None,
            session_deletions: HashSet::new(),
            project_deletions: Default::default(),
            metadata_writes: HashSet::new(),
            session_installs: Default::default(),
            shell: None,
            last_layout: None,
            bridge: None,
        });
        cx.default_global::<Installed>().0.insert(key, core.clone());
        core
    }

    fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref()?.upgrade()
    }

    fn start_bridge(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.bridge.is_some() {
            return Ok(());
        }
        let (server, calls) = vorkspace_core::bot::bridge::Server::start()?;
        self.bridge = Some(server);
        cx.spawn(async move |_, cx| {
            while let Ok(call) = calls.recv().await {
                cx.update(|cx| {
                    if let Some(target) = workspace_target(cx).and_then(|w| w.downcast::<Shell>()) {
                        let _ = target.update(cx, |shell, window, cx| {
                            shell.handle_app_call(call, window, cx)
                        });
                    }
                });
            }
        })
        .detach();
        Ok(())
    }
}

impl Shell {
    pub(super) fn project_is_deleting(&self, path: &str, cx: &App) -> bool {
        self.app_core.as_ref().is_some_and(|core| {
            core.read(cx)
                .project_deletions
                .lock()
                .unwrap()
                .iter()
                .any(|root| super::project_delete::within(path, root))
        })
    }

    pub(super) fn allow_project_entry(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        let error = if self.project_is_deleting(path, cx) {
            "This project is being deleted."
        } else if vorkspace_core::worktree_management::is_being_removed(path) {
            "This worktree is being removed."
        } else {
            return true;
        };
        self.error = Some(error.into());
        cx.notify();
        false
    }

    /// Joins this window to the application's shared state. The first
    /// window seeds it from its own (possibly migrated) definitions.
    pub(super) fn adopt_app_core(&mut self, core: Entity<AppCore>, cx: &mut Context<Self>) {
        self.observe_reminders(&core, cx);
        self.observations.push(cx.subscribe(
            &core,
            |this, _, ready: &scheduler::AutomationServiceReady, cx| {
                this.automation_service_ready(ready.0.clone(), cx);
            },
        ));
        let me = cx.weak_entity();
        core.update(cx, |core, cx| {
            core.shell = Some(me);
            core.start_scheduler_clock(cx);
            core.start_reminders(cx);
        });
        let release = core.downgrade();
        cx.on_release(move |_, cx| {
            let _ = release.update(cx, |core, _| {
                core.scheduler_clock = None;
                core.notification_clicks = None;
                core.reminders.stop_discovery();
            });
        })
        .detach();
        self.app_core = Some(core);
    }

    pub(super) fn unsaved_window_edits(&self, cx: &mut Context<Self>) -> bool {
        self.unsaved_files(cx) || !self.prepare_notes_close(cx)
    }

    pub(super) fn init_app_bridge(&mut self, cx: &mut Context<Self>) {
        // GPUI's deterministic executor cannot be woken by an OS socket thread.
        // Command tests exercise the same dispatcher directly without a listener.
        if cx.is_test() {
            return;
        }
        let Some(core) = self.app_core.clone() else {
            return;
        };
        if let Err(error) = core.update(cx, |core, cx| core.start_bridge(cx)) {
            self.error = Some(format!("Operator app access: {error}"));
        }
    }

    /// The environment that lets session `id`'s agent reach the bridge.
    pub(super) fn bridge_environment(&self, id: i64, cx: &App) -> Option<HashMap<String, String>> {
        let core = self.app_core.as_ref()?.read(cx);
        core.bridge.as_ref().map(|bridge| bridge.environment(id))
    }
}

#[cfg(test)]
mod tests;
