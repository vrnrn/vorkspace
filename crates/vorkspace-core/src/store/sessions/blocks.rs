//! Lossless projection of stored blocks into transcript rows. Unknown fields and
//! non-displayed blocks stay in the source document when rows are appended or edited.
use crate::transcript::{Row, Transcript};
use serde_json::{json, Value};
use std::borrow::Cow;

fn project_content(block: &Value) -> Vec<Row> {
    let role = block["role"].as_str().unwrap_or("system");
    let text = block["text"].as_str().unwrap_or("");
    if text.is_empty()
        && (!matches!(role, "user" | "assistant" | "reasoning") || block["botCard"].is_object())
    {
        return Vec::new();
    }
    let mut transcript = Transcript::default();
    let role = if role == "user" && block["internal"] == true {
        "bot-system"
    } else {
        role
    };
    transcript.begin(role);
    if role == "tool" {
        // Tools are one atomic row, even when the arguments exceed the prose chunk size.
        transcript.rows[0].text = text.to_owned();
    } else {
        transcript.append(text);
    }
    transcript.rows[0].sent_at = block["sentAt"].as_u64();
    transcript.rows
}

fn metadata_row(role: &str, value: &Value) -> Row {
    Row {
        role: role.into(),
        text: value.to_string(),
        first: true,
        sent_at: None,
    }
}

pub(super) fn project_block(block: &Value) -> Result<Vec<Row>, String> {
    if block["internal"] == true && block["role"] != "user" {
        return Ok(Vec::new());
    }
    let mut rows = project_content(block);
    if block["role"] == "user" {
        let files = &block["attachments"];
        let role = crate::transcript::attachments::ROLE;
        if files.as_array().is_some_and(|files| !files.is_empty()) {
            rows.push(metadata_row(role, files));
        }
    }
    if block["botCard"].is_object() {
        let mut card = block["botCard"].clone();
        card["id"] = block["id"].clone();
        let mut row = metadata_row("bot-card", &card);
        row.sent_at = block["sentAt"].as_u64();
        rows.push(row);
    }
    Ok(rows)
}
pub(crate) fn project(blocks: &[Value]) -> Result<Vec<Row>, String> {
    let mut rows = Vec::new();
    for block in blocks {
        rows.extend(project_block(block)?);
    }
    Ok(rows)
}
/// Update the source object in place. The caller has already compared its
/// display rows and retains any separate metadata groups on the same block.
fn update(block: &mut Value, new: bool, rows: &[&Row]) -> Result<(), String> {
    let role = rows[0].role.as_str();
    let text = match rows {
        [row] => Cow::Borrowed(row.text.as_str()),
        _ => Cow::Owned(rows.iter().map(|r| r.text.as_str()).collect::<String>()),
    };
    if role == "bot-card" {
        let mut card: Value = super::parse(&text)?;
        if new && card["id"].is_string() {
            block["id"] = card["id"].clone();
        }
        if let Some(object) = card.as_object_mut() {
            object.remove("id");
        }
        block["role"] = json!("assistant");
        block["text"] = json!("");
        block["botCard"] = card;
    } else {
        if new {
            if role == "bot-system" {
                block["role"] = json!("user");
                block["internal"] = json!(true);
            } else {
                block["role"] = json!(role);
            }
        }
        block["text"] = Value::String(text.into_owned());
    }
    if new {
        if let Some(at) = rows[0].sent_at {
            block["sentAt"] = json!(at);
        }
    }
    Ok(())
}

