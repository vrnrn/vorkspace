use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Review {
    Ready,
    Saving,
    Retry,
}

impl Conversation {
    pub(super) fn refresh_submission_recovery(&mut self, cx: &mut Context<Self>) {
        if self.submission_review != Review::Ready {
            return;
        }
        self.submission_recovery_epoch = self.submission_recovery_epoch.wrapping_add(1);
        let epoch = self.submission_recovery_epoch;
        let store = self.store.clone();
        let id = self.summary.id;
        let work = cx
            .background_executor()
            .spawn(async move { locked(&store)?.session_submission_recovery(id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.install_submission_recovery(epoch, result, cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn install_submission_recovery(
        &mut self,
        epoch: u64,
        result: Result<Option<vorkspace_core::store::SubmissionReceipt>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.submission_recovery_epoch != epoch {
            return;
        }
        match result {
            Ok(receipt) => self.unconfirmed_submission = receipt,
            Err(error) => self.status = format!("Cannot read local send recovery: {error}"),
        }
        cx.notify();
    }
    // The receipt owns the original draft, even if /plan or a skill
    // changed the text on its way to the provider.
    pub(super) fn unconfirmed_draft(&self, cx: &vorkui::App) -> bool {
        self.unconfirmed_submission
            .as_ref()
            .is_some_and(|receipt| self.is_current_draft(&receipt.user_turn_id, cx))
    }

    pub(super) fn local_submission_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let receipt = self.unconfirmed_submission.as_ref()?;
        let snapshot = receipt.user_turn.as_ref();
        let compaction = snapshot.is_none()
            && receipt
                .attempt_id
                .starts_with(vorkspace_runtime::runtime::manual_compaction::ATTEMPT_PREFIX);
        let retained = self.unconfirmed_draft(cx);
        let disabled = self.submission_review == Review::Saving
            || self.turn_in_flight()
            || self.input.read(cx).is_composing();
        let retry = self.submission_review == Review::Retry;
        let restore =
            !retry && snapshot.is_some_and(|s| s["text"].is_string()) && self.composer_vacant(cx);
        let hint = if retry {
            "Your choice hasn’t been saved yet."
        } else if compaction {
            "Check the context meter before compacting again."
        } else if retained || restore || snapshot.is_none() {
            "Check the chat before sending this again."
        } else {
            "An earlier message may already be in the chat. Clear this draft to restore a copy."
        };
        let (action, label) = if retry {
            ("Retry save", "Retry save")
        } else if retained {
            ("Keep draft", "Keep draft")
        } else {
            ("Dismiss", "Dismiss notice")
        };
        Some(
            div()
                .id("submission-review")
                .debug_selector(|| "submission-review".into())
                .role(Role::Status)
                .aria_label(hint)
                .px_3()
                .pt_2()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .text_color(content(0.75))
                .child(div().flex_1().min_w(px(140.)).child(hint))
                .when(restore, |d| {
                    d.child(
                        crate::controls::secondary_button(
                            "submission-restore",
                            "Restore a copy",
                            true,
                            disabled,
                        )
                        .child("Restore a copy")
                        .on_click(
                            cx.listener(|this, _, _, cx| this.review_local_submission(true, cx)),
                        ),
                    )
                })
                .child(
                    crate::controls::secondary_button("submission-dismiss", label, false, disabled)
                        .child(action)
                        .on_click(
                            cx.listener(|this, _, _, cx| this.review_local_submission(false, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
    fn review_local_submission(&mut self, restore: bool, cx: &mut Context<Self>) {
        if self.submission_review == Review::Saving
            || self.turn_in_flight()
            || self.input.read(cx).is_composing()
            || (restore && (self.submission_review == Review::Retry || !self.composer_vacant(cx)))
        {
            return;
        }
        let Some(receipt) = self.unconfirmed_submission.as_ref() else {
            return;
        };
        let attempt = receipt.attempt_id.clone();
        let retained = self.unconfirmed_draft(cx);
        if restore {
            let Some(snapshot) = receipt.user_turn.as_ref() else {
                return;
            };
            let Some(text) = snapshot["text"].as_str() else {
                return;
            };
            self.attachments = snapshot["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["path"].as_str().map(std::path::PathBuf::from))
                .collect();
            self.input
                .update(cx, |input, cx| input.set_text(text.into(), cx));
            self.persist_composer(cx);
        } else if retained {
            self.keep_draft_copy(cx);
        }
        // Retrying only flushes the current snapshot. It must never restore
        // over text the user has typed since the original click.
        let draft = self.composer_draft.writer.clone();
        let store = self.store.clone();
        let id = self.summary.id;
        self.submission_recovery_epoch = self.submission_recovery_epoch.wrapping_add(1);
        let epoch = self.submission_recovery_epoch;
        self.submission_review = Review::Saving;
        let executor = cx.background_executor().clone();
        let work = cx.background_executor().spawn(async move {
            let save = || {
                composer_draft::flush(&draft)?;
                let store = locked(&store)?;
                store.acknowledge_local_submission(id, &attempt)?;
                store.latest_unconfirmed_submission(id)
            };
            // Both writes are idempotent. Give a transient failure one quiet
            // retry, without replaying the prompt or holding a database lock.
            match save() {
                Ok(next) => Ok(next),
                Err(_) => {
                    executor.timer(std::time::Duration::from_millis(250)).await;
                    save()
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.submission_review = Review::Ready;
                if this.submission_recovery_epoch != epoch {
                    return;
                }
                match result {
                    Ok(receipt) => this.unconfirmed_submission = receipt,
                    Err(_) => this.submission_review = Review::Retry,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
