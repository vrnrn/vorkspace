//! App search: fuzzy titles and paths, literal message/content matches,
//! stable identities, and fixed per-scope ordering and limits.
mod conversation;
pub mod project;
use crate::{files::ProjectFile, session::Session};
pub(crate) use conversation::matches_message;
pub use conversation::{matching_rows, message_hit, messages, tool_excerpt};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Conversations,
    Files,
    Projects,
    FileContents,
}
impl Scope {
    pub const ALL: [(Self, &'static str); 5] = [
        (Self::All, "All"),
        (Self::Conversations, "Conversations"),
        (Self::Files, "Files"),
        (Self::Projects, "Folders"),
        (Self::FileContents, "File contents"),
    ];
    // Conversation, message, filename, file content and folder, in display order.
    fn limits(self) -> [usize; 5] {
        match self {
            Self::All => [8, 8, 10, 12, 6],
            Self::Conversations => [24, 24, 0, 0, 0],
            Self::Files => [0, 0, 40, 48, 0],
            Self::Projects => [0, 0, 0, 0, 24],
            Self::FileContents => [0, 0, 0, project::MAX_MATCHES, 0],
        }
    }

    pub fn sessions(self) -> bool {
        matches!(self, Self::All | Self::Conversations)
    }
    pub fn files(self) -> bool {
        matches!(self, Self::All | Self::Files)
    }
    pub fn file_contents(self) -> bool {
        self.files() || self == Self::FileContents
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Conversation(i64),
    Message {
        session: i64,
        row: usize,
    },
    File {
        path: String,
        location: Option<(u32, u32)>,
    },
    Project(String),
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub id: String,
    pub target: Target,
    pub title: String,
    pub meta: String,
    pub provider: String,
    pub highlights: Vec<Range<usize>>,
    pub score: i64,
    pub updated_at: u64,
}
impl Hit {
    fn group(&self) -> usize {
        match self.target {
            Target::Conversation(_) => 0,
            Target::Message { .. } => 1,
            Target::File { location: None, .. } => 2,
            Target::File {
                location: Some(_), ..
            } => 3,
            Target::Project(_) => 4,
        }
    }
}
/// Sources stay available as further results arrive. Only duplicate strings
/// for the small set of rows that survive ranking and the scope limits.
pub fn grouped<'a>(lists: impl IntoIterator<Item = &'a Hit>, scope: Scope) -> Vec<Hit> {
    let mut unique: HashMap<&str, &Hit> = HashMap::new();
    for hit in lists {
        unique
            .entry(&hit.id)
            .and_modify(|old| {
                if hit.score > old.score {
                    *old = hit;
                }
            })
            .or_insert(hit);
    }
    let mut groups: [Vec<&Hit>; 5] = Default::default();
    for hit in unique.into_values() {
        groups[hit.group()].push(hit);
    }
    let mut hits = Vec::new();
    for (ix, (mut group, limit)) in groups.into_iter().zip(scope.limits()).enumerate() {
        if limit == 0 {
            continue;
        }
        let order = |a: &&Hit, b: &&Hit| {
            if ix == 3 {
                a.id.cmp(&b.id)
            } else {
                b.score
                    .cmp(&a.score)
                    .then_with(|| b.updated_at.cmp(&a.updated_at))
                    .then_with(|| a.meta.cmp(&b.meta))
                    .then_with(|| a.id.cmp(&b.id))
            }
        };
        if group.len() > limit {
            group.select_nth_unstable_by(limit, order);
            group.truncate(limit);
        }
        group.sort_unstable_by(order);
        hits.extend(group.into_iter().cloned());
    }
    hits
}
pub(crate) fn recency(updated: u64) -> i64 {
    if updated == 0 {
        return 0;
    }
    let week = 7 * 24 * 60 * 60 * 1000;
    (24. * (1. - (crate::time::now_ms().saturating_sub(updated).min(week) as f64 / week as f64)))
        .round() as i64
}
pub fn project_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_owned()
}
fn pretty_path(path: &str) -> String {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .and_then(|home| {
            std::path::Path::new(path)
                .strip_prefix(home)
                .ok()
                .map(|relative| {
                    if relative.as_os_str().is_empty() {
                        "~".into()
                    } else {
                        format!("~/{}", relative.display())
                    }
                })
        })
        .unwrap_or_else(|| path.to_owned())
}
/// A query shares its folded tokens and candidate scratch space across a scan.
/// Highlight positions are UTF-8 byte ranges in the original candidate.
struct FuzzyQuery {
    tokens: Vec<Vec<char>>,
    characters: Vec<(usize, char, char)>,
    ranges: Vec<Range<usize>>,
}

impl FuzzyQuery {
    fn new(query: &str) -> Self {
        Self {
            tokens: query
                .split_whitespace()
                .map(|token| token.chars().flat_map(char::to_lowercase).collect())
                .collect(),
            characters: Vec::new(),
            ranges: Vec::new(),
        }
    }

