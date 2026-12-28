//! App services with longer lifetimes than individual views and tabs.
mod notifications;
mod preferences;
mod sessions;
mod settings_writes;

use self::settings_writes::SettingsWrites;
use super::*;
use crate::bots::{PreparedRoster, SharedRoster};
use vorkui::{AppContext as _, WeakEntity};

#[derive(Default)]
pub(crate) struct PreparedCore {
    roster: Option<PreparedRoster>,
}

impl PreparedCore {
    pub(crate) fn read(store: &vorkspace_core::store::Store) -> Self {
        Self {
            roster: Some(PreparedRoster::read(store)),
        }
    }
}

pub(crate) struct AppCore {
    pub(super) store: Database,
    writes: Arc<SettingsWrites>,
    settings_flush: Option<vorkui::Task<()>>,
    settings_flush_again: bool,
    pub(super) bot_roster: Entity<SharedRoster>,
    pub(super) notification_permission: crate::notifications::delivery::Permission,
    notification_permission_probe: Option<vorkui::Task<()>>,
    notification_clicks: Option<vorkui::Task<()>>,
    session_deletions: HashSet<i64>,
    metadata_writes: HashSet<i64>,
    pub(super) session_installs: crate::session_install::Registry,
    shell: Option<WeakEntity<Shell>>,
    last_layout: Option<Arc<String>>,
}

/// Keep application services alive through quit, including independent test stores.
#[derive(Default)]
struct Installed(Vec<Entity<AppCore>>);
impl vorkui::Global for Installed {}

pub(crate) fn bot_write_barriers(cx: &mut App) -> Vec<async_channel::Receiver<()>> {
    let rosters = cx
        .try_global::<Installed>()
        .map(|installed| {
            installed
                .0
                .iter()
                .map(|core| core.read(cx).bot_roster.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    rosters
        .into_iter()
        .filter_map(|roster| roster.update(cx, |roster, cx| roster.write_barrier(cx)))
        .collect()
}

impl AppCore {
    pub(crate) fn install(
        store: &Database,
        prepared: PreparedCore,
        cx: &mut App,
    ) -> Entity<AppCore> {
        let PreparedCore { roster } = prepared;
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
        let core = cx.new_entity(|_| AppCore {
            store: store.clone(),
            writes,
            settings_flush: None,
            settings_flush_again: false,
            bot_roster,
            notification_permission: crate::notifications::delivery::Permission::Unsupported,
            notification_permission_probe: None,
            notification_clicks: None,
            session_deletions: HashSet::new(),
            metadata_writes: HashSet::new(),
            session_installs: Default::default(),
            shell: None,
            last_layout: None,
        });
        cx.default_global::<Installed>().0.push(core.clone());
        core
    }

    fn shell(&self) -> Option<Entity<Shell>> {
        self.shell.as_ref()?.upgrade()
    }
}

impl Shell {
    pub(super) fn project_is_deleting(&self, path: &str) -> bool {
        self.deleting_project
            .as_deref()
            .is_some_and(|root| vorkspace_core::files::is_equal_or_inside(path, root))
    }

    pub(super) fn allow_project_entry(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if !self.project_is_deleting(path) {
            return true;
        }
        self.error = Some("The folder’s session history is being removed.".into());
        cx.notify();
        false
    }

    pub(super) fn bind_app_core(&self, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        self.app_core.update(cx, |core, _| core.shell = Some(me));
        let release = self.app_core.downgrade();
        cx.on_release(move |_, cx| {
            let _ = release.update(cx, |core, _| {
                core.shell = None;
                core.notification_clicks = None;
            });
        })
        .detach();
    }
}
