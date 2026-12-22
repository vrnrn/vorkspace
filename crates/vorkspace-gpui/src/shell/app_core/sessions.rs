//! Hold new, deleting and editing sessions out of competing operations.
use super::*;

impl Shell {
    pub(in crate::shell) fn session_available_here(&self, id: i64, cx: &Context<Self>) -> bool {
        self.session_available_for_install(id, None, cx)
    }

    pub(in crate::shell) fn session_available_for_install(
        &self,
        id: i64,
        install: Option<&crate::session_install::Install>,
        cx: &Context<Self>,
    ) -> bool {
        self.can_open_session(id, install, cx)
            && self
                .app_core
                .as_ref()
                .is_none_or(|core| !core.read(cx).metadata_writes.contains(&id))
    }

    // Viewing a conversation while its title or pin saves is harmless.
    // Only competing writes need to wait for metadata.
    pub(in crate::shell) fn can_open_session(
        &self,
        id: i64,
        install: Option<&crate::session_install::Install>,
        cx: &App,
    ) -> bool {
        self.app_core.as_ref().is_none_or(|core| {
            let core = core.read(cx);
            !core.session_deletions.contains(&id) && core.session_installs.permits(id, install)
        })
    }

    pub(in crate::shell) fn begin_session_metadata(&self, ids: &[i64], cx: &mut Context<Self>) {
        if let Some(core) = &self.app_core {
            core.update(cx, |core, _| {
                core.metadata_writes.extend(ids.iter().copied())
            });
        }
    }

    pub(in crate::shell) fn finish_session_metadata(&self, ids: &[i64], cx: &mut Context<Self>) {
        if let Some(core) = &self.app_core {
            core.update(cx, |core, _| {
                for id in ids {
                    core.metadata_writes.remove(id);
                }
            });
        }
    }

    pub(in crate::shell) fn publish_groups(&mut self, project: String, cx: &mut Context<Self>) {
        match locked(&self.store).and_then(|store| store.groups(&project)) {
            Ok(groups) => {
                let folders = Arc::new(super::super::session_groups::FolderIndex::new(groups));
                self.sidebar.groups.insert(project, folders);
            }
            Err(error) => {
                self.error = Some(format!("Could not refresh the project folders: {error}"))
            }
        }
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = owner.update(cx, |shell, cx| {
                shell.invalidate_chrome(cx);
                cx.notify();
            });
        });
    }

    pub(in crate::shell) fn session_install(&self, cx: &App) -> crate::session_install::Install {
        self.app_core
            .as_ref()
            .expect("registered workspace window")
            .read(cx)
            .session_installs
            .begin()
    }

    pub(in crate::shell) fn release_live_session(&mut self, id: i64, cx: &mut Context<Self>) {
        self.sessions.remove(&id);
        self.visible_chats.remove(&id);
        self.release_session_notice(id, cx);
        self.resume_automation_reuse(id, cx);
    }

    pub(in crate::shell) fn reserve_session_deletion(
        &self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.session_available_here(id, cx) {
            return false;
        }
        self.app_core
            .as_ref()
            .is_none_or(|core| core.update(cx, |core, _| core.session_deletions.insert(id)))
    }

    pub(in crate::shell) fn release_session_deletion(&self, id: i64, cx: &mut Context<Self>) {
        if let Some(core) = &self.app_core {
            core.update(cx, |core, _| core.session_deletions.remove(&id));
        }
    }
}
