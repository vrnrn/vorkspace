//! Source control for the Changes and History panes.
//! Synchronous: callers run these on a background executor.
mod checkout;
mod command;
mod review;
mod status;
use crate::shell_env::{self as shell, expand_home};
pub(crate) mod text;

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub use checkout::checkout_watch_paths;
use checkout::{read_worktree_file, read_worktree_file_at, FileContents};
#[cfg(test)]
use command::git_cmd_for_args_with_path;
use command::{git_checked, git_output, git_run, git_stdout};
pub(crate) use command::{git_cmd, git_output_capped};
pub use review::{
    diff_files, editor_baseline, file_diff, stage_contents, CommitReview, DiffSnapshot, FileDiff,
    LocalHead, WorktreeReview, MAX_TEXT_FILE_BYTES,
};
pub use status::{CheckoutStamp, FileDiffVersion};

/// The PATH a login terminal would have, for shells the app starts: a
/// Finder-launched app inherits launchd's bare PATH.
pub fn terminal_search_path() -> String {
    shell::gui_search_path()
}
/// Resolve a CLI using the login-shell PATH available to Finder-launched apps.
pub fn resolve_gui_binary(name: &str) -> Option<std::path::PathBuf> {
    shell::resolve_gui_binary(name)
}
pub use text::{commit_message_prompt, parse_commit_message};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub relative: String,
    pub status: String,
    pub additions: i64,
    pub deletions: i64,
    pub staged: bool,
    pub unstaged: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffIndex {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub files: Vec<ChangedFile>,
    pub additions: i64,
    pub deletions: i64,
    pub remote: Option<String>,
    pub upstream: Option<String>,
    pub default_branch: Option<String>,
    pub ahead: i64,
    pub behind: i64,
    pub head_pushed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRef {
    pub name: String,
    /// `"local"`, `"remote"`, or `"tag"`.
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryCommit {
    pub sha: String,
    pub short_sha: String,
    pub parents: Vec<String>,
    pub author: String,
    pub timestamp: i64,
    pub subject: String,
    pub refs: Vec<HistoryRef>,
    pub head: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub head: Option<String>,
    pub commits: Vec<HistoryCommit>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedContext {
    pub branch: Option<String>,
    pub summary: String,
    pub patch: String,
}

const HISTORY_DEFAULT: u32 = 200;
const HISTORY_MAX: u32 = 500;
const MAX_UNTRACKED_BYTES: u64 = 1024 * 1024;

/// Changed files under `cwd` (paths relative to it), with per-file line counts,
/// status, and branch/upstream synchronization metadata.
pub fn diff_index(cwd: &Path) -> Result<DiffIndex, String> {
    review::local_index(cwd, true)
}

/// Recent commits for the Graph view: HEAD, upstream, and the default branch.
/// Newest first, with parent SHAs for the graph.
pub fn history(cwd: &Path, limit: Option<u32>) -> Result<History, String> {
    history_for(&expand_home(cwd), limit)
}

/// Stage a changed file or folder (`git add`).
pub fn stage_file(cwd: &Path, relative: &str) -> Result<(), String> {
    let root = expand_home(cwd);
    let relative = resolve_repo_path(&root, relative)?;
    git_checked(&root, &["--literal-pathspecs", "add", "--", &relative])
}

/// Unstage a file or folder (`git restore --staged`).
pub fn unstage_file(cwd: &Path, relative: &str) -> Result<(), String> {
    let root = expand_home(cwd);
    let relative = resolve_repo_path(&root, relative)?;
    git_checked(
        &root,
        &[
            "--literal-pathspecs",
            "restore",
            "--staged",
            "--",
            &relative,
        ],
    )
}

/// Discard unstaged changes so the file matches the index (or delete if untracked).
pub fn discard_file(cwd: &Path, relative: &str) -> Result<(), String> {
    discard_file_for(&expand_home(cwd), relative)
}

/// Stage every changed file in the repo.
pub fn stage_all(cwd: &Path) -> Result<(), String> {
    git_checked(&expand_home(cwd), &["add", "-A", "--", "."])
}

/// Unstage every staged file.
pub fn unstage_all(cwd: &Path) -> Result<(), String> {
    git_checked(&expand_home(cwd), &["restore", "--staged", "--", "."])
}

/// Discard every unstaged change (restore tracked files; delete untracked).
pub fn discard_all(cwd: &Path) -> Result<(), String> {
    let root = expand_home(cwd);
    for file in review::local_index(&root, false)?.files {
        if file.unstaged {
            discard_file_for(&root, &file.relative)?;
        }
    }
    Ok(())
}

/// Create a commit from the current index, or rewrite HEAD with it when `amend` is set.
pub fn commit(cwd: &Path, message: &str, amend: bool) -> Result<(), String> {
    let extra: &[&str] = if amend { &["--amend"] } else { &[] };
    commit_args(&expand_home(cwd), message, extra)
}

/// Full message (subject and body) of the commit at HEAD.
pub fn head_message(cwd: &Path) -> Result<String, String> {
    git_stdout(&expand_home(cwd), &["log", "-1", "--pretty=%B"])
        .ok_or_else(|| "No commits yet".to_string())
}

/// Push the current branch to its upstream, or set upstream on first push.
pub fn push(cwd: &Path) -> Result<(), String> {
    push_for(&expand_home(cwd))
}

/// Fast-forward the current branch from its upstream.
pub fn pull(cwd: &Path) -> Result<(), String> {
    git_checked(&expand_home(cwd), &["pull", "--ff-only"])
}

/// Pull incoming commits, then push local commits.
pub fn sync(cwd: &Path) -> Result<(), String> {
    let root = expand_home(cwd);
    if git_stdout(&root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_some() {
        git_checked(&root, &["pull", "--no-edit", "--ff"]).map_err(with_signing_hint)?;
        return git_checked(&root, &["push"]);
    }
    push_for(&root)
}

/// Staged diff (or unstaged vs HEAD if nothing is staged) for commit text generation.
pub fn staged_context(cwd: &Path) -> Result<StagedContext, String> {
    let root = expand_home(cwd);
    let root = root.as_path();
    let mut summary = git_run(root, &["diff", "--cached", "--stat", "--", "."]).unwrap_or_default();
    let mut patch =
        git_run(root, &["diff", "--cached", "--no-ext-diff", "--", "."]).unwrap_or_default();

    if summary.trim().is_empty() && patch.trim().is_empty() {
        summary = git_run(root, &["diff", "HEAD", "--stat", "--", "."]).unwrap_or_default();
        patch = git_run(root, &["diff", "HEAD", "--no-ext-diff", "--", "."]).unwrap_or_default();
        if let Some(untracked) = git_run(root, &["ls-files", "--others", "--exclude-standard"]) {
            let names = untracked.trim();
            if !names.is_empty() {
                if !summary.trim().is_empty() {
                    summary.push('\n');
                }
                summary.push_str("Untracked files:\n");
                summary.push_str(names);
            }
        }
    }

    if summary.trim().is_empty() && patch.trim().is_empty() {
        return Err("No changes to summarize".into());
    }

    Ok(StagedContext {
        branch: git_branch(root),
        summary,
        patch,
    })
}

#[derive(Default)]
struct FileAcc {
    additions: i64,
    deletions: i64,
}

fn add_numstat_map(text: &str, files: &mut HashMap<String, FileAcc>) {
    // `git diff -z --numstat` ends each record with NUL. A rename is
    // `add <TAB> del <TAB> <NUL> old <NUL> new <NUL>`; every other record is
    // `add <TAB> del <TAB> path <NUL>`.
    let mut fields = text.split('\0');
    while let Some(record) = fields.next() {
        if record.is_empty() {
            continue;
        }
        let mut parts = record.splitn(3, '\t');
        let Some(add) = parts.next() else { continue };
        let Some(del) = parts.next() else { continue };
        let Some(path) = parts.next() else { continue };
        let path = if path.is_empty() {
            let _previous = fields.next();
            match fields.next() {
                Some(destination) if !destination.is_empty() => destination,
                _ => continue,
            }
        } else {
            path
        };
        if path.is_empty() {
            continue;
        }
        let entry = files.entry(path.to_owned()).or_default();
        if add != "-" && del != "-" {
            entry.additions += add.parse::<i64>().unwrap_or(0);
            entry.deletions += del.parse::<i64>().unwrap_or(0);
        }
    }
}

fn add_name_status(text: &str, statuses: &mut HashMap<String, &'static str>) {
    // `--no-renames -z` is `status <NUL> path <NUL>`, repeated.
    let mut fields = text.split('\0');
    while let Some(code) = fields.next() {
        if code.is_empty() {
            continue;
        }
        let Some(path) = fields.next() else {
            break;
        };
        let status = match code.as_bytes().first() {
            Some(b'A') => "added",
            Some(b'D') => "deleted",
            Some(b'M' | b'T') => "modified",
            _ => continue,
        };
        if !path.is_empty() {
            statuses.insert(path.to_owned(), status);
        }
    }
}

fn text_line_count(root: &Path, relative: &str) -> i64 {
    let Ok(Some(FileContents::Bytes(bytes))) =
        read_worktree_file_at(root, relative, MAX_UNTRACKED_BYTES)
    else {
        return 0;
    };
    if bytes.is_empty() || bytes.contains(&0) {
        return 0;
    }
    let mut lines = 1i64;
    for byte in &bytes {
        if *byte == b'\n' {
            lines += 1;
        }
    }
    if bytes.last() == Some(&b'\n') {
        lines -= 1;
    }
    lines
}

/// Tips for the Graph filter: current HEAD, its upstream, and the repo
/// default branch. Omits `refs/stash` and unmerged local branches.
fn history_tips(root: &Path) -> Vec<String> {
    let mut tips = vec!["HEAD".to_string()];
    if git_stdout(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_some() {
        tips.push("@{upstream}".to_string());
    }
    if let Some(remote) = git_remote_name(root) {
        if let Some(branch) = git_default_branch(root, Some(remote.as_str())) {
            let spec = format!("{remote}/{branch}");
            if git_ref_exists(root, &format!("refs/remotes/{spec}")) {
                tips.push(spec);
            }
        }
    }
    tips
}

fn history_for(root: &Path, limit: Option<u32>) -> Result<History, String> {
    if !git_is_work_tree(root) {
        return Ok(History::default());
    }
    let n = limit.unwrap_or(HISTORY_DEFAULT).clamp(1, HISTORY_MAX);
    let count = n.to_string();
    let head = git_stdout(root, &["rev-parse", "HEAD"]);
    let remotes = git_remote_names(root);
    let tips = history_tips(root);
    let mut args = vec![
        "log".to_string(),
        "--topo-order".to_string(),
        "--decorate=short".to_string(),
        "--max-count".to_string(),
        count,
        "--format=%H%x00%h%x00%P%x00%an%x00%at%x00%D%x00%s%x1e".to_string(),
    ];
    args.extend(tips);
    let args_ref: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(text) = git_run(root, &args_ref) else {
        return Ok(History {
            head,
            commits: Vec::new(),
        });
    };
    Ok(History {
        commits: parse_history_log(&text, head.as_deref(), &remotes),
        head,
    })
}

fn parse_history_log(text: &str, head: Option<&str>, remotes: &[String]) -> Vec<HistoryCommit> {
    let mut commits = Vec::new();
    for record in text.split('\u{1e}') {
        let record = record.trim();
        if record.is_empty() {
            continue;
        }
        let mut fields = record.split('\0');
        let Some(sha) = fields.next() else { continue };
        let Some(short_sha) = fields.next() else {
            continue;
        };
        let Some(parents) = fields.next() else {
            continue;
        };
        let Some(author) = fields.next() else {
            continue;
        };
        let Some(timestamp) = fields.next() else {
            continue;
        };
        let Some(decorations) = fields.next() else {
            continue;
        };
        let subject = fields.next().unwrap_or("");
        if sha.is_empty() {
            continue;
        }
        let (is_head, refs) = parse_decorations(decorations, head, sha, remotes);
        commits.push(HistoryCommit {
            sha: sha.to_string(),
            short_sha: if short_sha.is_empty() {
                sha.chars().take(7).collect()
            } else {
                short_sha.to_string()
            },
            parents: parents.split_whitespace().map(str::to_string).collect(),
            author: author.to_string(),
            timestamp: timestamp.parse().unwrap_or(0),
            subject: subject.to_string(),
            refs,
            head: is_head,
        });
    }
    commits
}

fn parse_decorations(
    raw: &str,
    head: Option<&str>,
    sha: &str,
    remotes: &[String],
) -> (bool, Vec<HistoryRef>) {
    let mut is_head = head == Some(sha);
    let mut refs = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(name) = part.strip_prefix("HEAD -> ") {
            is_head = true;
            if !name.is_empty() {
                refs.push(HistoryRef {
                    name: name.to_string(),
                    kind: "local".into(),
                });
            }
        } else if part == "HEAD" {
            is_head = true;
        } else if let Some(tag) = part.strip_prefix("tag: ") {
            if !tag.is_empty() {
                refs.push(HistoryRef {
                    name: tag.to_string(),
                    kind: "tag".into(),
                });
            }
        } else if part.ends_with("/HEAD") {
            continue;
        } else if remotes
            .iter()
            .any(|remote| part == remote || part.starts_with(&format!("{remote}/")))
        {
            refs.push(HistoryRef {
                name: part.to_string(),
                kind: "remote".into(),
            });
        } else {
            refs.push(HistoryRef {
                name: part.to_string(),
                kind: "local".into(),
            });
        }
    }
    (is_head, refs)
}

fn git_remote_names(root: &Path) -> Vec<String> {
    git_run(root, &["remote"])
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

fn discard_file_for(root: &Path, relative: &str) -> Result<(), String> {
    let relative = resolve_repo_path(root, relative)?;
    let listed = [
        "--literal-pathspecs",
        "ls-files",
        "--error-unmatch",
        "--",
        &relative,
    ];
    if git_checked(root, &listed).is_err() {
        return git_checked(
            root,
            &["--literal-pathspecs", "clean", "-fd", "--", &relative],
        );
    }
    git_checked(
        root,
        &[
            "--literal-pathspecs",
            "restore",
            "--worktree",
            "--",
            &relative,
        ],
    )
}

fn commit_args(root: &Path, message: &str, extra: &[&str]) -> Result<(), String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("Commit message cannot be empty".into());
    }
    let mut args = vec!["commit"];
    args.extend_from_slice(extra);
    args.extend(["--cleanup=strip", "-m", message]);
    git_checked(root, &args).map_err(with_signing_hint)
}

/// Explain why signing fails here when the same commit works in a terminal.
fn with_signing_hint(error: String) -> String {
    if !error.contains("failed to sign") && !error.contains("ssh-keygen") {
        return error;
    }
    format!(
        "{error}\n\nGit couldn't sign this commit. vorkspace runs git without a terminal, \
         so your signer needs a GUI passphrase prompt (e.g. pinentry-mac) or an unlocked agent."
    )
}

fn push_for(root: &Path) -> Result<(), String> {
    if git_stdout(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).is_some() {
        return git_checked(root, &["push"]);
    }
    let remote = git_remote_name(root).ok_or_else(|| "No git remote to push to".to_string())?;
    git_checked(root, &["push", "-u", &remote, "HEAD"])
}

fn resolve_repo_path(root: &Path, relative: &str) -> Result<String, String> {
    if relative.is_empty()
        || relative.starts_with('/')
        || relative
            .split('/')
            .any(|part| part.is_empty() || part == "..")
    {
        return Err("Invalid path".into());
    }
    let abs = root.join(relative);
    if !abs.starts_with(root) {
        return Err("Invalid path".into());
    }
    Ok(relative.to_owned())
}

fn git_branch(root: &Path) -> Option<String> {
    git_head_branch(root).or_else(|| git_stdout(root, &["rev-parse", "--short", "HEAD"]))
}

fn git_head_branch(root: &Path) -> Option<String> {
    git_stdout(root, &["symbolic-ref", "--short", "HEAD"]).filter(|branch| branch != "HEAD")
}

fn git_is_work_tree(root: &Path) -> bool {
    git_stdout(root, &["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true")
}

#[derive(Default)]
struct Sync {
    remote: Option<String>,
    upstream: Option<String>,
    default_branch: Option<String>,
    ahead: i64,
    behind: i64,
    head_pushed: bool,
}

fn sync_for(
    root: &Path,
    upstream: Option<String>,
    ahead_behind: Option<(i64, i64)>,
    has_head: bool,
) -> Sync {
    let remote = git_remote_name(root);
    let upstream = upstream.and_then(|name| {
        if ahead_behind.is_some() {
            Some(name)
        } else {
            git_stdout(root, &["rev-parse", "--abbrev-ref", "@{upstream}"])
        }
    });
    let default_branch = git_default_branch(root, remote.as_deref());
    let default_ref = match (&remote, &default_branch) {
        (Some(remote), Some(branch)) => Some(format!("{remote}/{branch}")),
        _ => None,
    };
    let (ahead, behind) = if upstream.is_some() {
        ahead_behind.unwrap_or_else(|| git_ahead_behind(root, "@{upstream}"))
    } else if let Some(base) = default_ref.as_deref() {
        git_ahead_behind(root, base)
    } else {
        (0, 0)
    };
    let head_pushed = has_head
        && git_stdout(
            root,
            &[
                "for-each-ref",
                "--count=1",
                "--contains",
                "HEAD",
                "refs/remotes",
            ],
        )
        .is_some();
    Sync {
        remote,
        upstream,
        default_branch,
        ahead,
        behind,
        head_pushed,
    }
}

fn git_remote_name(root: &Path) -> Option<String> {
    let remotes = git_stdout(root, &["remote"])?;
    let mut names = remotes
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let first = names.next()?.to_string();
    if first == "origin" || names.any(|name| name == "origin") {
        return Some("origin".into());
    }
    Some(first)
}

fn git_default_branch(root: &Path, remote: Option<&str>) -> Option<String> {
    if let Some(remote) = remote {
        if let Some(head) = git_stdout(
            root,
            &[
                "symbolic-ref",
                "--short",
                &format!("refs/remotes/{remote}/HEAD"),
            ],
        ) {
            if let Some((_, name)) = head.split_once('/') {
                return Some(name.to_string());
            }
            return Some(head);
        }
        for name in ["main", "master"] {
            if git_ref_exists(root, &format!("refs/remotes/{remote}/{name}")) {
                return Some(name.to_string());
            }
        }
    }
    for name in ["main", "master"] {
        if git_ref_exists(root, &format!("refs/heads/{name}")) {
            return Some(name.to_string());
        }
    }
    None
}

fn git_ref_exists(root: &Path, spec: &str) -> bool {
    git_output(root, &["show-ref", "--verify", "--quiet", spec]).is_some()
}

fn git_ahead_behind(root: &Path, base: &str) -> (i64, i64) {
    let spec = format!("{base}...HEAD");
    let Some(text) = git_stdout(root, &["rev-list", "--left-right", "--count", &spec]) else {
        return (0, 0);
    };
    let mut parts = text.split_whitespace();
    let behind = parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let ahead = parts
        .next()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    (ahead, behind)
}

#[cfg(test)]
mod tests;
