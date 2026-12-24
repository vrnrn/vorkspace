//! Read-only notification snapshots and request-specific approval actions.

use super::*;
use crate::notifications::approvals::{InputKind, PendingInput};

impl Conversation {
    pub(crate) fn notification_was_cancelled(&self) -> bool {
        self.notification_cancelled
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
                request_id: approval.id.clone(),
                kind: InputKind::Approval,
                label: approval.title.clone(),
                detail: approval.detail.clone(),
            })
            .chain(self.questions.iter().map(|(card, _)| {
                let question = card.read(cx);
                PendingInput {
                    request_id: question.id().to_owned(),
                    kind: InputKind::Question,
                    label: question.notification_label().to_owned(),
                    detail: String::new(),
                }
            }))
            .collect()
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
        let Some(controls) = &self.controls else {
            self.status = "The provider is no longer waiting for this approval".into();
            cx.notify();
            return false;
        };
        if controls
            .send(Control {
                id: request_id.to_owned(),
                decision,
            })
            .is_err()
        {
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
