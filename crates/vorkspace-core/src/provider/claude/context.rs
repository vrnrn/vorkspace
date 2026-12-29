//! Claude Code's local context summary, requested on the existing stream.
//! Persist only counts and short display names, never paths or prompt text.
use super::*;
use crate::context::{Breakdown, Category};

pub(in crate::provider) const REQUEST_ID: &str = "native-context";

/// While streaming, or if the optional local summary is unavailable, the
/// last message still has disjoint counts. Never substitute a multi-call sum.
pub(super) fn reading(usage: &Value, window: Option<u64>) -> Option<Event> {
    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
    let counts = [
        ("Uncached input", n("input_tokens")),
        ("Cached input", n("cache_read_input_tokens")),
        ("Cache writes", n("cache_creation_input_tokens")),
        ("Output", n("output_tokens")),
    ];
    let used = counts
        .iter()
        .try_fold(0u64, |n, (_, t)| n.checked_add(*t))
        .filter(|n| *n > 0);
    (used.is_some() || window.is_some()).then(|| Event::Context {
        used,
        window,
        breakdown: used.and_then(|total| Breakdown::from_counts(total, &counts)),
    })
}

pub(in crate::provider) fn summary(value: &Value) -> Option<Event> {
    let total = value["totalTokens"].as_u64()?;
    let window = value["maxTokens"].as_u64().filter(|n| *n > 0)?;
    let mut breakdown = Breakdown {
        estimated: true,
        compact_at: value["autoCompactThreshold"]
            .as_u64()
            .filter(|n| value["isAutoCompactEnabled"] == true && *n > 0 && *n <= window),
        ..Default::default()
    };
    let rows = value["categories"].as_array()?;
    if rows.len() > 32 {
        return None;
    }
    for raw in rows {
        let tokens = raw["tokens"].as_u64()?;
        let deferred = match raw["kind"].as_str()? {
            "buffer" => {
                breakdown.reserve = tokens.min(window.saturating_sub(total));
                continue;
            }
            "free" => continue,
            "used" => false,
            "deferred" => true,
            _ => return None,
        };
        if tokens == 0 {
            continue;
        }
        let mut category = Category {
            name: label(raw["name"].as_str()?),
            tokens,
            deferred,
            ..Default::default()
        };
        let id = raw["id"].as_str().unwrap_or_default();
        match id {
            "messages" => {
                let details = &value["messageBreakdown"];
                for (key, name) in [
                    ("userMessageTokens", "Your messages"),
                    ("assistantMessageTokens", "Replies"),
                    ("toolCallTokens", "Tool calls"),
                    ("toolResultTokens", "Tool results"),
                    ("attachmentTokens", "Attachments"),
                    ("redirectedContextTokens", "Redirected context"),
                    ("unattributedTokens", "Other"),
                ] {
                    if let Some(n) = details[key].as_u64().filter(|n| *n > 0) {
                        category.items.push((name.into(), n));
                    }
                }
                if matches!(category.items.as_slice(), [(name, _)] if name == "Other") {
                    category.items.clear();
                }
            }
            "skills" => items(&mut category, &value["skills"]["skillFrontmatter"], "name"),
            "memory_files" => items(&mut category, &value["memoryFiles"], "path"),
            "custom_agents" => items(&mut category, &value["agents"], "agentType"),
            "mcp_instructions" => items(&mut category, &value["mcpInstructions"], "serverName"),
            "system_tools" => items(&mut category, &value["systemTools"], "name"),
            "system_prompt" => items(&mut category, &value["systemPromptSections"], "name"),
            "system_tools_deferred" => items(&mut category, &value["deferredBuiltinTools"], "name"),
            "mcp_tools" | "mcp_tools_deferred" => items(&mut category, &value["mcpTools"], "name"),
            _ => {}
        }
        category.items.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        breakdown.categories.push(category);
    }
    Some(Event::Context {
        used: Some(total),
        window: Some(window),
        breakdown: Some(breakdown.reconcile(total)?),
    })
}

fn label(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(64).collect()
}