    fn score(&mut self, text: &str, highlight: bool) -> Option<i64> {
        self.ranges.clear();
        if self.tokens.is_empty() {
            return Some(0);
        }
        self.characters.clear();
        self.characters.extend(
            text.char_indices()
                .flat_map(|(at, ch)| ch.to_lowercase().map(move |lower| (at, ch, lower))),
        );
        let chars = &self.characters;
        let mut score = 0;
        for needle in &self.tokens {
            let mut qi = 0;
            let mut consecutive = 0;
            for (ix, &(at, ch, lower)) in chars.iter().enumerate() {
                if lower != needle[qi] {
                    consecutive = 0;
                    continue;
                }
                consecutive += 1;
                score += 1 + consecutive * 4;
                if ix == 0 || "/\\-_. ".contains(chars[ix - 1].1) {
                    score += 14;
                } else if ch.is_ascii_uppercase() && !chars[ix - 1].1.is_ascii_uppercase() {
                    score += 10;
                }
                if highlight {
                    self.ranges.push(at..at + ch.len_utf8());
                }
                qi += 1;
                if qi == needle.len() {
                    break;
                }
            }
            if qi != needle.len() {
                return None;
            }
            score -= chars.len() as i64 - needle.len() as i64;
        }
        Some(score)
    }

    fn find(&mut self, text: &str) -> Option<(i64, Vec<Range<usize>>)> {
        let score = self.score(text, true)?;
        self.ranges.sort_unstable_by_key(|r| r.start);
        self.ranges.dedup();
        Some((score, self.ranges.clone()))
    }
}

