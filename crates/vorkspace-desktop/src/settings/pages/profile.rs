use crate::settings::SettingsView;
use vorkspace_ui::{radius, theme::content};
use vorkui::{AnyElement, div, prelude::*, px};

impl SettingsView {
    pub(super) fn profile_page(&self) -> Vec<AnyElement> {
        let field = div()
            .debug_selector(|| "profile-name".into())
            .w(px(280.))
            .max_w_full()
            .min_w_0()
            .rounded(px(radius::CONTROL))
            .bg(content(0.07))
            .px_2()
            .py_1p5()
            .child(self.profile_name.clone());
        let row = self.row(
            Some("profile-name"),
            true,
            "Name",
            None,
            vec![field.into_any_element()],
        );
        vec![self.card(None, vec![row]).into_any_element()]
    }
}
