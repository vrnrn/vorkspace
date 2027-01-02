//! Provider-to-view publication of transcript changes and turn outcomes.
use vorkspace_core::{agent::Approval, provider, transcript::Row};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Update {
    pub transition: TurnTransition,
    pub committed_range: Option<(i64, i64)>,
    pub reconnected: bool,
    pub title: Option<String>,
    /// Only the runner needs to distinguish a proven refusal from uncertain delivery.
    #[serde(skip)]
    pub input_refused: bool,
    /// Runner only. The opening input and its linked question, if any,
    /// have committed together. A provider acknowledgement can precede this.
    #[serde(skip)]
    pub opening_committed: bool,
    pub transcript: TranscriptPatch,
    pub commands: Option<Vec<provider::NativeCommand>>,
    pub provider_turn_id: Option<String>,
    pub turn_ready: bool,
    pub input_result: Option<(String, Result<(), String>)>,
    /// Reconnect only. The last confirmed live input, which a later refusal
    /// in `input_result` does not replace.
    pub accepted_input: Option<String>,
    pub binding: ProviderBinding,
    pub model: Option<String>,
    pub configuration: Option<ProviderConfiguration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_breakdown: Option<Box<vorkspace_core::context::Breakdown>>,
    pub context: Option<vorkspace_core::context::Usage>,
    pub metrics: Option<vorkspace_core::agent::TurnMetrics>,
    pub approvals: Vec<Approval>,
    pub approvals_resolved: Vec<String>,
    pub questions: Vec<vorkspace_core::agent::Question>,
    pub questions_resolved: Vec<String>,
    pub handoff_retired: bool,
    pub status: String,
}

/// An observed binding is published only after its owner commits it.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ProviderBinding {
    #[default]
    Unchanged,
    Set(Option<String>),
}

/// A saved provider observation and the local choice it is allowed to refresh.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ProviderConfiguration {
    pub revision: u64,
    pub provider_id: Option<String>,
    pub patch: vorkspace_core::agent::ConfigurationPatch,
}

impl ProviderConfiguration {
    pub(super) fn merge_into(self, saved: &mut Option<Self>) {
        if let Some(previous) = saved
            && previous.revision == self.revision
            && previous.provider_id == self.provider_id
        {
            previous.patch.merge(self.patch);
        } else {
            *saved = Some(self);
        }
    }
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub enum TurnTransition {
    #[default]
    Progress,
    /// The provider confirmed this exact input.
    MessageAccepted(String),
    /// The display connection is down. No provider state was observed.
    #[serde(skip)]
    Reconnecting,
    /// A local Stop request failed before the runner could confirm it.
    #[serde(skip)]
    StopFailed(String),
    Settled(TurnSettlement),
}

impl TurnTransition {
    pub fn settled(outcome: TurnOutcome) -> Self {
        Self::Settled(TurnSettlement {
            outcome,
            refresh_history: false,
            usage_limit: None,
            prompt_suggestion: None,
        })
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct TurnSettlement {
    pub outcome: TurnOutcome,
    /// Independent edits were kept in storage. Refresh after the last live patch.
    pub refresh_history: bool,
    pub usage_limit: Option<vorkspace_core::limit::Limit>,
    /// Ephemeral composer text. Never part of the saved conversation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_suggestion: Option<String>,
}

impl Update {
    pub fn finished(&self) -> bool {
        matches!(self.transition, TurnTransition::Settled(_))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn settlement(&self) -> Option<&TurnSettlement> {
        match &self.transition {
            TurnTransition::Settled(settlement) => Some(settlement),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TurnOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// A live patch is always relative to the stored transcript, never to the viewport.
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub enum TranscriptPatch {
    #[default]
    Unchanged,
    Tail {
        start: usize,
        rows: Vec<Row>,
    },
}

impl TranscriptPatch {
    pub(super) fn tail(start: usize, rows: Vec<Row>) -> Self {
        if rows.is_empty() {
            Self::Unchanged
        } else {
            Self::Tail { start, rows }
        }
    }

    #[cfg(test)]
    pub(super) fn rows(&self) -> &[Row] {
        match self {
            Self::Unchanged => &[],
            Self::Tail { rows, .. } => rows,
        }
    }
}
