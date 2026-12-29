//! Group a local view of the same receipts for Home and Analytics. Work is
//! linked by session ID, never by matching a task name or a time window.
use super::{Book, History, Key, Total};
use crate::{
    bot::Bot,
    work::{Board, Status},
};
use chrono::{Datelike, Duration, NaiveDate};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Period {
    Today,
    #[default]
    Week,
    Month,
    Quarter,
    Year,
}

impl Period {
    pub const ALL: [Self; 5] = [
        Self::Today,
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
    ];
    pub fn days(self, today: NaiveDate) -> usize {
        match self {
            Self::Today => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
            Self::Year => today.ordinal() as usize,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Week => "7 days",
            Self::Month => "30 days",
            Self::Quarter => "90 days",
            Self::Year => "This year",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Codex,
    Claude,
    Other,
}
impl Filter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All providers",
            Self::Codex => "Codex",
            Self::Claude => "Claude",
            Self::Other => "Other",
        }
    }
    pub fn index(provider: &str) -> usize {
        match provider {
            "codex" => 0,
            "claude" => 1,
            _ => 2,
        }
    }
    pub fn includes(self, index: usize) -> bool {
        match self {
            Self::All => true,
            Self::Codex => index == 0,
            Self::Claude => index == 1,
            Self::Other => index == 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub enum Group {
    #[default]
    Bots,
    Tasks,
    Epics,
    Models,
    Days,
    Cache,
}
impl Group {
    pub const ALL: [Self; 6] = [
        Self::Bots,
        Self::Tasks,
        Self::Epics,
        Self::Models,
        Self::Days,
        Self::Cache,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Bots => "Bots",
            Self::Tasks => "Tasks",
            Self::Epics => "Epics",
            Self::Models => "Models",
            Self::Days => "Days",
            Self::Cache => "Cache",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub label: String,
    pub hint: String,
    pub total: Total,
    pub providers: [Total; 3],
}
impl Row {
    fn add(&mut self, index: usize, total: &Total) {
        self.total.merge(total);
        self.providers[index].merge(total);
    }
}
/// Home uses the calendar and cost totals. Only Analytics needs to
/// attribute usage to individual Bots, tickets and models.
#[derive(Debug)]
pub struct Report {
    pub today: NaiveDate,
    pub period: Period,
    pub year: Vec<u64>,
    pub by_provider: [Total; 3],
    pub prior_by_provider: [Total; 3],
    pub breakdown: Option<Breakdown>,
}

#[derive(Debug)]
pub struct Breakdown {
    pub filter: Filter,
    pub total: Total,
    pub cost_per_task: Option<f64>,
    pub completed: usize,
    groups: HashMap<Group, BTreeMap<String, Row>>,
}

impl Breakdown {
    pub fn rows(&self, group: Group) -> &BTreeMap<String, Row> {
        &self.groups[&group]
    }
}

impl Report {
    pub fn other(&self) -> bool {
        self.by_provider[2].count() > 0
    }

    pub fn prior(&self, filter: Filter) -> Total {
        let mut prior = Total::default();
        for (index, value) in self.prior_by_provider.iter().enumerate() {
            if filter.includes(index) {
                prior.merge(value);
            }
        }
        prior
    }

    pub fn overview(history: &History, period: Period, today: NaiveDate) -> Self {
        Self::collect(history, period, today, |_, _, _, _| {})
    }

    /// Visit each receipt once. Only the selected period contributes rows to
    /// the breakdown, even when the calendar or comparison spans more days.
    fn collect(
        history: &History,
        period: Period,
        today: NaiveDate,
        mut current: impl FnMut(i64, &Key, &Total, usize),
    ) -> Self {
        let days = period.days(today) as i64;
        let from = today - Duration::days(days - 1);
        let prior_start = from - Duration::days(days);
        let mut report = Self {
            today,
            period,
            year: vec![0; today.ordinal() as usize],
            prior_by_provider: Default::default(),
            by_provider: Default::default(),
            breakdown: None,
        };
        for (session, key, total) in history.iter() {
            if key.date > today {
                continue;
            }
            if key.date.year() == today.year() {
                let value = &mut report.year[key.date.ordinal0() as usize];
                *value = value.saturating_add(total.count());
            }
            let index = Filter::index(&key.provider);
            if key.date >= from {
                report.by_provider[index].merge(total);
                current(session, key, total, index);
            } else if key.date >= prior_start {
                report.prior_by_provider[index].merge(total);
            }
        }
        report
    }

    pub fn build<'a>(
        history: &History,
        book: &Book,
        board: &Board,
        bots: impl Iterator<Item = &'a Bot>,
        period: Period,
        filter: Filter,
        today: NaiveDate,
    ) -> Self {
        let mut owners = HashMap::new();
        let mut names = HashMap::new();
        for bot in bots {
            names.insert(bot.id.as_str(), bot.label());
            for session in bot
                .session_id
                .into_iter()
                .chain(bot.habit_sessions.iter().copied())
                .chain(bot.assigned_sessions())
            {
                owners.insert(session, bot.id.as_str());
            }
        }
        let mut tickets = HashMap::new();
        let mut by_id = HashMap::new();
        for t in &board.tickets {
            by_id.insert(t.id.as_str(), t);
            for work in &t.sessions {
                owners.entry(work.id).or_insert(work.bot.as_str());
                tickets.insert(work.id, t);
            }
        }
        let epics: HashMap<_, _> = board
            .epics
            .iter()
            .map(|e| (e.id.as_str(), e.title.as_str()))
            .collect();
        let days = period.days(today);
        let from = today - Duration::days(days as i64 - 1);
        let mut details = Breakdown {
            filter,
            total: Total::default(),
            cost_per_task: None,
            completed: 0,
            groups: Group::ALL
                .into_iter()
                .map(|k| (k, BTreeMap::new()))
                .collect(),
        };
        // Sum into calendar slots before formatting their labels. A busy day
        // can have thousands of receipts, but needs just one row.
        let mut daily = vec![Row::default(); days];
        let mut unpriced = [[0u64; 4]; 3];
        let mut completed = std::collections::HashSet::new();
        let mut completed_cost = Total::default();
        let mut report = Self::collect(history, period, today, |session, key, total, index| {
            if !filter.includes(index) {
                return;
            }
            details.total.merge(total);
            if total.unpriced > 0 {
                // Each history entry is for one model. Its published rates
                // are positive and cover the same buckets in both tiers.
                for (i, sum) in unpriced[index].iter_mut().enumerate() {
                    if total.cost[i] == 0. {
                        *sum = sum.saturating_add(total.tokens[i]);
                    }
                }
            }
            let mut add = |group, id: &str, label: &str, hint: &str| {
                let rows = details.groups.get_mut(&group).unwrap();
                if let Some(row) = rows.get_mut(id) {
                    row.add(index, total);
                } else {
                    let mut row = Row {
                        label: label.into(),
                        hint: hint.into(),
                        ..Default::default()
                    };
                    row.add(index, total);
                    rows.insert(id.to_owned(), row);
                }
            };
            let owner = owners.get(&session).copied().unwrap_or("");
            let name = names
                .get(owner)
                .map(String::as_str)
                .unwrap_or(if owner.is_empty() {
                    "Your sessions"
                } else {
                    "Former Bot"
                });
            add(Group::Bots, owner, name, "");
            let ticket = tickets
                .get(&session)
                .copied()
                .or_else(|| key.ticket.as_deref().and_then(|id| by_id.get(id).copied()));
            if let Some(ticket) = ticket {
                add(Group::Tasks, &ticket.id, &ticket.title, &ticket.id);
                if ticket.status == Status::Done {
                    completed.insert(&ticket.id);
                    completed_cost.merge(total);
                }
            } else {
                add(Group::Tasks, "", "No linked task", "");
            }
            if let Some(id) = ticket.and_then(|t| t.epic.as_deref()) {
                add(Group::Epics, id, epics.get(id).copied().unwrap_or(id), id);
            } else {
                add(Group::Epics, "", "No linked epic", "");
            }
            let name = book
                .model(&key.model)
                .map_or(key.model.as_str(), |m| m.name.as_str());
            add(
                Group::Models,
                &format!("{}/{}", key.provider, key.model),
                name,
                &key.provider,
            );
            daily[(key.date - from).num_days() as usize].add(index, total);
        });
        let rows = details.groups.get_mut(&Group::Days).unwrap();
        for (i, mut row) in daily.into_iter().enumerate() {
            let date = from + Duration::days(i as i64);
            row.label = date.format("%a, %b %-d").to_string();
            rows.insert(date.to_string(), row);
        }
        details.completed = completed.len();
        if !completed.is_empty() && completed_cost.unpriced == 0 {
            details.cost_per_task = Some(completed_cost.usd() / completed.len() as f64);
        }
        for (index, (label, hint)) in [
            ("Uncached input", "New prompt tokens"),
            ("Cache reads", "Reused input"),
            ("Cache writes", "New cache entries"),
            ("Output", "Generated tokens"),
        ]
        .into_iter()
        .enumerate()
        {
            let extract = |input: &Total| {
                let mut part = Total::default();
                part.tokens[index] = input.tokens[index];
                part.cost[index] = input.cost[index];
                part
            };
            let mut row = Row {
                label: label.into(),
                hint: hint.into(),
                ..Default::default()
            };
            for (p, source) in report.by_provider.iter().enumerate() {
                if filter.includes(p) {
                    let mut part = extract(source);
                    part.unpriced = unpriced[p][index];
                    row.add(p, &part);
                }
            }
            details
                .groups
                .get_mut(&Group::Cache)
                .unwrap()
                .insert(index.to_string(), row);
        }
        report.breakdown = Some(details);
        report
    }
}
