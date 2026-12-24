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
        if changed(|a, b| a.keybindings != b.keybindings) {
            crate::settings::apply_keybindings(prefs, cx);
        }
        if changed(|a, b| a.file_word_wrap != b.file_word_wrap) {
            crate::menu_bar::refresh(prefs, cx);
        }
        if changed(|a, b| a.mask_emails != b.mask_emails)
            && let Some(center) = crate::accounts::get(cx)
        {
            center.update(cx, |center, cx| {
                center.mask_emails = prefs.mask_emails;
                cx.notify();
            });
        }
    }
}
