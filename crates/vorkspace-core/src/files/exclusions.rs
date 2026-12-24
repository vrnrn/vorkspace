use std::{io::Read, os::unix::fs::OpenOptionsExt, path::Path};

pub const RULE_FILES: [&str; 2] = [".gitignore", ".ignore"];

/// Read only exclusion rules in the selected folder tree. Never follow an
/// ignore-file symlink, block on a pipe or read global user configuration.
#[derive(Default)]
pub(super) struct IgnoreRules(Vec<ignore::gitignore::Gitignore>);

impl IgnoreRules {
    pub(super) fn depth(&self) -> usize {
        self.0.len()
    }
    pub(super) fn truncate(&mut self, depth: usize) {
        self.0.truncate(depth)
    }
    pub(super) fn load(&mut self, dir: &Path) {
        const LIMIT: u64 = 128 * 1024;
        for name in RULE_FILES {
            let path = dir.join(name);
            let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };
            if !file
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
            {
                continue;
            }
            let mut text = String::new();
            if file.take(LIMIT + 1).read_to_string(&mut text).is_err() || text.len() as u64 > LIMIT
            {
                continue;
            }
            let mut rules = ignore::gitignore::GitignoreBuilder::new(dir);
            for line in text.lines() {
                let _ = rules.add_line(None, line);
            }
            if let Ok(matcher) = rules.build() {
                self.0.push(matcher)
            }
        }
    }
    pub(super) fn matches(&self, path: &Path, dir: bool) -> bool {
        self.0
            .iter()
            .rev()
            .map(|rules| rules.matched(path, dir))
            .find(|m| !m.is_none())
            .is_some_and(|m| m.is_ignore())
    }
}
