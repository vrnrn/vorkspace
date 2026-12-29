//! What a tool did, beyond its one-line caption: the edit, the new file or the
//! command and its output. Providers reduce their own shapes to one patch form.
use super::{ToolCall, ToolPresentation, OUTPUT_OMISSION};
use serde_json::{json, Value};

/// A transcript keeps changes, never a copy of every edited file.
const PATCH_LIMIT: usize = 64 * 1024;
const PATCH_GAP: &str = "@@ @@";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Added,
    Removed,
    /// Unchanged lines were left out here.
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// In the new file, or in the old one for a removed line.
    pub number: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
    /// A new file reads as its content, not as a wall of additions.
    pub created: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandRun {
    pub command: String,
    pub output: String,
    pub truncated: bool,
    pub exit: Option<i64>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolDetail {
    Changes(Vec<FileChange>),
    Command(CommandRun),
    /// Any other tool: its arguments and what came back.
    Call {
        input: String,
        output: String,
    },
}

/// All files in one tool call share a preview budget. Stop the producer on
/// overflow, before it builds a second copy of a large file or a whole patch.
#[derive(Default)]
pub(crate) struct FilePatches {
    files: Vec<Value>,
    used: usize,
}

impl FilePatches {
    pub(crate) fn add(
        &mut self,
        path: &str,
        created: bool,
        render: impl FnOnce(&mut dyn std::fmt::Write) -> std::fmt::Result,
    ) {
        let room = PATCH_LIMIT.saturating_sub(self.used);
        let mut patch = PatchBuffer {
            text: String::new(),
            room,
        };
        // The budget limits preview text, never the list of affected files.
        if room == 0 || render(&mut patch).is_err() {
            let end = patch.text.rfind('\n').map_or(0, |at| at + 1);
            patch.text.truncate(end);
            patch.text.push_str(PATCH_GAP);
            self.used = PATCH_LIMIT;
        } else {
            self.used += patch.text.len();
        }
        self.files
            .push(json!({"path": path, "patch": patch.text, "created": created}));
    }

    pub(crate) fn finish(self) -> Option<Value> {
        (!self.files.is_empty()).then(|| json!({"files": self.files}))
    }
}

struct PatchBuffer {
    text: String,
    room: usize,
}

impl std::fmt::Write for PatchBuffer {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        if text.len() > self.room {
            self.text
                .push_str(&text[..text.floor_char_boundary(self.room)]);
            return Err(std::fmt::Error);
        }
        self.text.push_str(text);
        self.room -= text.len();
        Ok(())
    }
}

/// Arguments as `name: value` lines, with text left as it was written.
fn arguments(input: &Value) -> String {
    let plain = |value: &Value| match value {
        Value::String(text) => text.trim_end().to_owned(),
        value => serde_json::to_string_pretty(value).unwrap_or_default(),
    };
    match input {
        Value::Null => String::new(),
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| format!("{name}: {}", plain(value)))
            .collect::<Vec<_>>()
            .join("\n"),
        value => plain(value),
    }
}

fn hunk_start(header: &str) -> Option<(u32, u32)> {
    let mut ranges = header.strip_prefix("@@ ")?.split(' ');
    let mut start = |sign| {
        ranges
            .next()?
            .strip_prefix(sign)?
            .split(',')
            .next()?
            .parse()
            .ok()
    };
    Some((start('-')?, start('+')?))
}

