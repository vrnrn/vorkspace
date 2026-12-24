//! Identity shared by every session-owning module, independent of how it is stored.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub id: i64,
    pub title: String,
    pub provider: String,
    pub cwd: String,
    pub provider_id: Option<String>,
    pub has_messages: bool,
    /// Unix milliseconds.
    pub updated_at: u64,
    pub archived: bool,
    pub pinned: bool,
}

pub fn new_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// Vorkspace session IDs cross the JSON boundary to JavaScript.
pub fn valid_id(id: i64) -> bool {
    (1..=9_007_199_254_740_991).contains(&id)
}

pub fn id(value: &serde_json::Value) -> Option<i64> {
    value.as_i64().filter(|&id| valid_id(id))
}

impl Session {
    pub fn has_default_title(&self) -> bool {
        self.title
            == format!(
                "New {} session",
                crate::kind::Kind::display_label(&self.provider)
            )
    }
    pub fn first_prompt_title(&self, prompt: &str) -> Option<String> {
        if !self.has_default_title() {
            return None;
        }
        let mut text = prompt
            .split_whitespace()
            .enumerate()
            .flat_map(|(index, word)| (index > 0).then_some(' ').into_iter().chain(word.chars()));
        let mut title: String = text.by_ref().take(42).collect();
        if let Some(next) = text.next() {
            if let Some(space) = title.rfind(' ').filter(|_| next != ' ') {
                title.truncate(space);
            }
            title.push('…');
        }
        (!title.is_empty()).then_some(title)
    }
}

/// Keep user-written titles intact, including names that begin with the provider.
pub fn display_title<'a>(title: &'a str, provider: &str) -> &'a str {
    if title.starts_with("New ")
        && title == format!("New {} session", crate::kind::Kind::display_label(provider))
    {
        return "New session";
    }
    title
}
