//! Reuse each session's day totals until a receipt changes or is deleted.
use super::{sql, text_column, Store};
use crate::{
    agent::{usage::Meter, TurnMetrics},
    analytics::{Book, History, Key, PriceSource, Usage},
    time::now_ms,
};
use chrono::{Local, TimeZone};
use rusqlite::OptionalExtension;
use std::{collections::BTreeMap, sync::Arc};

const CACHE: &str = "analytics/model-pricing";
const CHECKED: &str = "analytics/pricing-checked";
const UPDATED: &str = "analytics/pricing-updated";

impl Store {
    fn price_time(&self, key: &str) -> Result<Option<u64>, String> {
        Ok(self.setting(key)?.and_then(|s| s.parse().ok()))
    }

    pub fn price_source(&self) -> Result<PriceSource, String> {
        let _read = sql(self.conn.unchecked_transaction())?;
        self.read_prices()
    }

    fn read_prices(&self) -> Result<PriceSource, String> {
        let bundled = Book::bundled();
        let cache = self
            .setting(CACHE)?
            .and_then(|s| Book::parse(&s).ok())
            .filter(|b| b.as_of >= bundled.as_of);
        Ok(PriceSource {
            checked: self.price_time(CHECKED)?,
            updated: if cache.is_some() {
                self.price_time(UPDATED)?
            } else {
                None
            },
            book: cache.map(Arc::new).unwrap_or(bundled),
        })
    }
}

impl Store {
    /// Windows share one daily check. The network call runs outside SQLite.
    pub fn begin_price_check(&self, manual: bool) -> Result<Option<u64>, String> {
        let tx = self.write_transaction()?;
        let now = now_ms();
        let prior = self.price_time(CHECKED)?.unwrap_or(0);
        // Two windows can request a refresh in the same millisecond. Keep
        // their stamps distinct, but recover after a clock correction.
        let recent = prior <= now.saturating_add(1_000);
        if !manual && recent && now.saturating_sub(prior) < 86_400_000 {
            return Ok(None);
        }
        let at = if recent {
            now.max(prior.saturating_add(1))
        } else {
            now
        };
        self.save_setting(CHECKED, &at.to_string())?;
        sql(tx.commit())?;
        Ok(Some(at))
    }

    pub fn save_prices(&self, at: u64, raw: &str) -> Result<(), String> {
        let next = Book::parse(raw)?;
        let tx = self.write_transaction()?;
        if self.price_time(CHECKED)? != Some(at) {
            return Err("A newer price check started.".into());
        }
        let current = self.read_prices()?;
        if next.as_of < current.book.as_of {
            return Err("GitHub has an older pricing file. Keeping current rates.".into());
        }
        self.save_setting(CACHE, raw)?;
        self.save_setting(UPDATED, &at.to_string())?;
        sql(tx.commit())
    }

