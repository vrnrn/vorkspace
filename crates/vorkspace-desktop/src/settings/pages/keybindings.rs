//! Keybinding command names, defaults, scopes, filter and shortcut recorder.

use crate::settings::keymap::{TAB_SLOTS, assigned, tab_shortcut};
use crate::settings::{Preferences, SettingsView};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Focusable, FontWeight, Role, Window, div, prelude::*, px};
#[derive(Clone, Copy)]
pub(crate) struct Binding {
    pub command: &'static str,
    pub keys: &'static str,
    pub when: &'static str,
    pub fixed: bool,
}
pub(crate) const BINDINGS: &[Binding] = &[
    Binding {
        command: "App: Settings",
        keys: "⌘,",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Search",
        keys: "⌘K",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Go to File",
        keys: "⌘P",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Command Palette",
        keys: "⌘⇧P",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Find in Files",
        keys: "⌘⇧F",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Open Project",
        keys: "⌘O",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Close Window",
        keys: "⌘⇧W",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: New Claude Session",
        keys: "⌘⌥N",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Toggle Sidebar",
        keys: "⌘B",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Toggle Session Sidebar",
        keys: "⌘⇧B",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Switch Model",
        keys: "⌘.",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Zoom In",
        keys: "⌘+",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Zoom Out",
        keys: "⌘-",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Reset Zoom",
        keys: "⌘0",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: New",
        keys: "⌘T",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Close Others",
        keys: "⌘⌥T",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Close All",
        keys: "⌘⌥W",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Next",
        keys: "⌘⇧]",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Previous",
        keys: "⌘⇧[",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Cycle Next",
        keys: "⌃Tab",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Cycle Previous",
        keys: "⌃⇧Tab",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Back",
        keys: "⌘[",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Forward",
        keys: "⌘]",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: TAB_SLOTS,
        keys: "⌘1 … ⌘8",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Activate Last",
        keys: "⌘9",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Session: Stop",
        keys: "Esc",
        when: "sessionBusy",
        fixed: true,
    },
    Binding {
        command: "Session: Previous",
        keys: "⌘⇧↑",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Next",
        keys: "⌘⇧↓",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Previous in Current Tab",
        keys: "⌘↑",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Next in Current Tab",
        keys: "⌘↓",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Previous",
        keys: "⌘⇧←",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Next",
        keys: "⌘⇧→",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Pane: Close",
        keys: "⌘W",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Split Right",
        keys: "⌘D",
        when: "!editorFocus",
        fixed: false,
    },
    Binding {
        command: "Pane: Split Down",
        keys: "⌘⇧D",
        when: "!editorFocus",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Left",
        keys: "⌘⌥←",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Right",
        keys: "⌘⌥→",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Up",
        keys: "⌘⌥↑",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Down",
        keys: "⌘⌥↓",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "File Viewer: Find",
        keys: "⌘F",
        when: "fileViewerFocus",
        fixed: false,
    },
];
/// A command's shortcut as shown, honoring the user's rebinding; `None`
/// once they have disabled it.
fn command_shortcut(p: &Preferences, command: &str) -> Option<String> {
    match assigned(p, command) {
        Some(Some(s)) if command == TAB_SLOTS => Some(format!(
            "{} … {}",
            shortcut_label(&tab_shortcut(s, "1")),
            shortcut_label(&tab_shortcut(s, "8")),
        )),
        Some(Some(s)) => Some(shortcut_label(s)),
        Some(None) => None,
        None => {
            let keys = BINDINGS.iter().find(|r| r.command == command)?.keys;
            Some(keys.into())
        }
    }
}
pub(crate) fn shortcut_label(shortcut: &str) -> String {
    let parts = shortcut.split('-');
    let mut label = String::new();
    for part in parts {
        label.push_str(&match part {
            "cmd" => "⌘".into(),
            "ctrl" => "⌃".into(),
            "alt" => "⌥".into(),
            "shift" => "⇧".into(),
            "space" => "Space".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "tab" => "Tab".into(),
            key => key.to_uppercase(),
        });
    }
    if shortcut.ends_with("--") {
        label.push('-');
    }
    label
}
impl SettingsView {
    pub(super) fn keybindings_page(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pane_width = self.scroll.bounds().size.width.as_f32();
        let narrow =
            window.viewport_size().width < px(800.) || (pane_width > 0. && pane_width < 580.);
        let query = self.keybinding_query.trim().to_lowercase();
        let rows: Vec<_> = BINDINGS
            .iter()
            .filter(|r| {
                format!("{} {} {}", r.command, self.binding_label(r), r.when)
                    .to_lowercase()
                    .contains(&query)
            })
            .copied()
            .collect();
        let action = self.keybinding_filter_action(&rows, cx);
        let mut action = Some(action);
        let mut children = vec![if narrow {
            div()
                .px_4()
                .py_2()
                .children(action.take())
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .border_b_1()
                .border_color(content(0.1))
                .bg(content(0.05))
                .px_4()
                .py_2()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.5))
                .child(div().min_w_0().flex_1().child("Command"))
                .child(div().w(px(160.)).flex_shrink_0().child("Keybinding"))
                .child(div().w(px(150.)).flex_shrink_0().child("When"))
                .into_any_element()
        }];
        if rows.is_empty() {
            children.push(super::super::widgets::note("No matching bindings"));
        }
        // Commands are named "Area: Action". The area becomes a header the
        // first time it appears so each row only has to say what it does.
        let mut area = "";
        for row in rows {
            let command = row.command;
            let (row_area, name) = command.split_once(": ").unwrap_or(("", command));
            if row_area != area && !row_area.is_empty() {
                area = row_area;
                children.push(
                    div()
                        .h(px(32.))
                        .flex()
                        .items_end()
                        .pb(px(6.))
                        .px_4()
                        .border_b_1()
                        .border_color(content(0.05))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.45))
                        .child(row_area)
                        .into_any_element(),
                );
            }
            children.push(self.keybinding_row(row, name, narrow, cx));
        }
        if let Some(error) = &self.recording_error {
            children.push(
                div()
                    .px_4()
                    .py_2()
                    .text_size(px(11.))
                    .text_color(vorkspace_ui::theme::danger())
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        vec![self.group(None,true,"Shortcuts", Some("Click a shortcut to record new keys. Press Delete while recording to disable it.".into()),action,children)]
    }

    fn keybinding_filter_action(&self, rows: &[Binding], cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .max_w_full()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child(format!(
                        "{} {}",
                        rows.len(),
                        if rows.len() == 1 {
                            "binding"
                        } else {
                            "bindings"
                        }
                    )),
            )
            .child(
                crate::controls::page::search_frame(&self.keybinding_filter.focus_handle(cx))
                    .w(px(176.))
                    .max_w_full()
                    .child(icon("search-01", 14.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(self.keybinding_filter.clone()),
                    ),
            )
            .into_any_element()
    }

    fn keybinding_row(
        &self,
        row: Binding,
        name: &'static str,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let command = row.command;
        let recording = self.recording.as_deref() == Some(command);
        let modified = self.prefs.keybindings.contains_key(command);
        let disabled = self.prefs.keybindings.get(command) == Some(&None);
        let label = if recording {
            if self.recording_preview.is_empty() {
                "Record…".into()
            } else {
                self.recording_preview.clone()
            }
        } else {
            self.binding_label(&row)
        };
        div()
            .flex()
            .map(|d| {
                if narrow {
                    d.flex_col().items_start().gap_1().py_2()
                } else {
                    d.h(px(36.)).items_center()
                }
            })
            .border_b_1()
            .border_color(content(0.05))
            .px_4()
            .text_size(px(12.))
            .child(
                div()
                    .min_w_0()
                    .when(narrow, |d| d.w_full())
                    .when(!narrow, |d| d.flex_1())
                    .truncate()
                    .text_color(content(if disabled { 0.45 } else { 1. }))
                    .child(name),
            )
            .child(
                div()
                    .w(px(160.))
                    .max_w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(Self::shortcut_recorder(row, recording, disabled, label, cx))
                    .when(modified, |d| {
                        d.child(
                            div()
                                .id(vorkui::SharedString::from(format!("reset-{command}")))
                                .debug_selector(move || format!("reset-shortcut-{command}"))
                                .role(Role::Button)
                                .map(vorkspace_ui::theme::tab_reachable)
                                .aria_label(format!("Reset {command} shortcut"))
                                .p_1()
                                .rounded(px(radius::CONTROL))
                                .cursor_pointer()
                                .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                                .child(icon("rotate-ccw", 14.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.update(cx, |p| {
                                        p.keybindings.remove(command);
                                    })
                                })),
                        )
                    }),
            )
            .when(!narrow, |d| {
                d.child(
                    div()
                        .w(px(150.))
                        .flex_shrink_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child(row.when),
                )
            })
            .into_any_element()
    }

    fn shortcut_recorder(
        row: Binding,
        recording: bool,
        disabled: bool,
        label: String,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let command = row.command;
        div()
            .id(vorkui::SharedString::from(format!("shortcut-{command}")))
            .debug_selector(move || format!("shortcut-{command}"))
            .role(if row.fixed { Role::Label } else { Role::Button })
            .aria_label(format!("Change {command} shortcut"))
            .aria_description(format!("Available {}", row.when))
            .h(px(24.))
            .w(px(112.))
            .flex()
            .items_center()
            .truncate()
            .rounded(px(radius::CONTROL))
            .border_1()
            .border_color(if recording {
                accent_color()
            } else {
                content(0.15)
            })
            .px(px(6.))
            // The system font draws ⌘ ⇧ ⌥ at text size;
            // Obel Mono falls back to a tiny glyph.
            .text_size(px(12.))
            .font_features(crate::panel_kit::tabular())
            .text_color(content(if disabled {
                0.35
            } else if row.fixed {
                0.6
            } else {
                0.8
            }))
            .child(label)
            .when(!row.fixed, |d| {
                d.map(vorkspace_ui::theme::tab_reachable)
                    .cursor_pointer()
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.recording = Some(command.into());
                        this.recording_preview.clear();
                        this.recording_error = None;
                        window.focus(&this.recorder_focus, cx);
                        cx.notify();
                    }))
            })
    }

    fn binding_label(&self, row: &Binding) -> String {
        command_shortcut(&self.prefs, row.command).unwrap_or_else(|| "Disabled".into())
    }
    pub(in crate::settings) fn record_key(
        &mut self,
        key: &vorkui::Keystroke,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.recording.clone() else {
            return;
        };
        cx.stop_propagation();
        if key.key == "escape" || key.key == "tab" {
            self.recording = None;
            cx.notify();
            return;
        }
        let bare = key.modifiers.none();
        if bare && matches!(key.key.as_str(), "backspace" | "delete") {
            self.recording = None;
            self.update(cx, |p| {
                p.keybindings.insert(command, None);
            });
            return;
        }
        let shortcut = key.unparse();
        self.recording_preview = shortcut_label(&shortcut);
        if !key.modifiers.platform && !key.modifiers.control && !key.modifiers.alt {
            self.recording_error = Some("Use Command, Control, or Option with a key.".into());
            cx.notify();
            return;
        }
        if command == TAB_SLOTS
            && !matches!(
                key.key.as_str(),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8"
            )
        {
            self.recording_error = Some("Tab: Activate 1–8 needs a number key from 1 to 8".into());
            cx.notify();
            return;
        }
        let proposed = shortcuts(&command, &shortcut);
        if let Some(other) = BINDINGS.iter().find(|r| {
            if r.command == command {
                return false;
            }
            let saved = assigned(&self.prefs, r.command).and_then(Option::as_deref);
            let mut reserved = default_shortcuts(r);
            if let Some(saved) = saved {
                reserved.extend(shortcuts(r.command, saved));
            }
            reserved.iter().any(|key| proposed.contains(key))
        }) {
            self.recording_error = Some(format!("Already used by {}", other.command));
            cx.notify();
            return;
        }
        self.recording = None;
        self.recording_error = None;
        self.update(cx, |p| {
            p.keybindings.insert(command, Some(shortcut));
        });
    }
}

