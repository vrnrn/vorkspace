//! Provider-neutral tool presentation, persisted as a native `tool` row.
use serde::{Deserialize, Serialize};
mod detail;
mod presentation;
mod todos;
pub(crate) use detail::file_patches;
pub use detail::{CommandRun, DiffLine, FileChange, LineKind, ToolDetail};
pub use presentation::{CommandStep, ToolPresentation};
pub use todos::{is_todo_row, Todo, TodoState, Todos};

/// Unwrap actual command arguments only, without display metadata or output.
pub(crate) fn command_script(input: &serde_json::Value) -> Option<String> {
    let argv = input.get("command").or_else(|| input.get("cmd"))?;
    let command = presentation::command_value(argv)?;
    Some(presentation::shell_command(&command))
}

pub(crate) const OUTPUT_LIMIT: usize = 64 * 1024;
pub(crate) const OUTPUT_OMISSION: &str = "… earlier output omitted …\n";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolState {
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: String,
    pub output: String,
    pub state: ToolState,
    /// Descriptive provider/saved display metadata, separate from actual arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<serde_json::Value>,
}
impl ToolCall {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            input: String::new(),
            output: String::new(),
            state: ToolState::Running,
            display: None,
        }
    }
    pub fn is_compaction(&self) -> bool {
        self.name == "contextCompaction"
    }
    #[cfg(test)]
    pub(crate) fn append_output(&mut self, delta: &str) {
        self.output.push_str(delta);
        self.bound_output();
    }
    pub(crate) fn bound_output(&mut self) {
        if let Some(tail) = self.output_tail() {
            self.output = format!("{OUTPUT_OMISSION}{tail}");
        }
    }

    fn output_tail(&self) -> Option<&str> {
        if self.output.len() <= OUTPUT_LIMIT {
            return None;
        }
        let at = self
            .output
            .ceil_char_boundary(self.output.len() - OUTPUT_LIMIT);
        Some(&self.output[at..])
    }
    pub fn summary(&self) -> (String, String) {
        let shown = self.presentation();
        (shown.action, shown.target)
    }
}

impl ToolCall {
    /// Provider metadata affects display only. The persisted arguments stay intact.
    pub fn presentation(&self) -> ToolPresentation {
        presentation::present(self, None)
    }
    pub fn presentation_in(&self, cwd: Option<&str>) -> ToolPresentation {
        presentation::present(self, cwd)
    }
}