pub(super) fn merge(blocks: &[Value], start: usize, delta: &[Row]) -> Result<Vec<Value>, String> {
    let displayed = blocks
        .iter()
        .map(project_block)
        .collect::<Result<Vec<_>, _>>()?;
    let mut rows: Vec<&Row> = displayed.iter().flatten().collect();
    let original_len = rows.len();
    if start > original_len {
        return Err(
            "Transcript changed; refusing to overwrite a different conversation revision".into(),
        );
    }
    let replaced = delta.len().min(original_len - start);
    rows.splice(start..start + replaced, delta);
    let mut groups = rows.chunk_by(|_, next| !next.first).peekable();
    let mut result = Vec::with_capacity(blocks.len());
    for (block, displayed) in blocks.iter().zip(&displayed) {
        if displayed.is_empty() {
            result.push(block.clone());
            continue;
        }
        let mut value = block.clone();
        let mut local = 0;
        while local < displayed.len() {
            let end = (local + 1..displayed.len())
                .find(|&i| displayed[i].first)
                .unwrap_or(displayed.len());
            // An active reply can grow by rows or by whole tool/answer
            // blocks before an already delivered follow-up. Keep the
            // original prompt and its attachments and receipt together.
            if displayed[local].is_prompt() {
                while groups.peek().is_some_and(|g| !g[0].is_prompt()) {
                    append(&mut result, groups.next().unwrap())?;
                }
            }
            let group = groups.next().ok_or(
                "A saved message boundary changed; the original conversation was preserved",
            )?;
            if group[0].role != displayed[local].role {
                return Err(
                    "A saved message changed roles. The original conversation was preserved."
                        .into(),
                );
            }
            let original = &displayed[local..end];
            if !group.iter().copied().eq(original) {
                if group[0].role == "bot-card" && value["botCard"].is_object() {
                    let card: Value =
                        super::parse(&group.iter().map(|r| r.text.as_str()).collect::<String>())?;
                    value["botCard"] = card;
                    if let Some(object) = value["botCard"].as_object_mut() {
                        object.remove("id");
                    }
                } else if group[0].role != crate::transcript::attachments::ROLE {
                    update(&mut value, false, group)?;
                } else {
                    return Err(
                        "Card references changed; the original conversation was preserved".into(),
                    );
                }
            }
            local = end;
        }
        result.push(value);
    }
    for group in groups {
        append(&mut result, group)?;
    }
    Ok(result)
}

fn append(result: &mut Vec<Value>, rows: &[&Row]) -> Result<(), String> {
    if rows[0].role == crate::transcript::attachments::ROLE {
        let prompt = result
            .last_mut()
            .filter(|block| block["role"] == "user")
            .ok_or("Attachment manifest has no user message; history was preserved")?;
        let files: Value = super::parse(&rows.iter().map(|r| r.text.as_str()).collect::<String>())?;
        if !files.is_array() {
            return Err("Invalid attachment manifest; history was preserved".into());
        }
        prompt["attachments"] = files;
    } else {
        let mut block = json!({"id":format!("vorkui-{}",crate::session::new_id())});
        update(&mut block, true, rows)?;
        result.push(block);
    }
    Ok(())
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    #[test]
    fn errors_retain_their_role_and_identity_after_reload() {
        let source = json!({"id":"failure","role":"error","text":"Stopped","sentAt":123,"future":{"keep":true}});
        let mut rows = project(std::slice::from_ref(&source)).unwrap();
        assert_eq!(rows[0].role, "error");
        assert_eq!(
            merge(std::slice::from_ref(&source), 0, &rows).unwrap(),
            [source]
        );

        rows[0].text = "Provider disconnected".into();
        let fresh = merge(&[], 0, &rows).unwrap();
        assert_eq!(fresh[0]["role"], "error");
        assert_eq!(project(&fresh).unwrap(), rows);
    }
}