fn shortcuts(command: &str, recorded: &str) -> Vec<String> {
    if command == TAB_SLOTS {
        (1..=8)
            .map(|i| tab_shortcut(recorded, &i.to_string()))
            .collect()
    } else {
        vec![recorded.to_owned()]
    }
}

fn default_shortcuts(row: &Binding) -> Vec<String> {
    let shortcut = row
        .keys
        .replace('⌘', "cmd-")
        .replace('⌃', "ctrl-")
        .replace('⌥', "alt-")
        .replace('⇧', "shift-")
        .replace('↑', "up")
        .replace('↓', "down")
        .replace('←', "left")
        .replace('→', "right")
        .replace('+', "=")
        .to_lowercase();
    shortcuts(
        row.command,
        shortcut.split_whitespace().next().unwrap_or_default(),
    )
    .into_iter()
    .filter_map(|s| vorkui::Keystroke::parse(&s).ok().map(|s| s.unparse()))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_shortcuts_reach_their_actions_and_keep_tab_numbers_and_zoom_scopes() {
        use crate::settings::keymap;
        vorkui::TestAppContext::new().update(|cx| {
            crate::app_menu::init(cx);
            crate::image_lightbox::bind(cx);
            crate::file_tools::file_viewer::bind(cx);
            crate::shell::bind_keys(cx);
            {
                let keymap = cx.key_bindings();
                let keys = keymap.borrow();
                for row in BINDINGS.iter().filter(|row| !row.fixed) {
                    let defaults = default_shortcuts(row);
                    let count = if row.command == TAB_SLOTS { 8 } else { 1 };
                    assert_eq!(
                        defaults.len(),
                        count,
                        "invalid shortcut for {}",
                        row.command
                    );
                    for shortcut in defaults {
                        assert!(
                            keys.bindings().any(|binding| {
                                keymap::default_command(binding) == Some(row.command)
                                    && binding.keystrokes()[0].unparse() == shortcut
                            }),
                            "{} missing {shortcut}",
                            row.command
                        );
                    }
                }
            }
            let mut prefs = Preferences::default();
            for (key, value) in [
                (TAB_SLOTS, "ctrl-5"),
                ("Tab: Activate Last", "ctrl-0"),
                ("View: Zoom In", "alt-z"),
            ] {
                prefs.keybindings.insert(key.into(), Some(value.into()));
            }
            keymap::apply(&prefs, cx);
            let keymap = cx.key_bindings();
            let keys = keymap.borrow();
            let tabs = keys
                .bindings()
                .filter_map(|binding| {
                    let slot = binding
                        .action()
                        .downcast_ref::<crate::shell::ActivateTab>()?;
                    Some((binding.keystrokes()[0].unparse(), slot.0))
                })
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(tabs.len(), 9);
            for slot in 0..8 {
                assert_eq!(tabs[&format!("ctrl-{}", slot + 1)], slot);
            }
            assert_eq!(tabs["ctrl-0"], -1);
            let scopes = keys
                .bindings()
                .filter(|binding| binding.keystrokes()[0].unparse() == "alt-z")
                .filter(|binding| binding.action().name() == "image_lightbox::ZoomIn")
                .filter_map(|binding| binding.context())
                .collect::<Vec<_>>();
            assert!(scopes.contains(&"ImageLightbox"));
            assert!(scopes.contains(&"Workspace || ProjectSettings"));
            drop(keys);

            prefs
                .keybindings
                .insert("App: Toggle Sidebar".into(), Some("ctrl-3".into()));
            keymap::apply(&prefs, cx);
            assert_eq!(
                command_shortcut(&prefs, TAB_SLOTS).as_deref(),
                Some("⌘1 … ⌘8")
            );
            let map = cx.key_bindings();
            let keys = map.borrow();
            assert!(
                keys.bindings()
                    .any(|b| b.keystrokes()[0].unparse() == "ctrl-3"
                        && b.action().name() == "workspace::ToggleSidebar")
            );
            let restored: Vec<_> = keys
                .bindings()
                .filter(|b| {
                    b.action()
                        .downcast_ref::<crate::shell::ActivateTab>()
                        .is_some_and(|tab| tab.0 >= 0)
                })
                .map(|b| b.keystrokes()[0].unparse())
                .collect();
            assert_eq!(
                restored,
                (1..=8).map(|n| format!("cmd-{n}")).collect::<Vec<_>>()
            );
        });
    }
}
