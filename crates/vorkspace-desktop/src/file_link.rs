//! File links in text and the action that opens them. Transcripts and Markdown
//! produce these, and the file viewer consumes them.
use std::{path::Path, sync::Arc};
use vorkspace_core::files::document;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Session(i64),
    Bot(String),
    Document,
}

/// Shared by links in one transcript. Resolve on activation so a repaint
/// never needs to clone the Markdown runs or touch the filesystem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub owner: Owner,
    pub base: String,
    pub projects: Vec<String>,
}
impl Source {
    pub fn new(owner: Owner, base: String) -> Arc<Self> {
        Arc::new(Self {
            owner,
            base,
            projects: Vec::new(),
        })
    }
    pub fn bot(bot: &vorkspace_core::bot::Bot, base: String) -> Arc<Self> {
        Arc::new(Self {
            owner: Owner::Bot(bot.id.clone()),
            base,
            projects: bot.projects.clone(),
        })
    }
}
pub(crate) type Origin = Option<Arc<Source>>;

vorkui::action_type!(file_editor, OpenPath);
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OpenPath {
    Link(String, Origin),
    Resolved {
        path: String,
        location: Option<(usize, usize)>,
        source: Origin,
    },
}

pub(crate) fn containing_project<'a>(path: &str, projects: &'a [String]) -> Option<&'a str> {
    projects
        .iter()
        .filter(|root| Path::new(path).starts_with(root))
        .max_by_key(|root| root.len())
        .map(String::as_str)
}

/// A provider may specify the line separately or in the link itself.
pub(crate) fn with_line(raw: &str, line: Option<u64>) -> String {
    if let Some(line) = line
        && file_location(raw, "").1.is_none()
    {
        return format!("{raw}:{line}");
    }
    raw.to_owned()
}

/// File links may include a one-based line and column (`:12:4` or `#L12`).
pub(crate) fn file_location(raw: &str, cwd: &str) -> (String, Option<(usize, usize)>) {
    resolve(raw, cwd, &[], |p| p.exists())
}

pub(crate) fn resolve(
    raw: &str,
    cwd: &str,
    folders: &[String],
    exists: impl Fn(&Path) -> bool,
) -> (String, Option<(usize, usize)>) {
    let mut path = raw.strip_prefix("file://").unwrap_or(raw).to_owned();
    let mut location = None;
    if let Some((file, line)) = path.rsplit_once("#L")
        && let Ok(line) = line.split('-').next().unwrap_or("").parse::<usize>()
    {
        location = Some((line.max(1), 1));
        path = file.into();
    } else if let Some((prefix, number)) = path.rsplit_once(':')
        // A range such as `:12-20` opens at its first line.
        && let Ok(last) = number.split('-').next().unwrap_or("").parse::<usize>()
    {
        if let Some((file, line)) = prefix.rsplit_once(':')
            && let Ok(line) = line.parse::<usize>()
        {
            location = Some((line.max(1), last.max(1)));
            path = file.into();
        } else {
            location = Some((last.max(1), 1));
            path = prefix.into();
        }
    }
    if raw.starts_with("file://") || raw.contains('%') {
        let bytes = path.as_bytes();
        let mut decoded = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            if bytes[at] == b'%'
                && at + 2 < bytes.len()
                && let Ok(hex) = std::str::from_utf8(&bytes[at + 1..at + 3])
                && let Ok(byte) = u8::from_str_radix(hex, 16)
            {
                decoded.push(byte);
                at += 3;
            } else {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
        path = String::from_utf8_lossy(&decoded).into_owned();
    }
    let relative = Path::new(&path);
    let file = document::resolve_path(relative, Path::new(cwd));
    // Only genuinely relative links can refer to a different assigned folder.
    // Preserve explicit absolute, home-relative and parent-relative targets.
    if !folders.is_empty()
        && !raw.starts_with("file://")
        && !relative.starts_with("~")
        && !relative.as_os_str().is_empty()
        && relative.components().all(|part| {
            matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
        && !exists(&file)
    {
        for root in folders {
            let root = Path::new(root);
            let candidate = root.join(relative);
            if candidate != file && exists(&candidate) {
                return (candidate.to_string_lossy().into_owned(), location);
            }
            // A message may name a project as part of the path.
            if root.file_name() == relative.iter().next()
                && let Some(parent) = root.parent()
            {
                let candidate = parent.join(relative);
                if exists(&candidate) {
                    return (candidate.to_string_lossy().into_owned(), location);
                }
            }
        }
    }
    (file.to_string_lossy().into_owned(), location)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_links_resolve_relative_paths_and_line_locations() {
        assert_eq!(
            file_location("src/../main.rs:12:4", "/project"),
            ("/project/main.rs".into(), Some((12, 4)))
        );
        assert_eq!(
            file_location("file:///project/my%20file.rs#L3", "/elsewhere"),
            ("/project/my file.rs".into(), Some((3, 1)))
        );
        assert_eq!(
            file_location("./README.md", "/project"),
            ("/project/README.md".into(), None)
        );
        assert_eq!(
            file_location("/tmp/a.rs:0", "/project"),
            ("/tmp/a.rs".into(), Some((1, 1)))
        );
        assert_eq!(
            file_location("src/a.rs:12-20", "/project"),
            ("/project/src/a.rs".into(), Some((12, 1)))
        );
    }

    #[test]
    fn a_missing_link_is_found_under_the_writers_other_folders() {
        let folders = [
            "/home/bots/atlas".to_owned(),
            "/work/app".to_owned(),
            "/work/site".to_owned(),
        ];
        let on_disk = [
            "/home/bots/atlas/MEMORY.md",
            "/work/app/src/main.rs",
            "/work/site/src/main.rs",
            "/work/site/index.html",
        ];

        let find = |path: &str| {
            resolve(path, &folders[0], &folders[1..], |candidate| {
                on_disk.contains(&candidate.to_str().unwrap())
            })
        };
        assert_eq!(find("MEMORY.md").0, "/home/bots/atlas/MEMORY.md");
        assert_eq!(
            find("index.html:9:4"),
            ("/work/site/index.html".into(), Some((9, 4)))
        );
        assert_eq!(find("src/main.rs").0, "/work/app/src/main.rs");
        assert_eq!(find("site/index.html").0, "/work/site/index.html");
        assert_eq!(find("absent.rs").0, "/home/bots/atlas/absent.rs");
        for explicit in [
            "/home/bots/atlas/index.html",
            "/work/app/index.html",
            "/elsewhere/index.html",
        ] {
            assert_eq!(find(explicit).0, explicit);
        }
        assert_eq!(
            find("file:///work/app/index.html#L3").0,
            "/work/app/index.html"
        );
        let isolated = resolve("index.html", &folders[0], &folders[1..2], |p| {
            on_disk.contains(&p.to_str().unwrap())
        });
        assert_eq!(isolated.0, "/home/bots/atlas/index.html");
    }
}
