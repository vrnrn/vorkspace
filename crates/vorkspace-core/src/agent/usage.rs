//! Provider usage before prices or task ownership are known. Each token
//! belongs to one of four buckets. Reasoning is already included in output.
use super::TurnMetrics;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const INPUT: usize = 0;
pub const READ: usize = 1;
pub const WRITE: usize = 2;
pub const OUTPUT: usize = 3;

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meter {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    pub tokens: [u64; 4],
    #[serde(default, skip_serializing_if = "is_zero")]
    pub extended_writes: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Meter {
    pub(crate) fn from_metrics(provider: &str, m: TurnMetrics) -> Self {
        let input = if provider == "codex" {
            m.input_tokens.saturating_sub(m.cache_read_tokens)
        } else {
            m.input_tokens
        };
        Self {
            tokens: [
                input,
                m.cache_read_tokens,
                m.cache_write_tokens,
                m.output_tokens,
            ],
            ..Default::default()
        }
    }

    pub(crate) fn codex(last: &Value) -> Option<Self> {
        let n = |k: &str| last[k].as_u64().unwrap_or(0);
        let input = n("inputTokens");
        let read = n("cachedInputTokens");
        let output = n("outputTokens");
        let write = n("cacheWriteInputTokens");
        // Some responses include cache writes in the input count. The
        // request total is authoritative whenever that distinction is known.
        let included = last["totalTokens"].as_u64() == Some(input.checked_add(output)?);
        let fresh = input
            .checked_sub(read)?
            .checked_sub(if included { write } else { 0 })?;
        let tokens = [fresh, read, write, output];
        (tokens != [0; 4]).then(|| Self {
            tokens,
            extended_writes: n("cacheWrite12hInputTokens").min(write),
            ..Self::default()
        })
    }

    pub(crate) fn claude(frame: &Value) -> (Option<Vec<Self>>, Self) {
        let usage = &frame["usage"];
        let tokens = [
            "input_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
            "output_tokens",
        ]
        .map(|k| usage[k].as_u64().unwrap_or(0));
        let mut turn = Self {
            tokens,
            extended_writes: usage["cache_creation"]["ephemeral_1h_input_tokens"]
                .as_u64()
                .unwrap_or(0)
                .min(tokens[WRITE]),
            ..Default::default()
        };
        let Some(models) = frame["modelUsage"].as_object() else {
            return (None, turn);
        };
        let mut totals = Vec::with_capacity(models.len());
        for (id, data) in models {
            let counts = [
                "inputTokens",
                "cacheReadInputTokens",
                "cacheCreationInputTokens",
                "outputTokens",
            ]
            .map(|k| data[k].as_u64());
            if counts.iter().all(Option::is_none) {
                continue; // Some frames only identify the model and context window.
            }
            let tokens = counts.map(Option::unwrap_or_default);
            totals.push(Self {
                model: id.clone(),
                tokens,
                extended_writes: data["cacheCreationEphemeral1hInputTokens"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(tokens[WRITE]),
            });
        }
        // An empty map with no main-loop usage is an explicit reset.
        if totals.is_empty() && (!models.is_empty() || turn.tokens != [0; 4]) {
            if let Some((id, _)) = models.iter().next().filter(|_| models.len() == 1) {
                turn.model.clone_from(id);
            }
            return (None, turn);
        }
        (Some(totals), turn)
    }

    /// All counters belong to one Claude session. A missing model or a
    /// counter that moved backwards means the session started over.
    fn increases(previous: &[Self], totals: &[Self]) -> Option<Vec<Self>> {
        let mut old: std::collections::HashMap<_, _> =
            previous.iter().map(|m| (m.model.as_str(), m)).collect();
        let mut increments = Vec::new();
        for now in totals {
            let mut part = now.clone();
            if let Some(last) = old.remove(now.model.as_str()) {
                for (token, before) in part.tokens.iter_mut().zip(last.tokens) {
                    *token = token.checked_sub(before)?;
                }
                part.extended_writes = now
                    .extended_writes
                    .saturating_sub(last.extended_writes)
                    .min(part.tokens[WRITE]);
            }
            if part.tokens != [0; 4] {
                increments.push(part);
            }
        }
        old.is_empty().then_some(increments)
    }

    fn claude_delta(
        previous: &mut Vec<Self>,
        totals: Vec<Self>,
        turn: &Self,
        first: bool,
    ) -> Vec<Self> {
        // A repeated snapshot in one run is a replay. A new process can
        // instead start at zero and spend exactly as much as its predecessor.
        let same = *previous == totals;
        if same && (!first || turn.tokens == [0; 4]) {
            return Vec::new();
        }
        // A CLI that exited abruptly can resume the text without restoring
        // counters. Its next result may exceed the previous one yet still
        // contain just this turn.
        let mut parts = if same
            || previous.is_empty()
            || matches!(totals.as_slice(), [only] if only.tokens == turn.tokens)
        {
            totals.clone()
        } else {
            Self::increases(previous, &totals).unwrap_or_else(|| totals.clone())
        };
        *previous = totals;
        parts.retain(|part| part.tokens != [0; 4]);
        // Older result formats only identify cache lifetimes on the main
        // loop. Use them when the attribution to model writes is unambiguous.
        let writes = parts
            .iter()
            .fold(0u64, |n, m| n.saturating_add(m.tokens[WRITE]));
        if writes == turn.tokens[WRITE]
            && turn.extended_writes > 0
            && parts.iter().all(|m| m.extended_writes == 0)
        {
            for part in &mut parts {
                if turn.extended_writes == writes {
                    part.extended_writes = part.tokens[WRITE];
                } else if part.tokens[WRITE] == writes {
                    part.extended_writes = turn.extended_writes;
                }
            }
        }
        parts
    }

    // A result without model counters can still report main-loop usage.
    // Advance the known model so the next snapshot excludes those tokens.
    fn advance_model(&self, totals: &mut Vec<Self>, selected: Option<&str>) {
        let model = if self.model.is_empty() {
            let Some(id) = selected.filter(|id| !id.is_empty()) else {
                return;
            };
            id
        } else {
            &self.model
        };
        if let Some(old) = totals.iter_mut().find(|m| m.model == model) {
            for (value, extra) in old.tokens.iter_mut().zip(self.tokens) {
                *value = value.saturating_add(extra);
            }
            old.extended_writes = old.extended_writes.saturating_add(self.extended_writes);
        } else {
            totals.push(Self {
                model: model.to_owned(),
                tokens: self.tokens,
                extended_writes: self.extended_writes,
            });
        }
    }
}

impl super::TurnInfo {
    /// A single app run can receive several results as background tasks finish.
    /// Derive both the displayed token count and pricing from the same increments.
    pub fn record_claude_usage(
        &mut self,
        previous: &mut Option<Vec<Meter>>,
        totals: Option<Vec<Meter>>,
        mut turn: Meter,
    ) {
        let parts = match (previous.as_mut(), totals) {
            (Some(known), Some(totals)) => {
                Meter::claude_delta(known, totals, &turn, self.billing.is_empty())
            }
            (None, Some(totals)) => {
                // Without an earlier snapshot we can't separate old work
                // from helpers. Count this reply and remember the snapshot.
                if let [only] = totals.as_slice() {
                    turn.model.clone_from(&only.model);
                }
                *previous = Some(totals);
                if turn.tokens == [0; 4] {
                    return;
                }
                vec![turn]
            }
            (known, None) => {
                if let Some(known) = known {
                    turn.advance_model(known, self.model_id.as_deref());
                }
                vec![turn]
            }
        };
        if parts.is_empty() {
            return;
        }
        let metrics = self.metrics.get_or_insert_default();
        for part in parts {
            let [input, read, write, output] = part.tokens;
            metrics.input_tokens = metrics.input_tokens.saturating_add(input);
            metrics.cache_read_tokens = metrics.cache_read_tokens.saturating_add(read);
            metrics.cache_write_tokens = metrics.cache_write_tokens.saturating_add(write);
            metrics.output_tokens = metrics.output_tokens.saturating_add(output);
            self.billing.push(part);
        }
        let prompt = metrics.input_tokens as f64
            + metrics.cache_read_tokens as f64
            + metrics.cache_write_tokens as f64;
        metrics.cache_hit_percent =
            (prompt > 0.).then(|| metrics.cache_read_tokens as f64 / prompt * 100.);
    }
}
