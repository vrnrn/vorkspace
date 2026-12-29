//! A provider usage limit, as recorded on a session.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Limit {
    pub resets_at: Option<i64>,
}

impl Limit {
    pub fn from_error(message: &str) -> Option<Self> {
        // Claude's synthetic assistant errors use this code before the result
        // frame arrives. Ordinary transient HTTP 429s must remain retryable.
        if message.trim().eq_ignore_ascii_case("rate_limit") {
            return Some(Self::default());
        }
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(concat!(
                "(?i)",
                "(?:usage|spending|monthly|weekly|daily)[ _]limit[ _](?:reached|exceeded)",
                "|(?:quota|credits?) (?:exceeded|exhausted|depleted)",
                "|insufficient[_ ](?:quota|credits)",
                "|hit your (?:(?:usage|session) )?limit",
                "|credit balance is too low",
                "|reached (?:its|your) usage limit",
            ))
            .expect("valid usage limit pattern")
        });
        PATTERN.is_match(message).then(Self::default)
    }

    /// Extra-usage refusals fall back to the subscription and do not stop a turn.
    pub(crate) fn from_claude_info(info: &Value) -> Option<Self> {
        (info["status"] == "rejected"
            && info["isUsingOverage"] != true
            && info["rateLimitType"] != "overage")
            .then(|| Self {
                resets_at: timestamp(&info["resetsAt"]),
            })
    }
}

fn timestamp(value: &Value) -> Option<i64> {
    let numeric = value
        .as_f64()
        .or_else(|| value.as_str()?.parse::<f64>().ok());
    if let Some(n) = numeric.filter(|n| n.is_finite() && *n > 0.) {
        return Some(if n > 10_000_000_000. { n } else { n * 1000. } as i64);
    }
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}
