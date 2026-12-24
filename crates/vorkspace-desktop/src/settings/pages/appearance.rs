//! Settings for translucency, the global chat background, and interface layout.
use crate::settings::{
    Preferences, SettingsEvent, SettingsView, SliderKind, widgets::secondary_button,
};
use vorkspace_core::project_appearance::Effect;
use vorkspace_ui::preferences::UI_SCALE_PERCENTS;
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Role, SharedString, div, prelude::*, px, rgb};

impl SettingsView {
    pub(super) fn appearance_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let translucency = self.appearance_translucency_rows(&p, cx);
        let background = self.chat_background_card(cx);
        let layout = self.appearance_layout_rows(&p, cx);
        vec![
            self.group(None, true, "Translucency", None, None, translucency),
            background,
            self.group(None, false, "Layout", None, None, layout),
        ]
    }

    fn appearance_layout_rows(&self, p: &Preferences, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale_options = UI_SCALE_PERCENTS
            .iter()
            .map(|percent| {
                (
                    percent.to_string(),
                    SharedString::from(format!("{percent}%")),
                    None,
                )
            })
            .collect();
        vec![
            self.row(
                Some("collapsed-project-rail"),
                true,
                "Collapsed project rail",
                Some("Show project icons or hide navigation when collapsed.".into()),
                vec![self.segmented(
                    "collapsed-project-rail",
                    "Collapsed project rail",
                    &p.collapsed_project_rail,
                    &[("compact", "Icon rail"), ("hidden", "Hidden")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.collapsed_project_rail = v.into()),
                )],
            ),
            self.row(
                Some("interface-scale"),
                false,
                "Interface scale",
                None,
                vec![self.select(
                    "interface-scale",
                    "Interface scale",
                    &p.ui_scale.to_string(),
                    scale_options,
                    None,
                    cx,
                    |this, v, cx| {
                        if let Ok(v) = v.parse() {
                            this.update(cx, |p| p.ui_scale = v)
                        }
                    },
                )],
            ),
            self.switch_row(
                Some("show-excluded-files"),
                false,
                "Show excluded files",
                Some("Include files hidden by project ignore rules in Explorer.".into()),
                vec![self.toggle(
                    "show-excluded-files",
                    "Show excluded files",
                    p.show_excluded_files,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.show_excluded_files = on),
                )],
            ),
        ]
    }

    fn appearance_translucency_rows(
        &self,
        p: &Preferences,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        vec![
            self.row(
                Some("sidebar-opacity"),
                true,
                "Sidebar opacity",
                Some("Increase opacity to show less of the desktop through navigation.".into()),
                vec![self.slider(
                    SliderKind::SidebarOpacity,
                    format!("{}%", p.sidebar_opacity),
                    false,
                    cx,
                )],
            ),
            self.row(
                Some("blur"),
                false,
                "Blur radius",
                Some("Blur the desktop behind translucent surfaces.".into()),
                vec![self.slider(
                    SliderKind::SidebarBlur,
                    p.sidebar_blur.to_string(),
                    false,
                    cx,
                )],
            ),
            self.switch_row(
                Some("main-pane-glass"),
                false,
                "Main pane glass",
                Some("Extend translucency behind chats and file tabs.".into()),
                vec![self.toggle(
                    "main-pane-glass",
                    "Main pane glass",
                    p.body_glass,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.body_glass = on),
                )],
            ),
        ]
    }

    /// The global image behind chat panes.
    fn chat_background_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.prefs.clone();
        let empty = p.chat_background_empty;
        let session = p.chat_background_session;
        let settings = crate::chat_background::settings(&p);
        let configured = settings.is_some();
        let effect = settings
            .as_ref()
            .map_or(Effect::None, |settings| settings.effect);
        let preview = self.chat_background_preview.clone();
        preview.update(cx, |preview, cx| preview.configure(settings, true, cx));
        let preview = self
            .chat_background_preview_card(configured, effect, empty, cx)
            .into_any_element();
        let mut rows = vec![preview];
        if configured {
            rows.push(self.row(
                None,
                false,
                "Background effect",
                Some(effect.description().into()),
                vec![self.segmented(
                    "background-effect",
                    "Background effect",
                    effect.id(),
                    &Effect::ALL.map(|effect| (effect.id(), effect.label())),
                    cx,
                    |this, v, cx| this.update(cx, |p| p.chat_background_effect = v.into()),
                )],
            ));
            rows.push(self.row(
                None,
                false,
                "Show on",
                None,
                vec![self.segmented(
                    "background-scope",
                    "Show background on",
                    &p.chat_background_scope,
                    &[("empty", "Empty only"), ("all", "All sessions")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.chat_background_scope = v.into()),
                )],
            ));
            rows.push(self.row(
                None,
                false,
                "Empty chat opacity",
                None,
                vec![self.slider(SliderKind::BackgroundEmpty, format!("{empty}%"), false, cx)],
            ));
            rows.push(self.row(
                None,
                false,
                "Opacity in chats with messages",
                None,
                vec![self.slider(
                    SliderKind::BackgroundSession,
                    format!("{session}%"),
                    false,
                    cx,
                )],
            ));
        }
        self.group(
            Some("chat-background"),
            false,
            "Chat background",
            Some(
                "Use one image across regular and Bot chats. The image stays on this device."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn chat_background_preview_card(
        &self,
        configured: bool,
        effect: Effect,
        empty: u32,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .p_4()
            .child(
                div()
                    .overflow_hidden()
                    .rounded(px(radius::CONTAINER))
                    .border_1()
                    .border_color(content(0.1))
                    .map(|d| {
                        if configured {
                            d.child(
                                div()
                                    .relative()
                                    .h(px(144.))
                                    .bg(if effect == Effect::GradientBlur {
                                        rgb(0x171717).into()
                                    } else {
                                        content(0.05)
                                    })
                                    .child(self.chat_background_preview.clone())
                                    .child(
                                        div()
                                            .absolute()
                                            .bottom_2()
                                            .left_2()
                                            .text_size(px(11.))
                                            .text_color(content(0.4))
                                            .child(format!("Empty chat preview at {empty}%")),
                                    ),
                            )
                        } else {
                            d.child(
                                div()
                                    .id("choose-chat-background")
                                    .role(Role::Button)
                                    .map(vorkspace_ui::theme::tab_reachable)
                                    .aria_label("Choose an image")
                                    .h(px(144.))
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .text_color(content(0.68))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(vorkspace_ui::fluid::hover(0.05))
                                            .text_color(content(0.85))
                                    })
                                    .child(icon("image-add", 20.))
                                    .child(div().text_size(px(12.)).child("Choose an image"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(SettingsEvent::ChooseBackground)
                                    })),
                            )
                        }
                    }),
            )
            .when(configured, |d| {
                d.child(
                    div()
                        .mt_3()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            secondary_button("change-chat-background", "Change", false, false)
                                .child("Change")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(SettingsEvent::ChooseBackground)
                                })),
                        )
                        .child(
                            secondary_button("remove-chat-background", "Remove", true, false)
                                .child("Remove")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.update(cx, |p| p.chat_background = None)
                                })),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod continuity_tests {
    use super::*;
    use crate::settings::{Preferences, Section, SettingsContext};
    use vorkui::{Bounds, VisualTestContext, WindowBounds, WindowOptions, point, size};

    #[test]
    fn translucency_controls_edit_saved_blur_without_changing_opacity() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1100.), px(1600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new_entity(|cx| {
                        SettingsView::new(
                            Section::Appearance,
                            Preferences {
                                sidebar_opacity: 43,
                                sidebar_blur: 57,
                                ..Default::default()
                            },
                            SettingsContext::default(),
                            cx,
                        )
                    })
                },
            )
            .unwrap()
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("settings-slider-sidebar-opacity")
                .is_some()
        );
        let blur = visual.debug_bounds("settings-slider-blur").unwrap();
        visual.simulate_click(blur.center(), Default::default());
        visual.run_until_parked();
        visual.simulate_keystrokes("right right left");
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("settings-toggle-main-pane-glass")
                .is_some()
        );
        window
            .update(visual, |settings, _, _| {
                assert_eq!(settings.prefs.sidebar_opacity, 43);
                assert_eq!(settings.prefs.sidebar_blur, 51);
            })
            .unwrap();
    }
}
