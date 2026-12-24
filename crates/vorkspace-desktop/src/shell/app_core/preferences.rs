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
            move |cx| {
                if let Some(shell) = owner.upgrade().and_then(|core| core.read(cx).shell()) {
                    shell.update(cx, |shell, cx| shell.edit_preferences(None, cx, |_| {}));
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
        // Navigation saves can run before the staged picker edits reach the
        // shell. Keep its published preferences current in the meantime.
        let staged = (!initialize)
            .then(|| crate::preference_writes::merge_pending(cx, cx.entity_id(), prefs))
            .flatten();
        let prefs = staged.as_ref().unwrap_or(prefs);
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
        if let Some(old) = previous.as_ref()
            && old.chat_background != prefs.chat_background
            && let Some(path) = &old.chat_background
        {
            crate::chat_background::forget(path, cx);
        }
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