fn parse_patch(path: &str, patch: &str, created: bool) -> FileChange {
    let mut change = FileChange {
        path: path.into(),
        lines: Vec::new(),
        added: 0,
        removed: 0,
        created,
    };
    let mut numbers = None;
    for line in patch.lines() {
        if line.starts_with("@@") {
            numbers = hunk_start(line);
            // The omission marker can be the whole preview.
            if line == PATCH_GAP
                || !change.lines.is_empty()
                || numbers.is_some_and(|(_, new)| new > 1)
            {
                change.push(LineKind::Gap, None, "");
            }
            continue;
        }
        // Inside a hunk, "+++ " can be an added line whose content starts with "++ ".
        if line.starts_with('\\')
            || (numbers.is_none() && (line.starts_with("--- ") || line.starts_with("+++ ")))
        {
            continue;
        }
        let (kind, text) = match line.split_at_checked(1) {
            Some(("+", text)) => (LineKind::Added, text),
            Some(("-", text)) => (LineKind::Removed, text),
            Some((" ", text)) => (LineKind::Same, text),
            _ => (LineKind::Same, line),
        };
        let number = numbers.as_mut().map(|(old, new)| {
            let number = if kind == LineKind::Removed {
                *old
            } else {
                *new
            };
            *old = old.saturating_add(u32::from(kind != LineKind::Added));
            *new = new.saturating_add(u32::from(kind != LineKind::Removed));
            number
        });
        change.push(kind, number, text);
    }
    change
}

impl FileChange {
    fn push(&mut self, kind: LineKind, number: Option<u32>, text: &str) {
        self.added += usize::from(kind == LineKind::Added);
        self.removed += usize::from(kind == LineKind::Removed);
        self.lines.push(DiffLine {
            kind,
            number,
            text: text.into(),
        });
    }

    fn created(path: &str, content: &str) -> Self {
        let mut change = Self {
            path: path.into(),
            lines: Vec::new(),
            added: 0,
            removed: 0,
            created: true,
        };
        let end = content.floor_char_boundary(PATCH_LIMIT);
        for (index, line) in content[..end].lines().enumerate() {
            change.push(LineKind::Added, u32::try_from(index + 1).ok(), line);
        }
        if end < content.len() {
            change.push(LineKind::Gap, None, "");
        }
        change
    }

    /// Before the provider reports a patch, the arguments still show the edit.
    fn replaced(path: &str, edits: &[(&str, &str)]) -> Self {
        let mut change = Self {
            path: path.into(),
            lines: Vec::new(),
            added: 0,
            removed: 0,
            created: false,
        };
        for (index, (old, new)) in edits.iter().enumerate() {
            if index > 0 {
                change.push(LineKind::Gap, None, "");
            }
            let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
            let same = |pairs: &mut dyn Iterator<Item = (&&str, &&str)>| {
                pairs.take_while(|(old, new)| old == new).count()
            };
            let head = same(&mut old.iter().zip(&new));
            let tail = same(&mut old[head..].iter().rev().zip(new[head..].iter().rev()));
            for line in &old[..head] {
                change.push(LineKind::Same, None, line);
            }
            for line in &old[head..old.len() - tail] {
                change.push(LineKind::Removed, None, line);
            }
            for line in &new[head..new.len() - tail] {
                change.push(LineKind::Added, None, line);
            }
            for line in &old[old.len() - tail..] {
                change.push(LineKind::Same, None, line);
            }
        }
        change
    }
}

impl ToolCall {
    /// `None` when the caption already says everything.
    pub fn detail(&self, shown: &ToolPresentation) -> Option<ToolDetail> {
        if let Some(files) = self
            .display
            .as_ref()
            .and_then(|display| display["files"].as_array())
        {
            let changes: Vec<_> = files
                .iter()
                .filter_map(|file| {
                    Some(parse_patch(
                        file["path"].as_str()?,
                        file["patch"].as_str()?,
                        file["created"] == true,
                    ))
                })
                .filter(|change| !change.lines.is_empty())
                .collect();
            if !changes.is_empty() {
                return Some(ToolDetail::Changes(changes));
            }
        }
        let input: Value = serde_json::from_str(&self.input).unwrap_or(Value::Null);
        let path = ["file_path", "path", "filePath"]
            .iter()
            .find_map(|key| input[*key].as_str());
        let name = self.name.to_lowercase();
        if let (true, Some(path)) = (matches!(name.as_str(), "edit" | "multiedit"), path) {
            fn pair(edit: &Value) -> Option<(&str, &str)> {
                Some((edit["old_string"].as_str()?, edit["new_string"].as_str()?))
            }
            let edits: Vec<_> = match input["edits"].as_array() {
                Some(edits) => edits.iter().filter_map(pair).collect(),
                None => pair(&input).into_iter().collect(),
            };
            if !edits.is_empty() {
                return Some(ToolDetail::Changes(vec![FileChange::replaced(
                    path, &edits,
                )]));
            }
        }
        if let ("write", Some(path), Some(content)) =
            (name.as_str(), path, input["content"].as_str())
        {
            if !content.is_empty() {
                return Some(ToolDetail::Changes(vec![FileChange::created(
                    path, content,
                )]));
            }
        }
        if let Some(command) = shown.command.clone() {
            return Some(ToolDetail::Command(self.command_run(command, &input)));
        }
        let output = match self.output.trim_end() {
            blank if blank.trim().is_empty() => "",
            output => output,
        };
        let input = arguments(&input);
        (!input.is_empty() || !output.is_empty()).then(|| ToolDetail::Call {
            input,
            output: output.into(),
        })
    }

