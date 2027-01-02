use super::*;
use crate::runtime::{ProviderBinding, TranscriptPatch, TurnTransition};

// Reconnect needs the current turn only. Apply each changed tail in place;
// retain the still-pending requests, never a replay log of tool actions.
impl Update {
    pub(super) fn observe(&mut self, next: &Self) {
        if let TranscriptPatch::Tail { start, rows } = &next.transcript {
            if let TranscriptPatch::Tail {
                start: base,
                rows: history,
            } = &mut self.transcript
                && let Some(ix) = start.checked_sub(*base).filter(|ix| *ix <= history.len())
            {
                history.truncate(ix);
                history.extend_from_slice(rows);
            } else {
                self.transcript.clone_from(&next.transcript);
            }
        }
        if !matches!(next.transition, TurnTransition::Progress) {
            self.transition.clone_from(&next.transition);
        }
        if !matches!(next.binding, ProviderBinding::Unchanged) {
            self.binding.clone_from(&next.binding);
        }
        if let Some(configuration) = &next.configuration {
            configuration.clone().merge_into(&mut self.configuration);
        }
        if !next.status.is_empty() {
            self.status.clone_from(&next.status);
        }
        self.turn_ready |= next.turn_ready;
        self.handoff_retired |= next.handoff_retired;
        if let Some((id, Ok(()))) = &next.input_result {
            self.accepted_input = Some(id.clone());
        }
        macro_rules! remember{
            ($($field:ident),*)=>{$(if next.$field.is_some(){self.$field.clone_from(&next.$field);})*}
        }
        remember!(
            title,
            commands,
            provider_turn_id,
            input_result,
            model,
            context,
            metrics
        );
        if next.context.is_some() {
            self.context_breakdown.clone_from(&next.context_breakdown);
        }
        self.approvals.retain(|old| {
            !next.approvals_resolved.contains(&old.id)
                && !next.approvals.iter().any(|a| a.id == old.id)
        });
        self.questions.retain(|old| {
            !next.questions_resolved.contains(&old.id)
                && !next.questions.iter().any(|q| q.id == old.id)
        });
        self.approvals.extend_from_slice(&next.approvals);
        self.questions.extend_from_slice(&next.questions);
    }
}
