//! Settings forms and their asynchronous actions.
use super::widgets::{note, primary_button, secondary_button};
use super::*;

use vorkspace_core::provider::Kind;
use vorkspace_ui::radius;

pub(super) struct Editor {
    pub kind: Kind,
    pub name: Entity<Input>,
    pub busy: bool,
    pub error: Option<String>,
    pub editing: bool,
    pub inspection: Option<vorkspace_core::cli::Inspection>,
    previous: Option<FocusHandle>,
    _subscriptions: Vec<Subscription>,
}
impl SettingsView {
    pub(super) fn open_management(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.management.as_ref().is_some_and(|e| e.busy) {
            return;
        }
        self.management_generation += 1;
        let name = self.management_name_input(kind, cx);
        let subscriptions = vec![
            cx.subscribe(&name, |_, _, _: &input::Changed, cx| cx.notify()),
            cx.subscribe(&name, |this, _, _: &input::Submitted, cx| {
                this.submit_management(cx)
            }),
        ];
        let previous = window.focused(cx);
        window.focus(&self.focus, cx);
        self.management = Some(Editor {
            kind,
            name,
            busy: false,
            error: None,
            editing: false,
            inspection: None,
            previous,
            _subscriptions: subscriptions,
        });
        self.inspect_cli(kind, false, cx);
        cx.notify();
    }

