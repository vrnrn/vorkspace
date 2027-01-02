//! Read-only keyboard reference. Command dispatch lives with the target view.
use crate::settings::{SettingsView, widgets};
use vorkspace_ui::{radius, theme::*};
use vorkui::{AnyElement, Context, Focusable, FontWeight, Role, Window, div, prelude::*, px};

const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("App", "Settings", "⌘,"),
    ("App", "Home · Needs you", "⌘⇧H"),
    ("App", "Next Waiting Session", "⌘J"),
    ("App", "Search", "⌘K"),
    ("App", "Go to File", "⌘P"),
    ("App", "Command Palette", "⌘⇧P"),
    ("App", "Find in Files", "⌘⇧F"),
    ("App", "Manage Folders", "⌘O"),
    ("App", "Close Window", "⌘⇧W"),
    ("App", "New Codex Session", "⌘N"),
    ("App", "New Claude Session", "⌘⌥N"),
    ("App", "Toggle Sidebar", "⌘B"),
    ("App", "Toggle Explorer", "⌘⇧B"),
    ("App", "Toggle Sessions Panel", "⌘⌥B"),
    ("App", "Switch Model", "⌘."),
    ("View", "Zoom In", "⌘+"),
    ("View", "Zoom Out", "⌘−"),
    ("View", "Reset Zoom", "⌘0"),
    ("Tab", "New", "⌘T"),
    ("Tab", "Close Others", "⌘⌥T"),
    ("Tab", "Close All", "⌘⌥W"),
    ("Tab", "Next", "⌘⇧]"),
    ("Tab", "Previous", "⌘⇧["),
    ("Tab", "Cycle Next", "⌃Tab"),
    ("Tab", "Cycle Previous", "⌃⇧Tab"),
    ("Tab", "Back", "⌘["),
    ("Tab", "Forward", "⌘]"),
    ("Tab", "Activate 1–8", "⌘1 … ⌘8"),
    ("Tab", "Activate Last", "⌘9"),
    ("Session", "Stop active turn", "Esc"),
    ("Session", "Previous", "⌘⇧↑"),
    ("Session", "Next", "⌘⇧↓"),
    ("Session", "Previous in Current Tab", "⌘↑"),
    ("Session", "Next in Current Tab", "⌘↓"),
    ("Session", "Find in Chat", "⌘F"),
    ("Session", "Older Match", "⌘G"),
    ("Session", "Newer Match", "⌘⇧G"),
    ("Folder", "Previous", "⌘⇧←"),
    ("Folder", "Next", "⌘⇧→"),
    ("Pane", "Close", "⌘W"),
    ("Pane", "Split Right", "⌘D"),
    ("Pane", "Split Down", "⌘⇧D"),
    ("Pane", "Focus Left", "⌘⌥←"),
    ("Pane", "Focus Right", "⌘⌥→"),
    ("Pane", "Focus Up", "⌘⌥↑"),
    ("Pane", "Focus Down", "⌘⌥↓"),
    ("File Viewer", "Find", "⌘F"),
    ("File Viewer", "Next Match", "⌘G"),
    ("File Viewer", "Previous Match", "⌘⇧G"),
    ("File Viewer", "Toggle Word Wrap", "⌥Z"),
    ("File Viewer", "Match Case", "⌥C"),
    ("File Viewer", "Whole Word", "⌥W"),
    ("File Viewer", "Regular Expression", "⌥R"),
];

impl SettingsView {
    pub(super) fn keybindings_page(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let query = self.keybinding_query.trim().to_lowercase();
        let mut children = Vec::new();
        let mut count = 0;
        let mut area = "";
        for &(group, command, keys) in SHORTCUTS {
            if !query.is_empty()
                && !format!("{group} {command} {keys}")
                    .to_lowercase()
                    .contains(&query)
            {
                continue;
            }
            if area != group {
                area = group;
                children.push(
                    div()
                        .px_4()
                        .py_2()
                        .bg(content(0.04))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(0.65))
                        .child(group)
                        .into_any_element(),
                );
            }
            count += 1;
            children.push(
                div()
                    .role(Role::Label)
                    .aria_label(format!("{group}, {command}, {keys}"))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_1p5()
                    .border_b_1()
                    .border_color(content(0.05))
                    .child(div().min_w_0().flex_1().text_size(px(13.)).child(command))
                    .child(
                        vorkspace_ui::fluid::kbd(keys)
                            .min_w(px(52.))
                            .py_1()
                            .rounded(px(radius::CONTROL))
                            .text_size(px(12.))
                            .text_color(content(0.8)),
                    )
                    .into_any_element(),
            );
        }
        if count == 0 {
            children.push(widgets::note("No matching shortcuts"));
        }
        let filter = crate::controls::page::search_frame(&self.keybinding_filter.focus_handle(cx))
            .w(px(176.))
            .max_w_full()
            .child(icon("search-01", 14.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(self.keybinding_filter.clone()),
            )
            .into_any_element();
        let narrow = window.viewport_size().width < px(800.) || self.narrow();
        let action = if narrow {
            children.insert(0, div().px_4().py_2().child(filter).into_any_element());
            None
        } else {
            Some(filter)
        };
        let title = if count == 1 {
            "1 shortcut".to_owned()
        } else {
            format!("{count} shortcuts")
        };
        vec![self.group(None, true, title,
            Some("For session and folder navigation, leave the composer empty. Escape closes open menus before it stops a turn.".into()),
            action, children)]
    }
}
