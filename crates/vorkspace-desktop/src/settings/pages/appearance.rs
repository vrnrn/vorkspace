//! Settings for translucency and interface layout.
use crate::settings::{Preferences, SettingsView, SliderKind};
use vorkspace_ui::preferences::UI_SCALE_PERCENTS;
use vorkui::{AnyElement, Context, SharedString};

impl SettingsView {
    pub(super) fn appearance_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let translucency = self.appearance_translucency_rows(&p, cx);
        let layout = self.appearance_layout_rows(&p, cx);
        vec![
            self.group(None, true, "Translucency", None, None, translucency),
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
}

#[cfg(test)]
mod continuity_tests {
    use super::*;
    use crate::settings::{Preferences, Section, SettingsContext};
    use vorkui::{
        Bounds, VisualTestContext, WindowBounds, WindowOptions, point, prelude::*, px, size,
    };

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