    fn management_name_input(&self, kind: Kind, cx: &mut Context<Self>) -> Entity<Input> {
        let name = cx.new_entity(|cx| {
            let mut input = Input::field("CLI path", "Auto-detected path", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        name.update(cx, |input, cx| {
            input.set_text(
                self.prefs
                    .binary_paths
                    .get(kind.id())
                    .cloned()
                    .unwrap_or_default(),
                cx,
            )
        });
        name
    }
    pub(super) fn close_management(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.management.as_ref().is_some_and(|e| e.busy) {
            return;
        }
        self.management_generation += 1;
        if let Some(focus) = self.management.take().and_then(|e| e.previous) {
            window.focus(&focus, cx);
        }
        self.select_open = None;
        cx.notify();
    }
    fn inspect_cli(&mut self, kind: Kind, save: bool, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.management else {
            return;
        };
        let draft = editor.name.read(cx).content.trim().to_owned();
        editor.busy = true;
        editor.error = None;
        let generation = self.management_generation;
        let work = cx
            .background_executor()
            .spawn(async move { vorkspace_core::cli::inspect(kind, Some(&draft)) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.management_generation != generation {
                    return;
                }
                if let Some(editor) = &mut this.management {
                    editor.busy = false;
                    match result {
                        Ok(inspection) => {
                            editor.inspection = Some(inspection);
                            if save {
                                let value = editor.name.read(cx).content.trim().to_owned();
                                this.update(cx, |p| {
                                    if value.is_empty() {
                                        p.binary_paths.remove(kind.id());
                                    } else {
                                        p.binary_paths.insert(kind.id().into(), value);
                                    }
                                });
                                this.management = None;
                            }
                        }
                        Err(e) => editor.error = Some(e),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn submit_management(&mut self, cx: &mut Context<Self>) {
        if let Some(kind) = self
            .management
            .as_ref()
            .filter(|editor| !editor.busy)
            .map(|editor| editor.kind)
        {
            self.inspect_cli(kind, true, cx);
        }
    }
    fn management_form(
        &self,
        editor: &Editor,
        mut rows: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = editor.busy;
        let kind = editor.kind;
        editor.name.update(cx, |input, _| input.set_read_only(busy));
        if let Some(error) = &editor.error {
            rows.push(
                div()
                    .id("management-error")
                    .role(Role::Alert)
                    .text_size(px(11.))
                    .text_color(vorkspace_ui::theme::danger())
                    .child(error.clone())
                    .into_any_element(),
            );
        }
        let mut actions = div().flex().items_center().justify_end().gap_2();
        if !editor.editing {
            actions = self.management_cli_actions(actions, kind, busy, cx);
            rows.push(actions.into_any_element());
            return div()
                .flex()
                .flex_col()
                .gap_3()
                .children(rows)
                .into_any_element();
        }
        if self.prefs.binary_paths.contains_key(kind.id()) {
            actions = actions.child(
                secondary_button("auto-cli", "Use auto-detected path", false, busy)
                    .child("Use auto-detected path")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(e) = &mut this.management {
                            e.name.update(cx, |i, cx| i.set_text(String::new(), cx));
                        }
                        this.inspect_cli(kind, true, cx);
                    })),
            );
        }
        actions = actions
            .child(
                secondary_button("cancel-management", "Cancel", false, busy)
                    .child("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| this.close_management(window, cx))),
            )
            .child(
                primary_button("submit-management", "Save path", busy)
                    .child("Save path")
                    .on_click(cx.listener(|this, _, _, cx| this.submit_management(cx))),
            );
        rows.push(actions.into_any_element());
        div()
            .flex()
            .flex_col()
            .gap_3()
            .children(rows)
            .into_any_element()
    }

    fn management_cli_actions(
        &self,
        mut actions: vorkui::Div,
        kind: Kind,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        if self.management.as_ref().is_some_and(|e| e.error.is_some()) {
            actions = actions.child(
                secondary_button("retry-cli", "Retry CLI inspection", false, busy)
                    .child("Retry")
                    .on_click(cx.listener(move |this, _, _, cx| this.inspect_cli(kind, false, cx))),
            );
        }
        let path = self
            .management
            .as_ref()
            .and_then(|e| e.inspection.as_ref())
            .map(|i| i.path.clone());
        actions = actions
            .child(
                secondary_button("reveal-cli", "Open CLI location", false, path.is_none())
                    .child("Open location")
                    .on_click(move |_, _, cx| {
                        if let Some(path) = &path {
                            cx.reveal_path(path);
                        }
                    }),
            )
            .child(
                secondary_button("edit-cli", "Edit CLI path", false, busy)
                    .child("Edit path")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(e) = &mut this.management {
                            e.editing = true;
                            window.focus(&e.name.read(cx).focus_handle(cx), cx);
                        }
                        cx.notify();
                    })),
            );

        actions
    }

    fn management_cli_fields(&self, kind: Kind, editor: &Editor, rows: &mut Vec<AnyElement>) {
        let Editor {
            name,
            busy,
            error,
            editing,
            inspection,
            ..
        } = editor;

        let overridden = self.prefs.binary_paths.contains_key(kind.id());
        let pending = vorkspace_core::cli::configured(kind)
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            != self.prefs.binary_paths.get(kind.id()).cloned();
        rows.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .text_size(px(12.))
                .child(format!("{} CLI", kind.label()))
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(content(0.5))
                        .child(format!(
                            "Global path · {}",
                            if error.is_some() {
                                "Needs attention"
                            } else if pending {
                                "Restart required"
                            } else if overridden {
                                "Configured"
                            } else {
                                "Auto-detected"
                            }
                        )),
                )
                .into_any_element(),
        );
        if *editing {
            rows.push(form_field("CLI path", name.clone(), 32.));
            rows.push(note("Enter the absolute path to the CLI executable. Changes apply after restarting vorkspace."));
        } else {
            rows.push(
                div()
                    .p_2()
                    .rounded(px(radius::CONTROL))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .text_size(px(10.))
                    .child(
                        div().font_family(vorkspace_ui::fonts::MONO).child(
                            inspection
                                .as_ref()
                                .map(|i| i.path.display().to_string())
                                .unwrap_or_else(|| {
                                    if *busy {
                                        "Checking the selected CLI…".into()
                                    } else {
                                        "CLI could not be resolved".into()
                                    }
                                }),
                        ),
                    )
                    .child(
                        div().mt_1().text_color(content(0.4)).child(
                            inspection
                                .as_ref()
                                .map(|i| i.version.clone())
                                .unwrap_or_else(|| {
                                    if *busy {
                                        "Checking version…".into()
                                    } else {
                                        "Retry to check this CLI".into()
                                    }
                                }),
                        ),
                    )
                    .into_any_element(),
            );
        }
    }
    pub(super) fn management_overlay(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.management.as_ref()?;
        let kind = editor.kind;
        let mut rows = Vec::new();
        self.management_cli_fields(kind, editor, &mut rows);
        let form = self.management_form(editor, rows, cx);
        let slot = self
            .binary_anchors
            .borrow()
            .get(&kind)
            .cloned()
            .unwrap_or_default();
        Some(
            popover("cli-details", Anchor::Slot(slot))
                .side(Side::Bottom)
                .align(Align::Start)
                .width(440.)
                .on_dismiss({
                    let weak = cx.weak_entity();
                    move |window, cx| {
                        let _ = weak.update(cx, |this, cx| this.close_management(window, cx));
                    }
                })
                .child(div().p_3().child(form))
                .into_any_element(),
        )
    }
}
fn form_field(label: &str, input: Entity<Input>, height: f32) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .text_size(px(12.))
        .text_color(content(0.65))
        .child(label.to_owned())
        .child(
            div()
                .h(px(height))
                .px(px(10.))
                .py_1()
                .rounded(px(radius::CONTROL))
                .border_1()
                .border_color(content(0.1))
                .bg(content(0.04))
                .child(input),
        )
        .into_any_element()
}
