//! Reconcile document references without changing the transcript's source rows.
use super::*;
use serde_json::Value;

fn document(value: &Value) -> Option<&str> {
    (value["type"] == "document")
        .then(|| value["documentId"].as_str())
        .flatten()
        .filter(|id| !id.trim().is_empty())
}

struct Card {
    key: (usize, usize),
    value: Value,
}

pub(super) struct Previous(HashMap<(usize, String), (usize, usize)>);
impl Previous {
    pub(super) fn new(rows: &[UiRow], messages: &[Message]) -> Self {
        Self(
            rows.iter()
                .filter_map(|row| {
                    let Body::BotCard(value) = &row.body else {
                        return None;
                    };
                    if row.key.1 < usize::MAX / 2 {
                        return None;
                    }
                    Some((
                        (messages.get(row.message)?.turn, document(value)?.to_owned()),
                        row.key,
                    ))
                })
                .collect(),
        )
    }
}

#[derive(Default)]
pub(super) struct Cards {
    cards: HashMap<usize, Card>,
    sources: HashSet<usize>,
}

impl Cards {
    pub(super) fn collect(view: &TranscriptView, start: usize, previous: Previous) -> Self {
        let mut result = Self::default();
        let mut anchors = HashMap::new();
        let mut used = HashSet::new();
        let mut at = start;
        let mut run = start;
        while at < view.source.len() {
            let next = (at + 1..view.source.len())
                .find(|&i| view.source[i].first)
                .unwrap_or(view.source.len());
            let row = &view.source[at];
            if row.is_prompt() {
                run = next;
            } else if row.role == "bot-card" {
                let text: String = view.source[at..next]
                    .iter()
                    .map(|row| row.text.as_str())
                    .collect();
                if let Ok(mut value) = serde_json::from_str::<Value>(&text)
                    && let Some(id) = document(&value)
                {
                    let group = if view.bot {
                        view.bot_group_start(run)
                    } else {
                        run
                    };
                    let identity = (group, id.to_owned());
                    result.sources.insert(at);
                    if let Some(&anchor) = anchors.get(&identity) {
                        let card = result
                            .cards
                            .get_mut(&anchor)
                            .expect("first reference was stored");
                        // Preserve the first action identity while refreshing its display fields.
                        for (key, field) in value.as_object_mut().expect("validated document card")
                        {
                            if key != "id" || card.value.get("id").is_none() {
                                card.value[key] = field.take();
                            }
                        }
                    } else {
                        let key = previous
                            .0
                            .get(&identity)
                            .copied()
                            .filter(|key| used.insert(*key))
                            .unwrap_or_else(|| {
                                let mut key = (at, usize::MAX / 2);
                                while !used.insert(key) {
                                    key.1 += 1;
                                }
                                key
                            });
                        anchors.insert(identity, at);
                        result.cards.insert(at, Card { key, value });
                    }
                }
            }
            at = next;
        }
        result
    }

    pub(super) fn owns(&self, at: usize) -> bool {
        self.sources.contains(&at)
    }

    pub(super) fn rows(&self, at: usize, message: usize) -> impl Iterator<Item = UiRow> + '_ {
        self.cards.get(&at).into_iter().map(move |card| UiRow {
            key: card.key,
            body: Body::BotCard(card.value.clone()),
            message,
            first: false,
            last: false,
            work: false,
            work_tail: false,
            thought_phase: None,
        })
    }
}
