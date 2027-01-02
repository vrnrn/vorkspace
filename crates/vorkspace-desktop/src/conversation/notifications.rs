//! Read-only notification snapshots and request-specific approval actions.

use super::*;
use crate::notifications::approvals::{InputKind, PendingInput};
use vorkspace_ui::session_mark::Completion;

impl Conversation {
    /// Losing the stream can leave the outcome unknown until the runner's
    /// receipt is read. Never present a disconnected or cancelled run as done.
    pub(crate) fn background_completion(&self) -> Option<Completion> {
        if self.notification_was_cancelled() {
            return None;
        }
        match self.turn_state() {
            TurnState::Settled(TurnOutcome::Completed) => Some(Completion::Done),
            TurnState::Settled(TurnOutcome::Failed) => Some(Completion::Failed),
            TurnState::Unconfirmed => Some(Completion::Unconfirmed),
            _ => None,
        }
    }

    /// Keep Bot and session notifications in sync. A partial reply may
    /// exist even after a failure, so only read it on confirmed success.
    pub(crate) fn completion_notice(&self, cx: &vorkui::App) -> Option<(Completion, String)> {
        let result = self.background_completion()?;
        let body = match result {
            Completion::Done => self.notification_reply_body(cx),
            Completion::Failed => format!("Failed. {}", self.failure_text()),
            Completion::Unconfirmed => "The session ended without a confirmed result.".into(),
        };
        Some((result, body))
    }

    pub(crate) fn checking_outcome(&self) -> bool {
        self.turn_state() == TurnState::CheckingOutcome
    }

    pub(crate) fn notification_was_cancelled(&self) -> bool {
        self.turn.notification_cancelled
    }
    #[cfg(test)]
    pub(crate) fn request_approval_for_test(&mut self, id: &str, title: &str) {
        self.approvals.push_back(Approval {
            id: id.into(),
            title: title.into(),
            detail: String::new(),
            can_remember: false,
        });
    }
    pub(crate) fn pending_notification_inputs(&self, cx: &vorkui::App) -> Vec<PendingInput> {
        self.approvals
            .iter()
            .map(|approval| PendingInput {
                turn: self.decision_turn(),
                request_id: approval.id.clone(),
                kind: InputKind::Approval,
                label: approval.title.clone(),
                detail: approval.detail.clone(),
            })
            .chain(self.questions.iter().map(|(card, _)| {
                let question = card.read(cx);
                PendingInput {
                    turn: self.decision_turn(),
                    request_id: question.id().to_owned(),
                    kind: InputKind::Question,
                    label: question.notification_label().to_owned(),
                    detail: String::new(),
                }
            }))
            .collect()
    }

    /// A chat can contain many older requests. Only the turn that is still
    /// processing this record can be the source of its Needs you hint.
    pub(crate) fn waiting_on_work(&self, kind: &vorkspace_core::store::BotWorkKind) -> bool {
        use vorkspace_core::store::BotWorkKind;
        if self.decision_turn().is_none() {
            return false;
        }
        match kind {
            BotWorkKind::Task { task } => {
                task.result.is_none()
                    && task
                        .message_id
                        .as_deref()
                        .is_some_and(|id| self.turn_message_id() == Some(id))
            }
            BotWorkKind::Peer {
                request_id, state, ..
            } => {
                *state == vorkspace_core::bot::AskState::New
                    && self.turn.peer.as_ref().is_some_and(|origin| {
                        !origin.answer && origin.request.as_ref() == Some(request_id)
                    })
            }
        }
    }

    /// Home needs only stable identities and counts, even for a large command.
    pub(crate) fn pending_control_ids(&self) -> (Vec<vorkui::EntityId>, Vec<String>) {
        (
            self.questions
                .iter()
                .map(|(card, _)| card.entity_id())
                .collect(),
            self.approvals
                .iter()
                .map(|approval| approval.id.clone())
                .collect(),
        )
    }

    /// Preserve the current form, draft and queue order. Focus the approval
    /// group itself so opening a conversation cannot authorize a command.
    pub(crate) fn reveal_decision(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.decision_turn().is_none() {
            return;
        }
        if let Some((card, _)) = self.questions.front()
            && !self.showing_provider_approval()
        {
            self.prefer_provider_input(InputKind::Question);
            card.update(cx, |card, cx| card.reveal_question(window, cx));
            cx.notify();
        } else {
            self.focus_pending_approval(window, cx);
        }
    }

    /// The host also checks the active tab and pane before suppressing a notice.
    pub(crate) fn notification_reply_body(&self, cx: &vorkui::App) -> String {
        self.transcript.read(cx).notification_reply_body()
    }

    /// Resolve the exact approval represented by the card, even if a newer
    /// request arrived or an older one was resolved while the card was visible.
    /// Questions must open their answer form; they cannot be approved generically.
    pub(crate) fn decide_notification_request(
        &mut self,
        request_id: &str,
        decision: Decision,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_answer() {
            return false;
        }
        let Some(index) = self
            .approvals
            .iter()
            .position(|approval| approval.id == request_id)
        else {
            return false;
        };
        if !matches!(
            decision,
            Decision::Allow | Decision::Session | Decision::Deny
        ) || (matches!(decision, Decision::Session) && !self.approvals[index].can_remember)
        {
            return false;
        }
        if !self.turn.send(request_id.to_owned(), decision) {
            self.status = "The provider is no longer waiting for this approval".into();
            cx.notify();
            return false;
        }
        self.approvals.remove(index);
        self.status = if !self.approvals.is_empty() {
            "Waiting for approval"
        } else if !self.questions.is_empty() {
            "Waiting for your answer"
        } else {
            "Working…"
        }
        .into();
        // Request-level observers need an update even if another request remains.
        cx.emit(SessionChanged::Attention);
        cx.notify();
        true
    }
}