fn items(category: &mut Category, list: &Value, key: &str) {
    // Bound per-turn metadata even with a large collection of skills or tools.
    const LIMIT: usize = 128;
    let mut bytes_left = 4096usize;
    let mut count = 0;
    for item in list.as_array().into_iter().flatten() {
        let (Some(name), Some(tokens)) = (item[key].as_str(), item["tokens"].as_u64()) else {
            continue;
        };
        if item["isLoaded"].as_bool().unwrap_or(true) == category.deferred || tokens == 0 {
            continue;
        }
        count += 1;
        if category.items.len() == LIMIT || bytes_left == 0 {
            continue;
        }
        let name = if key == "path" {
            name.rsplit(['/', '\\']).next().unwrap_or(name)
        } else {
            name
        };
        let name = label(name);
        if name.len() <= bytes_left {
            bytes_left -= name.len();
            category.items.push((name, tokens));
        }
    }
    category.item_count = (count > 0).then_some(count);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_context_keeps_reserve_and_unloaded_tools_out_of_used_tokens() {
        let mut data = json!({
            "totalTokens":1000,"maxTokens":10000,"autoCompactThreshold":9500,"isAutoCompactEnabled":true,
            "categories":[
                {"kind":"used","id":"messages","name":"Messages","tokens":700},
                {"kind":"used","id":"memory_files","name":"Memory files","tokens":120},
                {"kind":"used","id":"mcp_tools","name":"MCP tools","tokens":150},
                {"kind":"deferred","id":"mcp_tools_deferred","name":"Deferred","tokens":2000},
                {"kind":"buffer","name":"Buffer","tokens":500},
                {"kind":"free","name":"Free space","tokens":8500}
            ],
            "messageBreakdown":{"userMessageTokens":450,"toolResultTokens":250},
            "memoryFiles":[{"path":"/private/people/alex/memory.md","tokens":120}],
            "mcpTools":[{"name":"Loaded","tokens":150,"isLoaded":true},{"name":"Deferred","tokens":2000,"isLoaded":false}]
        });
        let Event::Context {
            breakdown: Some(b), ..
        } = summary(&data).unwrap()
        else {
            panic!()
        };
        assert_eq!(b.used(), 1000);
        assert_eq!(b.reserve, 500);
        assert_eq!(b.compact_at, Some(9500));
        assert_eq!(b.categories.len(), 5);
        assert_eq!(b.categories[0].items.len(), 2);
        assert_eq!(b.categories[1].items, [("Loaded".to_owned(), 150)]);
        assert_eq!(b.categories[2].items, [("memory.md".to_owned(), 120)]);
        assert_eq!(b.categories[3].name, "Other");
        assert_eq!(b.categories[4].items, [("Deferred".to_owned(), 2000)]);
        data["totalTokens"] = json!(8);
        assert!(summary(&data).is_none());
    }

    #[test]
    fn claude_context_keeps_a_full_sized_skill_list_without_storing_paths() {
        let skills: Vec<_> = (1..=105)
            .map(|i| {
                json!({
                    "name":format!("skill-{i}"), "tokens":i, "path":"/private/sources"
                })
            })
            .collect();
        let mut row = Category::default();
        items(&mut row, &json!(skills), "name");
        assert_eq!(row.item_count, Some(105));
        assert_eq!(row.items.len(), 105);
        assert_eq!(row.items[104], ("skill-105".into(), 105));
        assert!(!serde_json::to_string(&row).unwrap().contains("private"));
    }

    #[test]
    fn large_claude_context_item_lists_are_bounded() {
        let data = json!({
            "totalTokens":1000,"maxTokens":10000,
            "categories":[{"kind":"used","id":"skills","name":"Skills","tokens":1000}],
            "skills":{"skillFrontmatter":vec![json!({"name":"n".repeat(1000),"tokens":1});1000]}
        });
        let Event::Context {
            breakdown: Some(b), ..
        } = summary(&data).unwrap()
        else {
            panic!()
        };
        let row = &b.categories[0];
        assert_eq!(row.item_count, Some(1000));
        assert_eq!(row.items.len(), 64);
        assert!(serde_json::to_vec(&b).unwrap().len() < 6144);
    }
}