    fn command_run(&self, command: String, input: &Value) -> CommandRun {
        let display = self.display.as_ref().unwrap_or(&Value::Null);
        let mut output = self.output.as_str();
        // Claude Code reports a failure's code only as the first output line.
        let mut exit = display["exitCode"]
            .as_i64()
            .or_else(|| input["exitCode"].as_i64());
        if let Some((code, rest)) = output
            .strip_prefix("Exit code ")
            .map(|rest| rest.split_once('\n').unwrap_or((rest, "")))
        {
            if let Ok(code) = code.trim().parse() {
                exit = exit.or(Some(code));
                output = rest;
            }
        }
        // omp repeats the code as its last line.
        if let Some(code) = exit {
            output = output
                .trim_end()
                .strip_suffix(&format!("[exit code {code}]"))
                .unwrap_or(output);
        }
        let retained = output.strip_prefix(OUTPUT_OMISSION);
        CommandRun {
            command,
            truncated: retained.is_some(),
            output: retained
                .unwrap_or(output)
                .trim_matches('\n')
                .trim_end()
                .into(),
            exit,
            duration_ms: display["durationMs"]
                .as_f64()
                .or_else(|| input["durationMs"].as_f64())
                .map(|ms| ms.max(0.) as u64),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, input: Value) -> ToolCall {
        let mut call = ToolCall::new("call", name);
        call.input = input.to_string();
        call
    }
    fn shape(change: &FileChange) -> Vec<(LineKind, Option<u32>, &str)> {
        change
            .lines
            .iter()
            .map(|line| (line.kind, line.number, line.text.as_str()))
            .collect()
    }

    #[test]
    fn a_patch_numbers_each_side_and_marks_what_it_skips() {
        use LineKind::*;
        let mut edit = call("Edit", json!({"file_path":"/p/a.rs"}));
        let mut patches = FilePatches::default();
        patches.add("/p/a.rs", false, |out| {
            out.write_str("@@ -36,3 +36,3 @@\n keep\n-old\n+new\n last\n@@ -90 +90 @@\n+end")
        });
        edit.display = patches.finish();
        let Some(ToolDetail::Changes(changes)) = edit.detail(&edit.presentation()) else {
            panic!("expected changes");
        };
        assert_eq!((changes[0].added, changes[0].removed), (2, 1));
        assert_eq!(
            shape(&changes[0]),
            [
                (Gap, None, ""),
                (Same, Some(36), "keep"),
                (Removed, Some(37), "old"),
                (Added, Some(37), "new"),
                (Same, Some(38), "last"),
                (Gap, None, ""),
                (Added, Some(90), "end"),
            ]
        );
    }

    #[test]
    fn arguments_show_an_edit_before_its_patch_arrives() {
        use LineKind::*;
        let edit = call(
            "Edit",
            json!({"file_path":"a.txt","old_string":"a\nb\nc","new_string":"a\nB\nc"}),
        );
        let Some(ToolDetail::Changes(changes)) = edit.detail(&edit.presentation()) else {
            panic!("expected changes");
        };
        assert_eq!(
            shape(&changes[0]),
            [
                (Same, None, "a"),
                (Removed, None, "b"),
                (Added, None, "B"),
                (Same, None, "c")
            ]
        );
        let write = call("Write", json!({"file_path":"n.txt","content":"one\ntwo\n"}));
        let Some(ToolDetail::Changes(changes)) = write.detail(&write.presentation()) else {
            panic!("expected content");
        };
        assert!(changes[0].created && changes[0].added == 2);
    }

    #[test]
    fn every_provider_reports_a_command_the_same_way() {
        let mut claude = call("Bash", json!({"command":"ls nope"}));
        claude.output = "Exit code 1\nls: nope: No such file".into();
        let mut omp = call("bash", json!({"command":"ls nope"}));
        omp.output = "ls: nope: No such file\n\n\n[exit code 1]".into();
        omp.display = Some(json!({"exitCode":1,"durationMs":8.4}));
        let mut codex = call(
            "commandExecution",
            json!({"command":"ls nope","exitCode":1,"durationMs":8}),
        );
        codex.output = "ls: nope: No such file\n".into();
        for call in [claude, omp, codex] {
            let Some(ToolDetail::Command(run)) = call.detail(&call.presentation()) else {
                panic!("expected a command");
            };
            assert_eq!(run.command, "ls nope");
            assert_eq!(run.output, "ls: nope: No such file");
            assert_eq!(run.exit, Some(1));
            assert!(run.duration_ms.is_none_or(|ms| ms == 8));
        }
    }

    #[test]
    fn omitted_command_output_is_visible_to_the_viewer() {
        let mut call = call("Bash", json!({"command":"cargo test"}));
        call.set_output("line\n".repeat(20_000));
        let Some(ToolDetail::Command(run)) = call.detail(&call.presentation()) else {
            panic!("expected command");
        };
        assert!(run.truncated);
        assert!(run.output.ends_with("line"));
        assert!(!run.output.starts_with(OUTPUT_OMISSION));
    }

    #[test]
    fn any_other_tool_shows_its_arguments_apart_from_its_result() {
        let mut search = call(
            "mcp__docs__search",
            json!({"query":"two\nlines","limit":5,"cursor":null}),
        );
        search.output = "found\n".into();
        let Some(ToolDetail::Call { input, output }) = search.detail(&search.presentation()) else {
            panic!("expected a call");
        };
        let mut lines: Vec<_> = input.lines().collect();
        lines.sort();
        assert_eq!(lines, ["limit: 5", "lines", "query: two"]);
        assert_eq!(output, "found");
        let empty = call("tool", Value::Null);
        assert_eq!(empty.detail(&empty.presentation()), None);
    }

    #[test]
    fn files_share_a_budget_and_stop_producing_after_the_last_complete_line() {
        let mut patches = FilePatches::default();
        patches.add("one", false, |out| {
            out.write_str(&"x".repeat(PATCH_LIMIT - 8))
        });
        patches.add("two", true, |out| {
            out.write_str("+ok\n")?;
            out.write_str("+🙂🙂")?;
            panic!("rendered beyond the budget")
        });
        patches.add("three", true, |_| panic!("no space left"));
        let value = patches.finish().unwrap();
        let files = value["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[1]["patch"], "+ok\n@@ @@");
        assert_eq!(
            files[2],
            json!({"path":"three","patch":"@@ @@","created":true})
        );
    }

    #[test]
    fn a_huge_patch_is_cut_at_a_line() {
        let patch = format!("@@ -1 +1 @@\n{}", "+line of text\n".repeat(20_000));
        let mut patches = FilePatches::default();
        patches.add("big", false, |out| out.write_str(&patch));
        let value = patches.finish().unwrap();
        let kept = value["files"][0]["patch"].as_str().unwrap();
        assert!(kept.len() <= PATCH_LIMIT + 8);
        assert!(kept.ends_with("+line of text\n@@ @@"));
    }
}
