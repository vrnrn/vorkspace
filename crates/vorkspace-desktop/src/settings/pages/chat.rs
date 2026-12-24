//! ChatPage.
use crate::settings::Preferences;
use crate::settings::SettingsView;

use vorkui::{AnyElement, Context};

impl SettingsView {
    pub(super) fn chat_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let transcript = self.chat_transcript_rows(&p, cx);
        let composer = self.chat_composer_rows(&p, cx);
        vec![
            self.group(None, true, "Transcript", None, None, transcript),
            self.group(None, false, "Composer", None, None, composer),
        ]
    }

    fn chat_composer_rows(&self, p: &Preferences, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![self.row(
            Some("model-controls"),
            true,
            "Model controls",
            Some("Show model options beside the picker instead of inside the model menu.".into()),
            vec![self.segmented(
                "model-controls",
                "Model controls",
                &p.model_controls,
                &[("menu", "Menu"), ("beside", "Beside")],
                cx,
                |this, v, cx| this.update(cx, |p| p.model_controls = v.into()),
            )],
        )]
    }

    fn chat_transcript_rows(&self, p: &Preferences, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            self.row(
                Some("transcript-layout"),
                true,
                "Transcript layout",
                Some("Show prompts at full width or as right-aligned chat bubbles.".into()),
                vec![self.segmented(
                    "transcript-layout",
                    "Transcript layout",
                    &p.transcript_layout,
                    &[("full", "Full width"), ("chat", "Chat")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.transcript_layout = v.into()),
                )],
            ),
            self.switch_row(
                Some("anchor-prompts"),
                false,
                "Anchor prompts to top",
                Some("Place new prompts at the top, with replies below.".into()),
                vec![self.toggle(
                    "anchor-prompts",
                    "Anchor prompts to top",
                    p.anchor_prompts,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.anchor_prompts = on),
                )],
            ),
        ]
    }
}
