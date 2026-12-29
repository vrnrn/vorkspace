//! The path of a successful mutation must come from the tool's arguments.
//! A title, tool result or command that merely reads the file isn't evidence.
use super::FileChange;
use crate::tool::{command_script, ToolCall, ToolState};
use serde_json::Value;
use std::path::Path;

impl FileChange {
    pub fn write_start(&self, tool: &ToolCall, cwd: &Path, start: Option<u64>) -> Option<u64> {
        if tool.state != ToolState::Completed {
            return None;
        }
        let admitted = self.in_flight.as_ref()?.observed_at;
        let input: Value = serde_json::from_str(&tool.input).ok()?;
        let dir = input["cwd"].as_str().map(Path::new).unwrap_or(cwd);
        let file = Path::new(&self.project).join(&self.path);
        match tool.name.to_ascii_lowercase().as_str() {
            "edit" | "multiedit" | "write" | "filechange" | "write_file" | "edit_file" => {
                // A structured edit can arrive as a single completed item.
                [&input["file_path"], &input["path"], &input["filePath"]]
                    .into_iter()
                    .chain(input["paths"].as_array().into_iter().flatten())
                    .filter_map(Value::as_str)
                    .any(|p| dir.join(p) == file)
                    .then_some(start.unwrap_or(admitted))
            }
            "commandexecution" | "bash" | "shell" | "execute" | "exec_command" => {
                let start = start?;
                if !shell_writes(&command_script(&input)?, dir, &file) {
                    return None;
                }
                // A fast Codex command can report zero duration with both
                // notifications a few milliseconds after its write. Allow
                // one frame of skew, never the rest of the Habit run.
                Some(if input["durationMs"].as_u64() == Some(0) {
                    start.saturating_sub(16).max(admitted)
                } else {
                    start
                })
            }
            _ => None,
        }
    }
}

/// Recognize literal destinations only. Don't treat an arbitrary script that
/// mentions the path as a write, or evaluate a shell expression to find out.
fn shell_writes(script: &str, cwd: &Path, file: &Path) -> bool {
    // A heredoc's opening line may redirect output, but its body is
    // literal input. Don't interpret later lines as shell commands.
    let script = script
        .split_once("<<")
        .and_then(|(_, header)| header.split_once('\n'))
        .and_then(|(_, body)| script.strip_suffix(body))
        .unwrap_or(script);
    // A later command can succeed even if an earlier && chain skipped
    // its write. Conservatively treat possible separators as a break.
    let last_break = script.trim_end().rfind([';', '\n', '|']);
    let mut dir = cwd.to_owned();
    let mut quote = None;
    let mut escaped = false;
    let mut comment = false;
    let mut redirected = false;
    let mut start = 0;
    // shlex preserves quoted filenames but doesn't separate shell operators.
    // Split only unquoted operators, so echoing ">> file" isn't an edit.
    for (at, c) in script.char_indices().chain([(script.len(), '\n')]) {
        if comment {
            if c != '\n' {
                continue;
            }
            comment = false;
        } else if std::mem::take(&mut escaped) {
            continue;
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        } else if quote == Some(c) {
            quote = None;
            continue;
        } else if quote.is_some() {
            continue;
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
            continue;
        } else if c == '#' && (start == at || script[..at].ends_with(char::is_whitespace)) {
            comment = true;
            continue;
        } else if c == '|' && script[at..].starts_with("||") {
            // A successful command cannot prove its fallback ran.
            return false;
        } else if !matches!(c, ';' | '\n' | '&' | '|' | '>') {
            continue;
        }
        let Some(words) = shlex::split(&script[start..at]) else {
            return false;
        };
        start = at + 1;
        let output = std::mem::replace(&mut redirected, c == '>');
        let Some((bin, args)) = words.split_first() else {
            continue;
        };
        let target = |s: &str| dir.join(s) == file;
        if output && target(bin) {
            return true;
        }
        if c == '&' && script[at..].starts_with("&&") && last_break.is_some_and(|end| end > at) {
            return false;
        }
        if output {
            continue;
        }
        let dest = args.last().is_some_and(|p| target(p));
        let in_place = args
            .iter()
            .any(|s| s.starts_with("-i") || s.starts_with("-pi"));
        match bin.rsplit('/').next().unwrap_or(bin) {
            "if" | "case" | "while" | "for" | "until" => return false,
            "cd" if args.len() == 1 => dir.push(&args[0]),
            "cd" => return false,
            "mv" | "cp" | "install" if dest => return true,
            "tee" if args.iter().any(|p| target(p)) => return true,
            "sed" | "perl" if in_place && dest => return true,
            _ => {}
        }
    }
    false
}
