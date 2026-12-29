//! API-equivalent costs. Token counts are independent of the price book.
//! Reads, writes, new input and output are disjoint, even for Codex where
//! the provider includes cache reads in input and reasoning in output.
use crate::agent::usage::{Meter, INPUT, OUTPUT, READ, WRITE};
use std::collections::BTreeMap;

mod pricing;
mod report;
pub use pricing::{Book, PriceSource, Rates, PRICE_URL};
pub use report::{Breakdown, Filter, Group, Period, Report, Row};

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Total {
    pub tokens: [u64; 4],
    /// USD, in the same order as tokens.
    pub cost: [f64; 4],
    pub unpriced: u64,
    pub uncertain_tier: bool,
}
impl Total {
    pub fn count(&self) -> u64 {
        self.tokens.iter().copied().fold(0, u64::saturating_add)
    }
    pub fn usd(&self) -> f64 {
        self.cost.iter().sum()
    }
    pub fn hit_rate(&self) -> Option<f64> {
        let prompt: f64 = self.tokens[..OUTPUT].iter().map(|&n| n as f64).sum();
        (prompt > 0.).then(|| self.tokens[READ] as f64 / prompt)
    }
    pub fn merge(&mut self, other: &Self) {
        for i in 0..4 {
            self.tokens[i] = self.tokens[i].saturating_add(other.tokens[i]);
            self.cost[i] += other.cost[i];
        }
        self.unpriced = self.unpriced.saturating_add(other.unpriced);
        self.uncertain_tier |= other.uncertain_tier;
    }
}

/// A session can use different models on different days. The cache contains
/// no conversation text, raw provider data, tool output or ticket descriptions.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub struct Key {
    pub date: chrono::NaiveDate,
    pub provider: String,
    pub model: String,
    pub ticket: Option<String>,
}

#[derive(Default)]
pub(crate) struct Usage {
    pub revision: i64,
    /// Only saved request links, not a copy of every message. Multiple
    /// tickets created by the same prompt cannot split its cost reliably.
    pub origins: BTreeMap<String, Option<String>>,
    pub days: BTreeMap<Key, Total>,
}

#[derive(Default)]
pub struct History {
    pub(crate) sessions: BTreeMap<i64, std::sync::Arc<Usage>>,
    pub(crate) book: Option<std::sync::Arc<Book>>,
    pub(crate) zone: Option<chrono::FixedOffset>,
}
impl History {
    pub fn iter(&self) -> impl Iterator<Item = (i64, &Key, &Total)> {
        self.sessions.iter().flat_map(|(&session, usage)| {
            usage
                .days
                .iter()
                .map(move |(key, total)| (session, key, total))
        })
    }
}

#[cfg(test)]
mod tests;
