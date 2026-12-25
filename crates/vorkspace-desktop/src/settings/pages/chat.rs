//! ChatPage.
use crate::settings::SettingsView;

use vorkui::{AnyElement, Context, prelude::*};

impl SettingsView {
    pub(super) fn chat_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = &self.prefs;
        let rows = vec![
            self.row(
                Some("transcript-layout"),
                true,
                "Chat width",
                Some("Keep chats in a centred column or use the whole pane.".into()),
                vec![self.segmented(
                    "transcript-layout",
                    "Chat width",
                    &p.transcript_layout,
                    &[("chat", "Centred"), ("full", "Full width")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.transcript_layout = v.into()),
                )],
            ),
            self.switch_row(
                Some("expand-work"),
                false,
                "Keep finished work open",
                Some("Leave thinking and steps open after a reply instead of folding them.".into()),
                vec![self.toggle(
                    "expand-work",
                    "Keep finished work open",
                    p.expand_work,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.expand_work = on),
                )],
            ),
        ];
        vec![self.card(None, rows).into_any_element()]
    }
}
