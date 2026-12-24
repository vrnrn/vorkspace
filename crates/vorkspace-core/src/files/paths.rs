//! Display-path helpers for the explorer and file trees. Paths use `/`;
//! Windows drive and UNC paths compare without case.

fn is_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn starts_with_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn windows_path(path: &str) -> bool {
    (starts_with_drive(path) && matches!(path.as_bytes().get(2), Some(b'\\' | b'/')))
        || path.starts_with("\\\\")
        || path.starts_with("//")
}

fn slash(path: &str) -> String {
    if windows_path(path) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

fn trim_slash(path: &str) -> String {
    let path = slash(path);
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".into()
    } else {
        trimmed.into()
    }
}

/// Stable comparison key for Windows paths without changing their display case.
pub fn path_key(path: &str) -> String {
    let normalized = trim_slash(path);
    let drive =
        starts_with_drive(&normalized) && matches!(normalized.as_bytes().get(2), None | Some(b'/'));
    if drive || normalized.starts_with("//") {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

/// Text after the first `chars` characters.
fn skip_chars(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or("", |(index, _)| &text[index..])
}

pub fn parent_path(path: &str) -> String {
    let trimmed = trim_slash(path);
    if let Some(rest) = trimmed.strip_prefix("//") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 && parts.iter().all(|part| !part.is_empty()) {
            return trimmed;
        }
    }
    if is_drive(&trimmed) {
        return format!("{trimmed}/");
    }
    let Some(i) = trimmed.rfind('/').filter(|i| *i > 0) else {
        return "/".into();
    };
    let parent = &trimmed[..i];
    if is_drive(parent) {
        return format!("{parent}/");
    }
    parent.to_string()
}

/// Whether a path identifies the root itself or one of its descendants.
pub fn is_equal_or_inside(path: &str, root: &str) -> bool {
    if path.is_empty() || root.is_empty() {
        return path == root;
    }
    let key = path_key(path);
    let base_key = path_key(root);
    key.strip_prefix(&base_key)
        .is_some_and(|rest| rest.is_empty() || base_key.ends_with('/') || rest.starts_with('/'))
}

pub fn join_path(parent: &str, relative: &str) -> String {
    let mut out = trim_slash(parent);
    let windows = windows_path(parent);
    let parts = relative
        .split(|ch| ch == '/' || (windows && ch == '\\'))
        .filter(|part| !part.is_empty() && *part != ".");
    for part in parts {
        if part == ".." {
            out = parent_path(&out);
            continue;
        }
        out = if out == "/" {
            format!("/{part}")
        } else {
            format!("{out}/{part}")
        };
    }
    out
}

/// Path relative to `cwd` when it lives under the project, otherwise unchanged.
pub fn display_path(path: &str, cwd: Option<&str>) -> String {
    let normalized = trim_slash(path);
    if let Some(base) = cwd.map(trim_slash).filter(|base| base != "~") {
        let key = path_key(&normalized);
        let base_key = path_key(&base);
        if key == base_key {
            return normalized
                .split('/')
                .rfind(|part| !part.is_empty())
                .map_or_else(|| normalized.clone(), str::to_string);
        }
        if key.starts_with(&format!("{base_key}/")) {
            return skip_chars(&normalized, base.chars().count() + 1).to_string();
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_backslashes_in_absolute_unix_filenames() {
        assert_eq!(slash("/tmp/a\\b.txt"), "/tmp/a\\b.txt");
        assert_eq!(join_path("/tmp", "a\\b.txt"), "/tmp/a\\b.txt");
        assert_eq!(parent_path("/tmp/a\\b.txt"), "/tmp");
    }

    #[test]
    fn normalizes_windows_separators() {
        assert_eq!(slash("C:\\Users\\me\\code"), "C:/Users/me/code");
    }

    #[test]
    fn preserves_windows_filesystem_roots() {
        assert_eq!(parent_path("//server/share"), "//server/share");
    }

    #[test]
    fn walks_windows_drive_paths() {
        assert_eq!(parent_path("C:/Users/me/code"), "C:/Users/me");
        assert_eq!(parent_path("C:/Users"), "C:/");
        assert_eq!(parent_path("C:/"), "C:/");
        assert_eq!(join_path("C:/Users/me", "code/app"), "C:/Users/me/code/app");
        assert_eq!(join_path("C:/Users/me/code", ".."), "C:/Users/me");
        assert_eq!(join_path("C:/", "Users"), "C:/Users");
    }

    #[test]
    fn walks_unix_paths() {
        assert_eq!(parent_path("/a/b/"), "/a");
        assert_eq!(parent_path("/a"), "/");
        assert_eq!(parent_path("/"), "/");
        assert_eq!(join_path("/", "a/./b"), "/a/b");
        assert_eq!(join_path("/a/b", "../c"), "/a/c");
    }

    #[test]
    fn filesystem_roots_match_only_their_own_absolute_descendants() {
        assert!(is_equal_or_inside("/a/b", "/"));
        assert!(!is_equal_or_inside("a/b", "/"));
        assert!(!is_equal_or_inside("/a/b", ""));
        assert!(!is_equal_or_inside("/alpha", "/a"));
    }

    #[test]
    fn treats_backslash_and_slash_as_the_same_path() {
        assert!(is_equal_or_inside(
            "C:\\Users\\me\\app\\src",
            "C:/Users/me/app"
        ));
        assert!(is_equal_or_inside("C:/Users/me", "C:/"));
        assert_eq!(
            display_path("C:\\Users\\me\\app\\src\\a.ts", Some("C:/Users/me/app")),
            "src/a.ts"
        );
    }

    #[test]
    fn compares_windows_paths_without_case() {
        assert!(is_equal_or_inside("c:/USERS/me/App/src", "C:/Users/ME/app"));
        assert_eq!(
            display_path("c:/USERS/me/App/src/a.ts", Some("C:/Users/ME/app")),
            "src/a.ts"
        );
    }

    #[test]
    fn displays_unix_paths_relative_to_the_project() {
        assert_eq!(display_path("/repo/src/a.ts", Some("/repo")), "src/a.ts");
        assert_eq!(display_path("/repo/", Some("/repo")), "repo");
        assert_eq!(display_path("/other/a.ts", Some("/repo")), "/other/a.ts");
        assert_eq!(display_path("/repo/a.ts", Some("~")), "/repo/a.ts");
        assert_eq!(display_path("/repo/a.ts", None), "/repo/a.ts");
    }
}
