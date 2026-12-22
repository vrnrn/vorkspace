//! Publish shared preferences once and apply effects at their process owner.
use super::*;
use vorkspace_ui::preferences::Preferences;

impl AppCore {
    pub(in crate::shell) fn initialize_preferences(
        &mut self,
        workspace: &Workspace,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        if crate::preference_writes::install(
            cx.entity_id(),
            move |cx, edit| {
                let before = cx.global::<Preferences>().clone();
                let mut after = before.clone();
                edit(&mut after);
                if before == after {
                    return;
                }
                // A picker may be called from inside the shell's own update.
                // Apply only its changed fields once the shell can be borrowed.
                let _ = owner.update(cx, |core, cx| core.publish_preferences(&after, false, cx));
                let shell = owner.upgrade().and_then(|core| core.read(cx).shell());
                if let Some(shell) = shell {
                    cx.defer(move |cx| {
                        shell.update(cx, |shell, cx| {
                            shell.workspace.preferences.apply_edits(&before, &after);
                            shell.apply_preferences(cx);
                            shell.sync_settings(cx);
                            shell.persist(cx);
                            cx.notify();
                        });
                    });
                }
            },
            cx,
        ) {
            vorkspace_core::cli::initialize(&workspace.preferences.binary_paths);
            self.publish_preferences(&workspace.preferences, true, cx);
        }
    }

    pub(super) fn publish_preferences(
        &mut self,
        prefs: &Preferences,
        initialize: bool,
        cx: &mut Context<Self>,
    ) {
        let previous = if initialize {
            None
        } else {
            cx.try_global::<Preferences>()
        };
        if previous == Some(prefs) {
            return;
        }
        let previous = previous.cloned();
        let changed = |diff: fn(&Preferences, &Preferences) -> bool| {
            previous.as_ref().is_none_or(|old| diff(old, prefs))
        };
        cx.set_global(prefs.clone());
        if changed(|a, b| a.worktree_setup != b.worktree_setup) {
            vorkspace_core::worktree_setup::configure(
                self.data_dir.as_deref(),
                &prefs.worktree_setup,
            );
        }
        if changed(|a, b| a.idle_agents != b.idle_agents) {
            vorkspace_core::provider::configure_idle_agents(prefs.idle_agents as usize);
        }
        if changed(|a, b| a.keybindings != b.keybindings) {
            crate::settings::apply_keybindings(prefs, cx);
        }
        if changed(|a, b| a.autosave != b.autosave || a.file_word_wrap != b.file_word_wrap) {
            crate::menu_bar::refresh(prefs, cx);
        }
        if changed(|a, b| {
            a.mask_emails != b.mask_emails || a.show_remaining_usage != b.show_remaining_usage
        }) && let Some(center) = crate::accounts::get(cx)
        {
            center.update(cx, |center, cx| {
                center.mask_emails = prefs.mask_emails;
                center.show_remaining = prefs.show_remaining_usage;
                cx.notify();
            });
        }
        if let Some(receiver) = self.quick_shortcut.configure(prefs) {
            self.quick_shortcut.task = Some(cx.spawn(async move |_, cx| {
                while receiver.recv().await.is_ok() {
                    cx.update(|cx| {
                        if let Some(target) =
                            workspace_target(cx).and_then(|window| window.downcast::<Shell>())
                        {
                            let _ = target.update(cx, Shell::toggle_quick_composer);
                        }
                    });
                }
            }));
        }
    }
}
