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
    fn choose_folders(&mut self, team: Option<String>, cx: &mut Context<Self>) {
        let picker = prompt_for_folders(cx);
        cx.spawn(async move |this, cx| {
            let selection = picker.await;
            let _ = this.update(cx, |this, cx| match selection {
                Ok(paths) if paths.is_empty() => {}
                Ok(paths) => cx.emit(SettingsEvent::Filesystem {
                    team: team.clone(),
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
        let several = self.ctx.teams.len() > 1;
        let first = crate::settings::TeamFolders::default();
        let teams = if self.ctx.teams.is_empty() {
            std::slice::from_ref(&first)
        } else {
            &self.ctx.teams
        };
        let mut groups = Vec::new();
        let mut number = 0;
        for (position, team) in teams.iter().enumerate() {
            let target = team.id.clone();
            let add = secondary_button(("add-folders", position), "Add folder", false, false)
                .debug_selector(move || match position {
                    0 => "settings-add-folders".into(),
                    _ => format!("settings-add-folders-{position}"),
                })
                .child(icon("plus", 13.))
                .child("Add folder")
                .on_click(
                    cx.listener(move |this, _, _, cx| this.choose_folders(target.clone(), cx)),
                );
            let mut rows = Vec::new();
            for root in &team.folders {
                let index = number;
                number += 1;
                let (remove, target) = (root.clone(), team.id.clone());
                let label = div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("folder", 16.).text_color(content(0.65)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(crate::workspace::project_name(root)),
                    );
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
                        team: target.clone(),
                        add: vec![],
                        remove: Some(remove.clone()),
                    });
                }));
                rows.push(self.row(
                    None,
                    rows.is_empty(),
                    label,
                    Some(crate::panel_kit::home_relative(Path::new(root)).into()),
                    vec![button.into_any_element()],
                ));
            }
            if rows.is_empty() {
                rows.push(note(
                    "Add a folder to let your team work with its files. You can still chat with its lead.",
                ));
            }
            if let (0, Some(error)) = (position, &self.save_error) {
                rows.insert(0, note(error.clone()));
            }
            let (title, detail) = if several {
                (
                    team.name.clone(),
                    "This team’s Bots and their sessions work in these folders.",
                )
            } else {
                (
                    "Shared folders".into(),
                    "Everyone on your team can use these folders and their contents. Removing a folder keeps its files and your session history.",
                )
            };
            groups.push(self.group(
                (position == 0).then_some("shared-folders"),
                position == 0,
                title,
                Some(detail.into()),
                Some(add.into_any_element()),
                rows,
            ));
        }
        groups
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
