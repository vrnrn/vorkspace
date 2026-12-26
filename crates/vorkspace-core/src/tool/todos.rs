//! One to-do list from each harness's own list tool. The saved tool rows stay
//! the only record, so a reopened chat shows the same list.
use super::ToolCall;
use crate::transcript::Row;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TodoState {
    Pending,
    Active,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    /// Claude Code updates one item at a time by this number.
    id: String,
    pub text: String,
    pub state: TodoState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Todos {
    pub items: Vec<Todo>,
    /// Row of the latest change, where the list stays once it is retired.
    pub changed_at: usize,
}

const TOOLS: [&str; 6] = [
    "TodoWrite",
    "TaskCreate",
    "TaskUpdate",
    "update_plan",
    "todo_write",
    "todo",
];

fn state(value: &Value) -> Option<TodoState> {
    match value["status"].as_str() {
        Some("cancelled" | "canceled" | "deleted") => None,
        Some("in_progress" | "inProgress") => Some(TodoState::Active),
        Some("completed" | "done") => Some(TodoState::Done),
        _ => Some(TodoState::Pending),
    }
}

fn listed(items: &Value, text: &str, previous: Option<&Todos>) -> Option<(Vec<Todo>, bool)> {
    let mut shared = false;
    let mut steps = Vec::new();
    for item in items.as_array()? {
        let Some(text) = item[text].as_str() else {
            continue;
        };
        // Even a cancelled step identifies the list that this update replaces.
        shared = shared || previous.is_some_and(|list| list.has_step(text));
        if let Some(state) = state(item) {
            steps.push(Todo {
                id: String::new(),
                text: text.to_owned(),
                state,
            });
        }
    }
    Some((steps, shared))
}

/// omp answers with its whole list as Markdown checkboxes.
fn checkboxes(output: &str) -> Option<Vec<Todo>> {
    let items: Vec<_> = output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let (done, text) = line
                .strip_prefix("- [ ] ")
                .map(|text| (false, text))
                .or_else(|| {
                    let text = line
                        .strip_prefix("- [X] ")
                        .or(line.strip_prefix("- [x] "))?;
                    Some((true, text))
                })?;
            let active = text.strip_suffix(" (in progress)");
            Some(Todo {
                id: String::new(),
                text: active.unwrap_or(text).to_owned(),
                state: match (done, active) {
                    (true, _) => TodoState::Done,
                    (_, Some(_)) => TodoState::Active,
                    _ => TodoState::Pending,
                },
            })
        })
        .collect();
    (!items.is_empty()).then_some(items)
}

/// The number in Claude Code's `Task #3 created successfully`.
fn created(output: &str) -> Option<String> {
    let (_, rest) = output.split_once('#')?;
    let id: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!id.is_empty()).then_some(id)
}

impl ToolCall {
    pub fn is_todo_list(&self) -> bool {
        TOOLS.contains(&self.name.as_str())
    }
}

/// Cheap enough for every streamed row: the name follows a short ID.
pub fn is_todo_row(row: &Row) -> bool {
    if row.role != "tool" {
        return false;
    }
    let head = &row.text[..row.text.floor_char_boundary(400)];
    TOOLS
        .iter()
        .any(|name| head.contains(&format!("\"name\":\"{name}\"")))
}

impl Todos {
    /// Every list in the order it was made. The last one is current.
    pub fn read(rows: &[Row]) -> Vec<Self> {
        let mut lists = Vec::new();
        for (at, row) in rows.iter().enumerate() {
            if !is_todo_row(row) {
                continue;
            }
            if let Ok(call) = serde_json::from_str::<ToolCall>(&row.text) {
                apply(&mut lists, &call, at);
            }
        }
        lists
    }

    fn has_step(&self, text: &str) -> bool {
        self.items.iter().any(|item| item.text == text)
    }

