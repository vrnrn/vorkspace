use super::*;
use crate::composer::composer_completion::Picked;
use vorkspace_core::provider;

impl Conversation {
    pub(super) fn command_picked(&mut self, command: Picked, cx: &mut Context<Self>) {
        if self.assignment.is_some() {
            return;
        }
        self.requested_menu = match command {
            Picked::Plan => return self.enable_plan(cx),
            Picked::Model => Some(ComposerMenu::Model),
            Picked::Permissions => Some(ComposerMenu::Access),
        };
        cx.notify();
    }

    pub(super) fn project_review(&self, text: &str) -> bool {
        self.summary.provider == "codex"
            && self.settings.bot.is_none()
            && vorkspace_core::composer::consume_command(text, "review").is_some()
    }

    /// Returns true when this input belongs to a local command, including failures.
    /// A rejected command keeps its draft and attachments intact.
    pub(super) fn handle_local_command(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.input.read(cx).content.trim();
        // The Send button and a dismissed picker still honor exact local commands.
        if let Some((replacement, action)) = self.completion.read(cx).shortcut(text) {
            self.input
                .update(cx, |input, cx| input.set_text(replacement.into(), cx));
            if let Some(action) = action {
                self.command_picked(action, cx);
            }
            return true;
        }
        if self.project_review(text) {
            let reason = if self.settings.plan {
                Some("Leave Plan mode before starting a review.")
            } else if !self.attachments.is_empty() || self.completion.read(cx).has_selected_skills()
            {
                Some("Remove attachments and selected skills before starting a review.")
            } else {
                None
            };
            if let Some(reason) = reason {
                self.composer_draft.refusal = Some(reason.into());
                cx.notify();
                return true;
            }
        }
        if !text.eq_ignore_ascii_case("/compact") {
            return false;
        }
        self.compact_context(cx);
        true
    }

    pub(super) fn compact_context(&mut self, cx: &mut Context<Self>) {
        if self.assignment.is_some()
            || self.is_stopping()
            || self.attaching
            || self.input.read(cx).is_composing()
            || self.turn.connected()
            || self.needs_approval()
            || !self.questions.is_empty()
        {
            return;
        }
        if self.turn_in_flight() {
            self.status = "Wait for the current turn to finish before compacting context.".into();
            cx.notify();
            return;
        }
        let typed = self
            .input
            .read(cx)
            .content
            .trim()
            .eq_ignore_ascii_case("/compact");
        if typed && !self.attachments.is_empty() {
            self.status = "Remove the attachments before compacting context.".into();
            cx.notify();
            return;
        }
        let kind = Kind::from_id(&self.summary.provider);
        if !provider::supports_compact(kind) {
            self.status = format!(
                "Context compaction is not supported by the native {} transport.",
                kind.label()
            );
            cx.notify();
            return;
        }
        if self.summary.provider_id.is_none() {
            self.status = "Send a message before compacting this chat.".into();
            cx.notify();
            return;
        }
        if !self.loaded {
            return;
        }
        let mut settings = self.settings_with_model();
        settings.disable_claude_hooks = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_some_and(|preferences| !preferences.claude_hooks);
        let view = cx.weak_entity();
        let Some(admission) = turn_driver::admit(&self.store, self.summary.id, view, cx) else {
            self.status = turn_driver::unavailable_reason(cx).into();
            cx.notify();
            return;
        };
        let message_id = if typed {
            let Some(id) = self.prepare_composer_submission(cx) else {
                return;
            };
            id
        } else {
            vorkspace_core::session::new_id()
        };
        self.begin_turn(cx);
        self.status = "Compacting context…".into();
        self.completion
            .update(cx, |completion, cx| completion.dismiss(cx));
        let projection = turn_projection::TurnProjection::new(
            self.submission_generation,
            self.summary.provider.clone(),
            self.summary.provider_id.clone(),
            settings.model.clone(),
        );
        let connection = admission.launch(
            vorkspace_runtime::runtime::TurnInput {
                compact: true,
                summary: self.summary.clone(),
                prompt: String::new(),
                settings,
                message_id,
            },
            projection,
            self.settings_write.take(),
            cx,
        );
        self.connect_turn(connection, None, cx);
    }
}