    /// Called on a separate read connection. The prompt index avoids all
    /// assistant text, reasoning, attachments and tool output. The same read
    /// snapshot covers revisions, prompt receipts and resolved prices.
    fn usage_for_board(
        &self,
        previous: &History,
        board: Option<&crate::work::Board>,
    ) -> Result<(History, PriceSource), String> {
        let tx = &self.conn;
        let prices = self.read_prices()?;
        // A Bot can finish a ticket entirely inside its main conversation.
        // Count only the originating prompt, and only with one exact link.
        let mut links: BTreeMap<i64, BTreeMap<String, Option<String>>> = BTreeMap::new();
        if let Some(board) = board {
            let mut lookup = sql(tx.prepare("SELECT value FROM settings WHERE key=?1"))?;
            for ticket in &board.tickets {
                let Some(origin) = ticket.origin.as_ref().filter(|origin| origin.valid()) else {
                    continue;
                };
                let block = sql(lookup
                    .query_row([super::bot_evidence::key(origin)], |row| row.get(0))
                    .optional())?;
                if let Some(block) = block {
                    links
                        .entry(origin.session)
                        .or_default()
                        .entry(block)
                        .and_modify(|id| *id = None)
                        .or_insert_with(|| Some(ticket.id.clone()));
                }
            }
        }
        let zone = *Local::now().offset();
        let reuse = previous.zone == Some(zone)
            && previous
                .book
                .as_ref()
                .is_some_and(|book| Arc::ptr_eq(book, &prices.book) || book == &prices.book);
        let mut sessions = BTreeMap::new();
        let mut revisions = sql(tx.prepare(
            "SELECT session_id,revision FROM session_history_revisions WHERE revision>0",
        ))?;
        let mut prompts = sql(tx.prepare(
            "SELECT json_extract(block_json,'$.turn'),block_id FROM session_blocks
             WHERE session_id=?1 AND turn_key IS NOT NULL",
        ))?;
        let mut session_rows = sql(revisions.query([]))?;
        while let Some(row) = sql(session_rows.next())? {
            let session: i64 = sql(row.get(0))?;
            let revision: i64 = sql(row.get(1))?;
            let origins = links.remove(&session).unwrap_or_default();
            // Home totals are independent of task attribution. Keep a detailed
            // cache warm, but always recheck links when Analytics needs them.
            if let Some(old) = previous.sessions.get(&session).filter(|old| {
                reuse && old.revision == revision && (board.is_none() || old.origins == origins)
            }) {
                sessions.insert(session, old.clone());
                continue;
            }
            let mut usage = Usage {
                revision,
                origins,
                ..Default::default()
            };
            let mut rows = sql(prompts.query([session]))?;
            while let Some(row) = sql(rows.next())? {
                let Some(raw) = sql(row.get_ref(0))?
                    .as_str_or_null()
                    .map_err(|e| e.to_string())?
                else {
                    continue;
                };
                let turn: Receipt =
                    serde_json::from_str(raw).map_err(|_| "Unreadable usage in a saved turn.")?;
                let ticket = if usage.origins.is_empty() {
                    None
                } else {
                    usage.origins.get(text_column(row, 1)?).cloned().flatten()
                };
                turn.add_to(&mut usage, &prices.book, ticket);
            }
            sessions.insert(session, Arc::new(usage));
        }
        Ok((
            History {
                sessions,
                book: Some(prices.book.clone()),
                zone: Some(zone),
            },
            prices,
        ))
    }
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Receipt {
    provider: String,
    model: String,
    model_id: Option<String>,
    started_at: Option<i64>,
    completed_at: Option<i64>,
    metrics: Option<TurnMetrics>,
    billing: Vec<Meter>,
}
impl Receipt {
    fn add_to(self, usage: &mut Usage, book: &Book, ticket: Option<String>) {
        let Some(date) = self
            .completed_at
            .or(self.started_at)
            .and_then(|t| Local.timestamp_millis_opt(t).single())
            .map(|t| t.date_naive())
        else {
            return;
        };
        let provider = self.provider;
        let fallback = self
            .model_id
            .filter(|s| !s.is_empty())
            .unwrap_or(self.model);
        let mut record = |meter: Meter, request_known: bool| {
            if meter.tokens == [0; 4] {
                return;
            }
            let model = if meter.model.is_empty() {
                fallback.as_str()
            } else {
                meter.model.as_str()
            };
            let model = if model.is_empty() {
                "Unknown model"
            } else {
                model
            };
            let total = book.quote(&provider, model, &meter, request_known);
            let key = Key {
                date,
                provider: provider.clone(),
                model: model.to_owned(),
                ticket: ticket.clone(),
            };
            usage.days.entry(key).or_default().merge(&total);
        };
        if self.billing.is_empty() {
            if let Some(metrics) = self.metrics {
                record(Meter::from_metrics(&provider, metrics), false);
            }
        } else {
            for part in self.billing {
                record(part, provider == "codex");
            }
        }
    }
}

impl Store {
    /// Cost and calendar totals don't require task attribution or the roster.
    pub fn usage_history(&self, previous: &History) -> Result<(History, PriceSource), String> {
        let _read = sql(self.conn.unchecked_transaction())?;
        self.usage_for_board(previous, None)
    }

    pub fn usage_report(
        &self,
        previous: &History,
        period: crate::analytics::Period,
        filter: crate::analytics::Filter,
    ) -> Result<(History, PriceSource, crate::analytics::Report), String> {
        let read = sql(self.conn.unchecked_transaction())?;
        let board = self.work_board()?;
        let (history, prices) = self.usage_for_board(previous, Some(&board))?;
        let mut bots = crate::bot::Roster::load(self)?.bots;
        // Retired Bot sessions are still attributable. Don't silently
        // relabel their old activity as the user's own work.
        {
            let mut archive = sql(self.conn.prepare(
                "SELECT json_extract(value,'$.bot') FROM settings WHERE key GLOB 'team-archive/*'",
            ))?;
            let mut rows = sql(archive.query([]))?;
            while let Some(row) = sql(rows.next())? {
                bots.push(serde_json::from_str(text_column(row, 0)?).map_err(|e| e.to_string())?);
            }
        }
        drop(read);
        let report = crate::analytics::Report::build(
            &history,
            &prices.book,
            &board,
            bots.iter(),
            period,
            filter,
            Local::now().date_naive(),
        );
        Ok((history, prices, report))
    }
}