    pub fn done(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.state == TodoState::Done)
            .count()
    }

    pub fn finished(&self) -> bool {
        self.done() == self.items.len()
    }

    /// The step under way, or the next one.
    pub fn current(&self) -> Option<&Todo> {
        self.items
            .iter()
            .find(|item| item.state == TodoState::Active)
            .or_else(|| {
                self.items
                    .iter()
                    .find(|item| item.state == TodoState::Pending)
            })
    }

    /// A list stays while its request does. An unfinished one also outlives
    /// task results, which continue the same request.
    pub fn is_current(&self, rows: &[Row]) -> bool {
        if self.items.is_empty() {
            return false;
        }
        let since = rows.get(self.changed_at..).unwrap_or_default();
        !since
            .iter()
            .any(|row| row.first && (row.role == "user" || (self.finished() && row.is_prompt())))
    }
}

fn apply(lists: &mut Vec<Todos>, call: &ToolCall, at: usize) {
    let input: Value = serde_json::from_str(&call.input).unwrap_or(Value::Null);
    let previous = lists.last();
    let replaced = match call.name.as_str() {
        "TodoWrite" => listed(&input["todos"], "content", previous),
        "update_plan" => serde_json::from_str(&call.output)
            .ok()
            .and_then(|plan| listed(&plan, "step", previous)),
        "TaskCreate" => {
            let (Some(id), Some(text)) = (created(&call.output), input["subject"].as_str()) else {
                return;
            };
            // Claude Code adds steps one by one. Only a finished list ends.
            if lists.last().is_none_or(Todos::finished) {
                lists.push(Todos::default());
            }
            let list = lists.last_mut().expect("current list");
            list.items.retain(|item| item.id != id);
            list.items.push(Todo {
                id,
                text: text.to_owned(),
                state: TodoState::Pending,
            });
            list.changed_at = at;
            return;
        }
        "TaskUpdate" => {
            let id = match &input["taskId"] {
                Value::String(id) => id.clone(),
                id => id.to_string(),
            };
            let Some(list) = lists.last_mut() else {
                return;
            };
            let Some(index) = list.items.iter().position(|item| item.id == id) else {
                return;
            };
            if let Some(state) = state(&input) {
                let item = &mut list.items[index];
                if input["status"].is_string() {
                    item.state = state;
                }
                if let Some(text) = input["subject"].as_str() {
                    item.text = text.to_owned();
                }
            } else {
                list.items.remove(index);
            }
            list.changed_at = at;
            return;
        }
        _ => checkboxes(&call.output).map(|items| {
            let shared =
                previous.is_some_and(|list| items.iter().any(|item| list.has_step(&item.text)));
            (items, shared)
        }),
    };
    let Some((items, shared)) = replaced else {
        return;
    };
    // These harnesses resend the whole list. A shared step means the same one.
    match lists.last_mut().filter(|_| shared) {
        Some(list) => {
            list.items = items;
            list.changed_at = at;
        }
        None => lists.push(Todos {
            items,
            changed_at: at,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, input: Value, output: &str) -> Row {
        let mut call = ToolCall::new("call-1", name);
        call.input = input.to_string();
        call.output = output.into();
        row("tool", &serde_json::to_string(&call).unwrap())
    }
    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }
    fn states(lists: &[Todos]) -> Vec<(&str, TodoState)> {
        lists
            .last()
            .unwrap()
            .items
            .iter()
            .map(|item| (item.text.as_str(), item.state))
            .collect()
    }

    fn current(rows: &[Row]) -> bool {
        Todos::read(rows).last().unwrap().is_current(rows)
    }

    #[test]
    fn every_harness_produces_the_same_list() {
        use serde_json::json;
        let expected = vec![("Read", TodoState::Done), ("Write", TodoState::Active)];
        let claude = [
            call(
                "TaskCreate",
                json!({"subject":"Read"}),
                "Task #1 created successfully: Read",
            ),
            call(
                "TaskCreate",
                json!({"subject":"Write"}),
                "Task #2 created successfully: Write",
            ),
            call(
                "TaskUpdate",
                json!({"taskId":"1","status":"completed"}),
                "Updated",
            ),
            call(
                "TaskUpdate",
                json!({"taskId":"2","status":"in_progress"}),
                "Updated",
            ),
        ];
        assert_eq!(states(&Todos::read(&claude)), expected);
        let older = [call(
            "TodoWrite",
            json!({"todos":[{"content":"Read","status":"completed"},{"content":"Write","status":"in_progress"}]}),
            "",
        )];
        assert_eq!(states(&Todos::read(&older)), expected);
        let codex = [call(
            "update_plan",
            Value::Null,
            r#"[{"step":"Read","status":"completed"},{"step":"Write","status":"inProgress"}]"#,
        )];
        assert_eq!(states(&Todos::read(&codex)), expected);
        let omp = [call(
            "todo",
            json!({"op":"done","task":"Read"}),
            "Remaining items (1):\n  - Write [in_progress] (Build)\n  Build:\n    - [X] Read\n    - [ ] Write (in progress)",
        )];
        assert_eq!(states(&Todos::read(&omp)), expected);
    }

    #[test]
    fn cancelled_steps_do_not_count_or_become_the_next_step() {
        use serde_json::json;
        let rows = [call(
            "TodoWrite",
            json!({"todos":[
                {"content":"Load","status":"completed"},
                {"content":"Switch","status":"completed"},
                {"content":"Viewer","status":"in_progress"},
                {"content":"Drop fallback","status":"cancelled"},
                {"content":"Capture","status":"pending"}
            ]}),
            "",
        )];
        let lists = Todos::read(&rows);
        let list = &lists[0];
        assert_eq!((list.done(), list.items.len()), (2, 4));
        assert_eq!(list.current().unwrap().text, "Viewer");

        let codex = [call(
            "update_plan",
            Value::Null,
            r#"[{"step":"Drop fallback","status":"canceled"},{"step":"Capture","status":"unknown"}]"#,
        )];
        let lists = Todos::read(&codex);
        assert_eq!(states(&lists), [("Capture", TodoState::Pending)]);
        assert_eq!(lists[0].current().unwrap().text, "Capture");
    }

    #[test]
    fn cancelling_a_claude_task_leaves_only_the_finished_steps() {
        use serde_json::json;
        let rows = [
            call("TaskCreate", json!({"subject":"Keep"}), "Task #1 created"),
            call("TaskCreate", json!({"subject":"Drop"}), "Task #2 created"),
            call("TaskUpdate", json!({"taskId":1,"status":"completed"}), ""),
            call("TaskUpdate", json!({"taskId":2,"status":"cancelled"}), ""),
        ];
        let lists = Todos::read(&rows);
        assert_eq!(states(&lists), [("Keep", TodoState::Done)]);
        assert!(lists[0].finished());
        assert!(lists[0].current().is_none());
    }

    #[test]
    fn an_unfinished_list_survives_task_results_but_not_the_next_request() {
        use serde_json::json;
        let list = |status: &str| {
            call(
                "TodoWrite",
                json!({"todos":[{"content":"Ship","status":status}]}),
                "",
            )
        };
        let mut rows = vec![row("user", "Ship it"), list("in_progress")];
        assert!(current(&rows));
        rows.push(row("bot-system", "A task finished"));
        assert!(current(&rows));
        rows.push(row("user", "Something else"));
        assert!(!current(&rows));
        let finished = vec![list("completed"), row("bot-system", "A task finished")];
        assert!(!current(&finished));
    }

    #[test]
    fn a_new_claude_list_replaces_a_finished_one() {
        use serde_json::json;
        let rows = [
            call(
                "TaskCreate",
                json!({"subject":"Old"}),
                "Task #1 created successfully",
            ),
            call("TaskUpdate", json!({"taskId":"1","status":"completed"}), ""),
            call(
                "TaskCreate",
                json!({"subject":"New"}),
                "Task #2 created successfully",
            ),
        ];
        let lists = Todos::read(&rows);
        assert_eq!(states(&lists), [("New", TodoState::Pending)]);
        assert_eq!(lists.len(), 2, "the finished list is kept for the chat");
        assert_eq!(lists[0].changed_at, 1);
    }
}
