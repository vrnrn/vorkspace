//! Conservative project removal: only exact local conversations are deleted.
use super::*;

use vorkspace_core::{
    files::is_equal_or_inside as within,
    store::project::{check_bots, session_ids},
};
struct ProjectDeleteLease {
    store: Database,
    path: String,
}
impl Drop for ProjectDeleteLease {
    fn drop(&mut self) {
        if let Ok(mut store) = locked(&self.store) {
            store.end_project_deletion(&self.path);
        }
    }
}

impl Shell {
    fn project_session_scope(&self, path: &str, cx: &App) -> Result<Vec<i64>, String> {
        session_ids(
            path,
            self.directory
                .read(cx)
                .rows
                .values()
                .map(|row| &row.summary),
        )
    }
    pub(super) fn finish_project_creation(&mut self, key: &str) {
        if let Some(count) = self.pending_project_creations.get_mut(key) {
            *count -= 1;
            if *count == 0 {
                self.pending_project_creations.remove(key);
            }
        }
    }

    fn project_delete_guard(
        &self,
        path: &str,
        ids: &[i64],
        cx: &Context<Self>,
    ) -> Result<(), String> {
        let key = vorkspace_core::files::path_key(path);
        if !self
            .workspace
            .projects
            .iter()
            .any(|p| vorkspace_core::files::path_key(p) == key)
            || self.deleting_project.is_some()
        {
            return Err("The project is no longer available or is already being deleted.".into());
        }
        self.other_project(path)?;
        if self
            .pending_project_creations
            .get(&key)
            .copied()
            .unwrap_or(0)
            > 0
        {
            return Err("Wait for pending conversations before deleting.".into());
        }
        if let Some(bots) = &self.bots {
            check_bots(&bots.read(cx).roster, path, ids)?;
        }
        if ids.iter().any(|id| {
            self.deleting.contains(id)
                || self.session_metadata(*id, cx).busy
                || self.session_has_open_files(*id, cx)
        }) {
            return Err("Stop active conversations and close their files first.".into());
        }
        if self.workspace.app_panes.iter().any(|(&id, pane)| {
            pane.layout_project()
                .is_some_and(|project| within(project, path))
                && self.workspace.tab_of(id).is_some()
        }) {
            return Err("Close this project's file panes before deleting it.".into());
        }
        Ok(())
    }
    /// Another project to select when removing `path`, which may be selected.
    fn other_project(&self, path: &str) -> Result<String, String> {
        let key = vorkspace_core::files::path_key(path);
        self.workspace
            .projects
            .iter()
            .find(|p| {
                let candidate = vorkspace_core::files::path_key(p);
                candidate != key
                    && !self.project_is_deleting(p)
                    && self.workspace.is_project_available(p)
            })
            .cloned()
            .ok_or_else(|| "Open another project before removing this one.".into())
    }

    /// Selects another project if `path` is selected, so the project being
    /// removed can be the one on screen.
    fn leave_project(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if vorkspace_core::files::path_key(&self.workspace.project)
            == vorkspace_core::files::path_key(path)
        {
            let other = self.other_project(path)?;
            let destination = vorkspace_core::files::path_key(&other);
            self.select_project(other, window, cx);
            if vorkspace_core::files::path_key(&self.workspace.project) != destination {
                return Err("Could not switch to another project. Try again.".into());
            }
        }
        Ok(())
    }

    /// Archiving hides a project; its idle tabs stay, hidden with it, and
    /// return when it is restored. A project with running work cannot be archived.
    pub(super) fn archive_project(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = vorkspace_core::files::path_key(path);
        let busy = self.directory.read(cx).rows.values().any(|row| {
            within(&row.summary.cwd, path) && self.session_metadata(row.summary.id, cx).busy
        });
        if busy {
            self.error =
                Some("Stop this project's running conversations before archiving it.".into());
            cx.notify();
            return;
        }
        if let Err(error) = self.leave_project(path, window, cx) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        let mut next = self.workspace.clone();
        next.projects
            .retain(|p| vorkspace_core::files::path_key(p) != key);
        next.project_archive.insert(key, true);
        self.commit_project_archive(next, cx);
    }

    pub(super) fn confirm_delete_project(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = match self.project_session_scope(&path, cx).and_then(|ids| {
            self.project_delete_guard(&path, &ids, cx)?;
            Ok(ids)
        }) {
            Ok(ids) => ids,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        let detail = format!(
            "Delete {} saved conversations in this project and remove it from the rail? This cannot be undone. The folder, its files and other projects stay on disk.",
            ids.len()
        );
        let answer = window.prompt(
            vorkui::PromptLevel::Warning,
            &format!("Delete ‘{}’?", self.project_label(&path)),
            Some(&detail),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = this.begin_project_delete(path, ids, window, cx) {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn begin_project_delete(
        &mut self,
        path: String,
        ids: Vec<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.project_session_scope(&path, cx)? != ids {
            return Err(
                "Conversations changed after confirmation. Review them and try again.".into(),
            );
        }
        self.project_delete_guard(&path, &ids, cx)?;
        let mut next = self.workspace.clone();
        next.remove_project(&path, &ids);
        let layout = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        locked(&self.store)?.begin_project_deletion(&path)?;
        let lease = ProjectDeleteLease {
            store: self.store.clone(),
            path: path.clone(),
        };
        for (i, id) in ids.iter().enumerate() {
            if !self.reserve_session_deletion(*id, cx) {
                for id in &ids[..i] {
                    self.release_session_deletion(*id, cx);
                }
                return Err("A conversation is being updated. Try again when it finishes.".into());
            }
        }
        self.hold_layout_for_removal(vorkspace_core::files::path_key(&path), cx);
        self.deleting.extend(ids.iter().copied());
        let previous = self.sidebar.group_writes.take();
        self.sidebar.group_writes = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let (result, ids, _lease) = cx
                .background_executor()
                .spawn(async move {
                    let result = locked(&lease.store)
                        .and_then(|store| store.delete_project(&lease.path, &ids, &layout));
                    (result, ids, lease)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                for id in &ids {
                    this.deleting.remove(id);
                    this.release_session_deletion(*id, cx);
                }
                this.deleting_project = None;
                if let Err(error) = result {
                    this.error = Some(error);
                } else {
                    let selected = vorkspace_core::files::path_key(&this.workspace.project)
                        == vorkspace_core::files::path_key(&path);
                    this.workspace.remove_project(&path, &ids);
                    this.forget_sessions(&ids, cx);
                    this.sidebar.groups.remove(&path);
                    if selected {
                        if let Some(active) = this.workspace.active {
                            this.open(active, window, cx);
                        } else {
                            this.select_project(this.workspace.project.clone(), window, cx);
                        }
                    }
                }
                this.persist(cx);
                this.sync_settings(cx);
                cx.notify();
            });
        }));
        cx.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
