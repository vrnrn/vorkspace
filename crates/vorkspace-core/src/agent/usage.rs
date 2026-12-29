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

    pub(crate) fn claude(frame: &Value, metrics: TurnMetrics) -> Vec<Self> {
        let mut result = Self::from_metrics("claude", metrics);
        let creation = &frame["usage"]["cache_creation"];
        result.extended_writes = creation["ephemeral_1h_input_tokens"]
            .as_u64()
            .unwrap_or(0)
            .min(metrics.cache_write_tokens);
        let Some(models) = frame["modelUsage"].as_object() else {
            return vec![result];
        };
        if models.len() == 1 {
            result.model.clone_from(models.keys().next().unwrap());
            return vec![result];
        }
        let mut counts = [0u64; 4];
        let mut parts = Vec::new();
        for (id, data) in models {
            let tokens = [
                "inputTokens",
                "cacheReadInputTokens",
                "cacheCreationInputTokens",
                "outputTokens",
            ]
            .map(|k| data[k].as_u64().unwrap_or(0));
            for (sum, value) in counts.iter_mut().zip(tokens) {
                *sum = sum.saturating_add(value);
            }
            if tokens != [0; 4] {
                parts.push(Self {
                    model: id.clone(),
                    tokens,
                    extended_writes: 0,
                });
            }
        }
        // Provider model totals can include unrelated subagent work. Never
        // add a model summary on top of the authoritative turn total.
        if counts == result.tokens && !parts.is_empty() {
            // A turn-wide lifetime is exact when every write has the same
            // lifetime or when only one model wrote to the cache.
            if result.extended_writes == counts[WRITE] {
                for part in &mut parts {
                    part.extended_writes = part.tokens[WRITE];
                }
            } else if let Some(part) = parts
                .iter_mut()
                .find(|part| part.tokens[WRITE] == counts[WRITE])
            {
                part.extended_writes = result.extended_writes;
            }
            parts
        } else {
            if models.len() > 1 {
                result.model = "Mixed Claude models".into();
            }
            vec![result]
        }
    }
}