#[cfg(test)]
fn fuzzy(query: &str, text: &str) -> Option<(i64, Vec<Range<usize>>)> {
    FuzzyQuery::new(query).find(text)
}
/// What an empty query offers: the latest started conversations, the files
/// opened most recently, and the open projects, grouped like results so the
/// same keyboard navigation opens them.
pub fn recents(
    rows: &[Session],
    files: &[ProjectFile],
    recent: &[String],
    projects: &[String],
    scope: Scope,
) -> Vec<Hit> {
    let [sessions, _, filenames, _, folders] = scope.limits();
    let mut hits = Vec::new();
    if sessions > 0 {
        let mut started: Vec<_> = rows.iter().filter(|s| s.has_messages).collect();
        if started.len() > sessions {
            // Keep timestamp ties for the same deterministic ordering as a query.
            let cutoff = started
                .select_nth_unstable_by_key(sessions - 1, |s| std::cmp::Reverse(s.updated_at))
                .1
                .updated_at;
            started.retain(|s| s.updated_at >= cutoff);
        }
        hits.extend(started.into_iter().map(|s| Hit {
            id: format!("conversation:{}", s.id),
            target: Target::Conversation(s.id),
            title: crate::session::display_title(&s.title, &s.provider).into(),
            meta: project_name(&s.cwd),
            provider: s.provider.clone(),
            highlights: vec![],
            score: 0,
            updated_at: s.updated_at,
        }));
    }
    if filenames > 0 && !recent.is_empty() {
        // Check the bounded set of recent paths in a single directory pass.
        let mut paths: HashMap<_, _> = recent
            .iter()
            .enumerate()
            .rev()
            .map(|(ix, path)| (path.as_str(), ix))
            .collect();
        for file in files {
            let Some(ix) = paths.remove(file.path.as_str()) else {
                continue;
            };
            hits.push(Hit {
                id: format!("file:{}", file.path),
                target: Target::File {
                    path: file.path.clone(),
                    location: None,
                },
                title: file.name.clone(),
                meta: file.relative.clone(),
                provider: String::new(),
                highlights: vec![],
                score: -(ix as i64),
                updated_at: 0,
            });
            if paths.is_empty() {
                break;
            }
        }
    }
    if folders > 0 {
        hits.extend(projects.iter().map(|path| Hit {
            id: format!("project:{path}"),
            target: Target::Project(path.clone()),
            title: project_name(path),
            meta: pretty_path(path),
            provider: String::new(),
            highlights: vec![],
            score: 0,
            updated_at: 0,
        }));
    }
    grouped(&hits, scope)
}
pub fn titles(rows: &[Session], query: &str) -> Vec<Hit> {
    if query.trim().is_empty() {
        return vec![];
    }
    let mut query = FuzzyQuery::new(query);
    rows.iter()
        .filter_map(|s| {
            let title = crate::session::display_title(&s.title, &s.provider);
            let (score, highlights) = query.find(title)?;
            Some(Hit {
                id: format!("conversation:{}", s.id),
                target: Target::Conversation(s.id),
                title: title.into(),
                meta: project_name(&s.cwd),
                provider: s.provider.clone(),
                highlights,
                score: score + recency(s.updated_at),
                updated_at: s.updated_at,
            })
        })
        .collect()
}
pub fn projects(paths: &[String], query: &str) -> Vec<Hit> {
    let mut query = FuzzyQuery::new(query);
    paths
        .iter()
        .filter_map(|path| {
            let title = project_name(path);
            let (score, highlights) = if let Some((s, h)) = query.find(&title) {
                (s + 80, h)
            } else {
                (query.score(path, false)?, vec![])
            };
            Some(Hit {
                id: format!("project:{path}"),
                target: Target::Project(path.clone()),
                title,
                meta: pretty_path(path),
                provider: String::new(),
                highlights,
                score,
                updated_at: 0,
            })
        })
        .collect()
}
pub fn filenames(files: &[ProjectFile], query: &str, recent: &[String]) -> Vec<Hit> {
    struct Candidate<'a> {
        file: &'a ProjectFile,
        score: i64,
        ordinal: usize,
        highlight_name: bool,
    }

    let mut query = FuzzyQuery::new(query);
    let recent: HashMap<_, _> = recent
        .iter()
        .take(30)
        .enumerate()
        .rev()
        .map(|(ix, path)| (path.as_str(), (30 - ix) as i64 * 8))
        .collect();
    let mut hits: Vec<_> = files
        .iter()
        .enumerate()
        .filter_map(|(ordinal, file)| {
            let (score, highlight_name) = if let Some(score) = query.score(&file.name, false) {
                (score + 400, true)
            } else {
                (query.score(&file.relative, false)?, false)
            };
            let score = score + recent.get(file.path.as_str()).copied().unwrap_or(0);
            Some(Candidate {
                file,
                score,
                ordinal,
                highlight_name,
            })
        })
        .collect();
    let order = |a: &Candidate<'_>, b: &Candidate<'_>| {
        b.score
            .cmp(&a.score)
            .then(a.file.relative.len().cmp(&b.file.relative.len()))
            .then(a.file.relative.cmp(&b.file.relative))
            .then(a.ordinal.cmp(&b.ordinal))
    };
    if hits.len() > 40 {
        hits.select_nth_unstable_by(40, order);
        hits.truncate(40);
    }
    hits.sort_unstable_by(order);
    hits.into_iter()
        .map(
            |Candidate {
                 score,
                 file,
                 highlight_name,
                 ..
             }| {
                let highlights = if highlight_name {
                    query
                        .find(&file.name)
                        .map_or_else(Vec::new, |(_, ranges)| ranges)
                } else {
                    Vec::new()
                };
                Hit {
                    id: format!("file:{}", file.path),
                    target: Target::File {
                        path: file.path.clone(),
                        location: None,
                    },
                    title: file.name.clone(),
                    meta: file.relative.clone(),
                    provider: String::new(),
                    highlights,
                    score,
                    updated_at: 0,
                }
            },
        )
        .collect()
}
/// Checklist rows are stored as Markdown but displayed and copied as symbols.
/// Match either at the start of a query. A symbol should not hit an array
/// subscript like index[x], only a marker at the start of a list item.
pub fn message_pattern(query: &str) -> Option<regex::Regex> {
    let (prefix, rest) = if let Some(rest) = query.strip_prefix('☑') {
        (r"(?m:☑|^[ \t]*(?:[-*+]|[0-9]+[.)])[ \t]+\[x\])", rest)
    } else if let Some(rest) = query.strip_prefix('☐') {
        (r"(?m:☐|^[ \t]*(?:[-*+]|[0-9]+[.)])[ \t]+\[ \])", rest)
    } else if let Some(rest) = query
        .strip_prefix("[x]")
        .or_else(|| query.strip_prefix("[X]"))
    {
        (r"(?:☑|\[x\])", rest)
    } else if let Some(rest) = query.strip_prefix("[ ]") {
        (r"(?:☐|\[ \])", rest)
    } else {
        return literal(query);
    };
    compile(&format!("{prefix}{}", regex::escape(rest)))
}

pub fn literal(query: &str) -> Option<regex::Regex> {
    if query.is_empty() {
        return None;
    }
    compile(&regex::escape(query))
}

fn compile(expression: &str) -> Option<regex::Regex> {
    regex::RegexBuilder::new(expression)
        .case_insensitive(true)
        .build()
        .ok()
}

pub fn content(matches: Vec<project::SearchMatch>) -> Vec<Hit> {
    matches
        .into_iter()
        .map(|m| Hit {
            id: format!("content:{}:{:010}:{:010}", m.path, m.line, m.column),
            target: Target::File {
                path: m.path,
                location: Some((m.line, m.column)),
            },
            title: m.preview,
            meta: format!("{}:{}", m.relative, m.line),
            provider: String::new(),
            highlights: m.highlight.into_iter().collect(),
            score: 0,
            updated_at: 0,
        })
        .collect()
}

#[cfg(test)]
mod tests;
