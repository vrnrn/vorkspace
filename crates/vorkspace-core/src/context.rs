//! Context-window accounting for a conversation.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub used: u64,
    pub window: Option<u64>,
}
impl Usage {
    pub fn ratio(self) -> Option<f32> {
        self.window
            .filter(|w| *w > 0)
            .map(|w| (self.used as f64 / w as f64).min(1.) as f32)
    }
    pub fn merge(&mut self, used: Option<u64>, window: Option<u64>) {
        if let Some(used) = used {
            self.used = used;
        }
        if let Some(window) = window.filter(|w| *w > 0) {
            self.window = Some(window);
        }
    }
}

/// A provider snapshot of one context window. Turn metrics, in contrast,
/// accumulate across requests and cannot be used to reconstruct this.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakdown {
    pub categories: Vec<Category>,
    pub reserve: u64,
    pub compact_at: Option<u64>,
    pub estimated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub name: String,
    pub tokens: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<(String, u64)>,
    /// Named entries reported, including any beyond the storage limit.
    /// Message subtotals are categories, so they have no item count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_count: Option<usize>,
    pub deferred: bool,
}

impl Breakdown {
    pub fn used(&self) -> u64 {
        self.categories
            .iter()
            .filter(|c| !c.deferred)
            .fold(0u64, |n, c| n.saturating_add(c.tokens))
    }

    /// Only publish disjoint rows that reconcile with the reported total.
    /// Missing categories stay unknown, never inferred from the transcript.
    pub(crate) fn reconcile(mut self, total: u64) -> Option<Box<Self>> {
        let actual = self
            .categories
            .iter()
            .filter(|c| !c.deferred)
            .try_fold(0u64, |n, c| n.checked_add(c.tokens))?;
        if actual == 0 || actual > total {
            return None;
        }
        if actual < total {
            self.categories.push(Category {
                name: "Other".into(),
                tokens: total - actual,
                ..Default::default()
            });
        }
        self.categories
            .sort_by_key(|row| (row.deferred, std::cmp::Reverse(row.tokens)));
        Some(Box::new(self))
    }

    pub(crate) fn from_counts(total: u64, counts: &[(&str, u64)]) -> Option<Box<Self>> {
        Self {
            categories: counts
                .iter()
                .filter(|(_, n)| *n > 0)
                .map(|&(name, tokens)| Category {
                    name: name.into(),
                    tokens,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
        .reconcile(total)
    }
}

/// One decimal keeps the context panel and turn tooltip compact. Totals
/// spanning many requests use a second decimal in Analytics.
pub fn format_tokens(count: u64) -> String {
    compact_tokens(count, 1)
}

pub fn format_token_total(count: u64) -> String {
    compact_tokens(count, 2)
}

fn compact_tokens(count: u64, precision: usize) -> String {
    let (scale, unit) = match count {
        0..=999 => return count.to_string(),
        1000..=999_999 => (1e3, 'K'),
        1_000_000..=999_999_999 => (1e6, 'M'),
        1_000_000_000..=999_999_999_999 => (1e9, 'B'),
        _ => (1e12, 'T'),
    };
    let mut label = format!("{:.*}", precision, count as f64 / scale);
    label.truncate(label.trim_end_matches('0').trim_end_matches('.').len());
    match (label.as_str(), unit) {
        ("1000", 'K') => "1M".into(),
        ("1000", 'M') => "1B".into(),
        ("1000", 'B') => "1T".into(),
        _ => {
            label.push(unit);
            label
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_labels_promote_rounded_thousands_without_losing_summary_precision() {
        for (count, short, total) in [
            (0, "0", "0"),
            (999, "999", "999"),
            (1000, "1K", "1K"),
            (181_500, "181.5K", "181.5K"),
            (999_960, "1M", "999.96K"),
            (999_999, "1M", "1M"),
            (378_470_000, "378.5M", "378.47M"),
            (999_999_999, "1B", "1B"),
            (999_999_999_999, "1T", "1T"),
            (1_000_000_000_000, "1T", "1T"),
        ] {
            assert_eq!(format_tokens(count), short);
            assert_eq!(format_token_total(count), total);
        }
    }
}