#[cfg(test)]
mod panel_tests {
    use super::*;
    use crate::tool::{ToolCall, ToolState};
    #[test]
    fn native_visuals_survive_chunking_storage_and_later_messages() {
        let document = crate::visual::VisualDocument {
            id: "visual-plot".into(),
            title: "Results 🙂".into(),
            source: format!(
                "// {}\nreturn () => visual.text('Ready');",
                "sample ".repeat(800)
            ),
        };
        let mut transcript = Transcript::default();
        transcript.begin("visual");
        transcript.append(&serde_json::to_string(&document).unwrap());
        assert!(transcript.rows.len() > 1);
        let saved = merge(&[], 0, &transcript.rows).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["role"], "visual");
        let rows = project(&saved).unwrap();
        assert_eq!(rows, transcript.rows);
        let loaded: crate::visual::VisualDocument =
            serde_json::from_str(&rows.iter().map(|row| row.text.as_str()).collect::<String>())
                .unwrap();
        assert_eq!(loaded.source, document.source);
        assert_eq!(loaded.title, document.title);
        let start = transcript.rows.len();
        transcript.begin("assistant");
        transcript.append("The interactive results are ready.");
        let saved = merge(&saved, start, &transcript.rows[start..]).unwrap();
        assert_eq!(project(&saved).unwrap(), transcript.rows);
    }
    fn row(call: &ToolCall) -> Row {
        Row {
            role: "tool".into(),
            text: serde_json::to_string(call).unwrap(),
            first: true,
            sent_at: Some(123),
        }
    }
    #[test]
    fn structured_call_updates_survive_reopen_without_rebuilding_arguments() {
        let mut call = ToolCall::new("operation", "Native review");
        call.input = "x".repeat(crate::transcript::ROW_BYTES * 2);
        call.display = Some(json!({"locations":[{"path":"/source.rs"}]}));
        let saved = merge(&[], 0, &[row(&call)]).unwrap();
        assert_eq!(project(&saved).unwrap(), vec![row(&call)]);
        call.state = ToolState::Completed;
        call.output = "Reviewed".into();
        let final_call = merge(&saved, 0, &[row(&call)]).unwrap();
        assert_eq!(saved[0]["id"], final_call[0]["id"]);
        assert_eq!(project(&final_call).unwrap(), vec![row(&call)]);
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    #[test]
    fn rich_saved_cards_project_without_rewriting_source_when_later_reply_changes() {
        let source = vec![
            json!({"id":"prompt","role":"user","text":"Write a report","future":"keep"}),
            json!({"id":"reply","role":"assistant","text":"Written","future":{"keep":true}}),
            json!({"id":"choice","role":"assistant","text":"","botCard":{"type":"session","sessionId":"app-child","note":"Review this"},"future":9}),
        ];
        let rows = project(&source).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.role.as_str()).collect::<Vec<_>>(),
            ["user", "assistant", "bot-card"]
        );
        assert_eq!(merge(&source, 0, &rows).unwrap(), source);
        let mut reply = rows[1].clone();
        reply.text = "Written and checked".into();
        let merged = merge(&source, 1, &[reply]).unwrap();
        assert_eq!(merged[0], source[0]);
        assert_eq!(merged[2], source[2]);
        assert_eq!(merged[1]["future"], source[1]["future"]);
        assert_eq!(project(&merged).unwrap().len(), rows.len());
        let mut card = rows[2].clone();
        let mut value: Value = serde_json::from_str(&card.text).unwrap();
        value["title"] = json!("Live title");
        card.text = value.to_string();
        let patched = merge(&merged, 2, &[card]).unwrap();
        assert_eq!(patched[2]["botCard"]["sessionId"], "app-child");
    }
    #[test]
    fn internal_completion_prompts_keep_live_row_offsets_and_timing_after_reload() {
        let source = json!({"id":"completion","role":"user","internal":true,"text":"Monitor finished","sentAt":123,"future":true});
        let rows = project(std::slice::from_ref(&source)).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].role, "bot-system");
        assert_eq!(rows[0].sent_at, Some(123));
        assert_eq!(
            merge(std::slice::from_ref(&source), 0, &rows).unwrap(),
            [source]
        );
        let native = merge(&[], 0, &rows).unwrap();
        assert_eq!(native[0]["role"], "user");
        assert_eq!(native[0]["internal"], true);
        assert_eq!(project(&native).unwrap(), rows);
    }
    #[test]
    fn new_native_cards_keep_their_identity_and_reload_as_cards() {
        let mut row = metadata_row(
            "bot-card",
            &json!({"id":"card-identity","type":"choices","options":["Yes","No"]}),
        );
        row.sent_at = Some(123);
        let saved = merge(&[], 0, std::slice::from_ref(&row)).unwrap();
        assert_eq!(saved[0]["id"], "card-identity");
        let reloaded = project(&saved).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].role, row.role);
        assert_eq!(reloaded[0].first, row.first);
        assert_eq!(reloaded[0].sent_at, row.sent_at);
        // The workspace enables serde_json's insertion-order feature. Card IDs
        // live on the outer saved block and are restored into the card, so
        // compare the payload rather than its object-key serialization order.
        assert_eq!(
            serde_json::from_str::<Value>(&reloaded[0].text).unwrap(),
            serde_json::from_str::<Value>(&row.text).unwrap()
        );
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use crate::tool::{ToolCall, ToolState};

    #[test]
    fn provider_arguments_and_display_only_locations_survive_a_status_update() {
        let mut call = ToolCall::new("read-id", "Read");
        call.input = "{  }".into();
        call.display = Some(
            json!({"kind":"read","locations":[{"path":"/repo/feature/src/lib.rs","line":12}]}),
        );
        let mut row = Row {
            role: "tool".into(),
            text: serde_json::to_string(&call).unwrap(),
            first: true,
            sent_at: None,
        };
        let saved = merge(&[], 0, std::slice::from_ref(&row)).unwrap();
        call.state = ToolState::Completed;
        call.output = "Read file".into();
        row.text = serde_json::to_string(&call).unwrap();
        let updated = merge(&saved, 0, &[row]).unwrap();
        let restored: ToolCall = serde_json::from_str(&project(&updated).unwrap()[0].text).unwrap();
        assert_eq!(restored, call);
        let shown = restored.presentation_in(Some("/repo/feature"));
        assert_eq!(shown.target, "src/lib.rs");
        assert_eq!(shown.start_line, Some(12));
    }
}
