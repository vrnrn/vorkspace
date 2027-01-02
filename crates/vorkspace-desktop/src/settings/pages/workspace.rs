//! Shared directory grants and admission limits apply to the whole workspace.
use crate::settings::{
    SettingsEvent, SettingsView,
    widgets::{note, secondary_button},
};
use std::path::{Path, PathBuf};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, App, Context, PathPromptOptions, div, prelude::*};

/// Ask for folders to share. Cancelling picks none.
pub(crate) fn prompt_for_folders(
    cx: &App,
) -> impl Future<Output = Result<Vec<PathBuf>, String>> + use<> {
    let picker = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: true,
        prompt: Some("Add folders".into()),
    });
    async move {
        match picker.await {
            Ok(Ok(paths)) => Ok(paths.unwrap_or_default()),
            _ => Err("Couldn’t open the folder picker.".into()),
        }
    }
}

impl SettingsView {
    fn choose_folders(&mut self, cx: &mut Context<Self>) {
        let picker = prompt_for_folders(cx);
        cx.spawn(async move |this, cx| {
            let selection = picker.await;
            let _ = this.update(cx, |this, cx| match selection {
                Ok(paths) if paths.is_empty() => {}
                Ok(paths) => cx.emit(SettingsEvent::Filesystem {
                    add: paths,
                    remove: None,
                }),
                Err(error) => {
                    this.save_error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn filesystem_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let add = secondary_button("add-folders", "Add folder", false, false)
            .debug_selector(|| "settings-add-folders".into())
            .child(icon("plus", 13.))
            .child("Add folder")
            .on_click(cx.listener(|this, _, _, cx| this.choose_folders(cx)));
        let mut rows = Vec::new();
        for (index, root) in self.ctx.folders.iter().enumerate() {
            let path = Path::new(root);
            let name = crate::workspace::project_name(root);
            let pretty = crate::panel_kit::home_relative(path);
            let remove = root.clone();
            let label = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(icon("folder", 16.).text_color(content(0.65)))
                .child(div().min_w_0().truncate().child(name));
            let button = secondary_button(
                ("remove-folder", index),
                format!("Remove {root}"),
                false,
                false,
            )
            .debug_selector(move || format!("settings-remove-folder-{index}"))
            .child("Remove")
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(SettingsEvent::Filesystem {
                    add: vec![],
                    remove: Some(remove.clone()),
                });
            }));
            rows.push(self.row(
                None,
                index == 0,
                label,
                Some(pretty.into()),
                vec![button.into_any_element()],
            ));
        }
        if rows.is_empty() {
            rows.push(note(
                "Add a folder to let your team work with its files. You can still chat with your main Bot.",
            ));
        }
        if let Some(error) = &self.save_error {
            rows.insert(0, note(error.clone()));
        }
        vec![self.group(Some("shared-folders"), true, "Shared folders",
            Some("Everyone on your team can use these folders and their contents. Removing a folder keeps its files and your session history.".into()),
            Some(add.into_any_element()), rows)]
    }

    pub(super) fn execution_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let limits = self.ctx.limits;
        let mut rows = Vec::new();
        for (per_bot, id, title, value, detail) in [
            (
                false,
                "session-limit",
                "All working sessions",
                limits.global,
                "The most sessions your team can run at once.",
            ),
            (
                true,
                "bot-session-limit",
                "Working sessions per Bot",
                limits.per_bot,
                "Each Bot also shares the overall limit.",
            ),
        ] {
            let options = (1..=64)
                .map(|n| (n.to_string(), n.to_string().into(), None))
                .collect();
            let control = self.select(
                id,
                title,
                &value.to_string(),
                options,
                Some(82.),
                cx,
                move |_, value, cx| {
                    if let Ok(value) = value.parse() {
                        cx.emit(SettingsEvent::ExecutionLimit { per_bot, value });
                    }
                },
            );
            rows.push(self.row(
                Some(id),
                !per_bot,
                title,
                Some(detail.into()),
                vec![control],
            ));
        }
        if let Some(error) = &self.save_error {
            rows.insert(0, note(error.clone()));
        }
        vec![self.group(None, true, "Working sessions",
            Some("Your direct chats never wait in the queue. Extra work waits for a free slot. Lowering a limit lets active sessions finish. Idle sessions use no slots.".into()),
            None, rows)]
    }
}
