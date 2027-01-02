//! Discover the models a local provider offers without starting an inference turn.
mod claude;
use crate::{kind::Kind, process, provider};
pub use claude::fallback_name as claude_name;
pub(crate) use claude::split_context;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(crate) use crate::model_cache::model;
pub use crate::model_cache::{
    cached_models_for, cached_name, generation, invalidate, Model, ModelRows,
};

const CATALOG_BYTES: usize = 2 * 1024 * 1024;

/// A dated provider snapshot may use the base model's name and prices.
/// Exact IDs, including any snapshot-specific rates, take precedence.
pub(crate) fn dated_model_base(id: &str) -> Option<&str> {
    let (base, suffix) = id.rsplit_once('-')?;
    (suffix.len() == 8 && suffix.bytes().all(|c| c.is_ascii_digit())).then_some(base)
}

/// The launch ID for a model a Bot named, such as "luna" or "GPT-6 Luna". A
/// short name keeps the Bot's `own` model when it fits. Anything else unclear
/// is refused with the real IDs, because a CLI rejects a wrong one only after
/// the session has started.
pub fn resolve_model(
    models: &[(String, String)],
    own: Option<&str>,
    asked: &str,
) -> Result<String, String> {
    let plain = |name: &str| -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let wanted = plain(asked);
    let matching = |fits: &dyn Fn(&str) -> bool| -> Vec<&str> {
        models
            .iter()
            .filter(|(id, name)| fits(&plain(id)) || fits(&plain(name)))
            .map(|(id, _)| id.as_str())
            .collect()
    };
    if let Some((id, _)) = models.iter().find(|(id, _)| id == asked.trim()) {
        return Ok(id.clone());
    }
    let mut found = matching(&|name| name == wanted);
    if found.is_empty() && !wanted.is_empty() {
        found = matching(&|name| name.contains(&wanted));
    }
    if let Some(own) = own.filter(|own| found.contains(own)) {
        return Ok(own.to_owned());
    }
    match found.as_slice() {
        [id] => Ok((*id).to_owned()),
        [] => {
            let all: Vec<_> = models.iter().map(|(id, _)| id.as_str()).collect();
            Err(format!(
                "There is no model called {asked:?}. Use one of these IDs: {}.",
                all.join(", ")
            ))
        }
        several => Err(format!(
            "{asked:?} could be several models. Use one of these IDs: {}.",
            several.join(", ")
        )),
    }
}

pub fn models(kind: Kind) -> Result<ModelRows, String> {
    if !kind.is_supported() {
        return Err("Unknown provider".into());
    }
    crate::model_cache::discover(kind, || read_models(kind))
}

fn read_models(kind: Kind) -> Result<Vec<Model>, String> {
    let value = if kind == Kind::Omp {
        provider::catalog_for(kind)?
    } else {
        query_models(kind)?
    };
    let models: Vec<_> = if kind == Kind::Omp {
        omp_models(&value)
    } else if kind == Kind::Claude {
        claude::models(&value["response"]["response"]["models"])
    } else {
        value["result"]["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                if row["hidden"] == true {
                    return None;
                }
                let id = row["model"].as_str().or(row["id"].as_str())?;
                let efforts: Vec<String> = row["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                    .collect();
                let tiers = row["serviceTiers"]
                    .as_array()
                    .filter(|v| !v.is_empty())
                    .or_else(|| row["additionalSpeedTiers"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|t| {
                        let id = t.as_str().or_else(|| t["id"].as_str())?;
                        if id == "default" {
                            return None;
                        }
                        Some((
                            id.to_owned(),
                            t["name"]
                                .as_str()
                                .unwrap_or(if id == "fast" { "Fast" } else { id })
                                .to_owned(),
                        ))
                    })
                    .collect();
                let thinking = row["supportsAdaptiveThinking"] == true;
                Some(Model {
                    id: id.into(),
                    name: row["displayName"].as_str().unwrap_or(id).into(),
                    alias_target: None,
                    default_effort: row["defaultReasoningEffort"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| efforts.iter().find(|e| *e == "high").cloned()),
                    efforts,
                    fast: row["supportsFastMode"] == true,
                    thinking,
                    default: row["isDefault"] == true,
                    tiers,
                    long_context: false,
                })
            })
            .collect()
    };
    if models.is_empty() {
        return Err(format!("{} returned an empty model catalog", kind.label()));
    }
    Ok(models)
}

fn omp_models(value: &Value) -> Vec<Model> {
    let mut seen = std::collections::HashSet::new();
    let mut models: Vec<_> = value
        .get("models")
        .unwrap_or(value)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let provider = row["provider"].as_str()?;
            let id = format!("{provider}/{id}");
            if !seen.insert(id.clone()) {
                return None;
            }
            let mut model = model(&id, row["name"].as_str().unwrap_or(&id));
            if row["reasoning"] == true {
                model.efforts = ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
                    .map(str::to_owned)
                    .to_vec();
                model.default_effort = Some("medium".into());
            }
            model.fast = true;
            Some(model)
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    models
}

fn send(out: &mut impl Write, v: Value) -> Result<(), String> {
    crate::json_line::write(out, &v)
}
fn query_models(kind: Kind) -> Result<Value, String> {
    let binary =
        crate::cli::resolve(kind).ok_or_else(|| format!("{} CLI not installed", kind.label()))?;
    let mut command = Command::new(binary);
    crate::shell_env::apply_gui_env(&mut command);
    if kind == Kind::Codex {
        command.arg("app-server");
    } else {
        command.args([
            "--print",
            "--verbose",
            "--no-session-persistence",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--strict-mcp-config",
            "--mcp-config",
            "{\"mcpServers\":{}}",
            "--settings",
            "{\"disableAllHooks\":true}",
        ]);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    process::isolate(&mut command);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let _registration = process::register(child.id());
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (tx, rx) = mpsc::sync_channel(8);
    let reader = thread::spawn(move || loop {
        let mut line = Vec::new();
        match stdout
            .by_ref()
            .take((CATALOG_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > CATALOG_BYTES => break,
            Ok(_) => {
                if tx.send(line).is_err() {
                    break;
                }
            }
        }
    });
    let result = (|| {
        if kind == Kind::Codex {
            send(
                &mut stdin,
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"vorkspace_native_catalog","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}}),
            )?;
        } else {
            send(
                &mut stdin,
                json!({"type":"control_request","request_id":"init-models","request":{"subtype":"initialize"}}),
            )?;
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut request_deadline = Instant::now() + Duration::from_secs(12);
        let mut catalog_rows = Vec::new();
        let mut cursors = std::collections::HashSet::new();
        let mut claude_asked = false;
        loop {
            let receive_deadline = if kind == Kind::Codex {
                deadline.min(request_deadline)
            } else {
                deadline
            };
            let line = rx
                .recv_timeout(receive_deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| format!("{} model discovery timed out or exited", kind.label()))?;
            let Ok(mut v) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            if kind == Kind::Codex {
                if v.get("method").is_some() && v.get("id").is_some() {
                    if v["method"] == "currentTime/read" {
                        send(
                            &mut stdin,
                            json!({"id":v["id"],"result":{"currentTimeAt":crate::time::now_ms()/1000}}),
                        )?;
                    } else {
                        send(
                            &mut stdin,
                            json!({"id":v["id"],"error":{"code":-32601,"message":"Unsupported method"}}),
                        )?;
                    }
                    continue;
                }
                if v["id"] == 1 {
                    if v.get("error").is_some_and(|error| !error.is_null()) {
                        return Err(v["error"]["message"]
                            .as_str()
                            .unwrap_or("Codex initialization failed")
                            .to_owned());
                    }
                    send(&mut stdin, json!({"method":"initialized"}))?;
                    send(
                        &mut stdin,
                        json!({"id":2,"method":"model/list","params":{"limit":100}}),
                    )?;
                    request_deadline = Instant::now() + Duration::from_secs(12);
                }
                if v["id"] == 2 {
                    if v.get("error").is_some_and(|error| !error.is_null()) {
                        return Err(v["error"].to_string());
                    }
                    catalog_rows.extend(
                        v["result"]["data"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .cloned(),
                    );
                    if let Some(cursor) =
                        v["result"]["nextCursor"].as_str().filter(|s| !s.is_empty())
                    {
                        if !cursors.insert(cursor.to_owned()) {
                            return Err("Codex model catalog repeated a page cursor".into());
                        }
                        send(
                            &mut stdin,
                            json!({"id":2,"method":"model/list","params":{"limit":100,"cursor":cursor}}),
                        )?;
                        request_deadline = Instant::now() + Duration::from_secs(12);
                        continue;
                    }
                    v["result"]["data"] = catalog_rows.into();
                    return Ok(v);
                }
            } else {
                let initialized = v["response"]["request_id"] == "init-models"
                    && v["response"]["subtype"] == "success"
                    || v["type"] == "system"
                        && matches!(v["subtype"].as_str(), Some("init" | "initialized"));
                if initialized && !claude_asked {
                    claude_asked = true;
                    send(
                        &mut stdin,
                        json!({"type":"control_request","request_id":"list-models","request":{"subtype":"list_models"}}),
                    )?;
                }
                if v["response"]["request_id"] == "list-models" {
                    if v["response"]["subtype"] != "success" {
                        return Err(v["response"]["error"]
                            .as_str()
                            .unwrap_or("Claude model discovery failed")
                            .into());
                    }
                    return Ok(v);
                }
            }
        }
    })();
    let _ = process::terminate(&mut child, &_registration);
    drop(rx);
    let _ = reader.join();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_model_name_becomes_a_real_id_or_lists_the_choices() {
        let models = [
            ("gpt-6.1-terra", "GPT-6.1 Terra"),
            ("gpt-6-luna", "GPT-6-Luna"),
            ("gpt-5.6-luna", "GPT-5.6-Luna"),
        ]
        .map(|(id, name)| (id.to_owned(), name.to_owned()));
        let resolve = |own, asked| resolve_model(&models, own, asked);
        assert_eq!(resolve(None, "gpt-5.6-luna").unwrap(), "gpt-5.6-luna");
        assert_eq!(resolve(None, "GPT 6 Luna").unwrap(), "gpt-6-luna");
        assert_eq!(resolve(None, "terra").unwrap(), "gpt-6.1-terra");
        assert_eq!(resolve(Some("gpt-6-luna"), "luna").unwrap(), "gpt-6-luna");
        let unclear = resolve(Some("gpt-6.1-terra"), "luna").unwrap_err();
        assert!(unclear.contains("gpt-6-luna, gpt-5.6-luna"), "{unclear}");
        assert!(!unclear.contains("terra"), "{unclear}");
        for unknown in ["sol", " "] {
            assert!(resolve(None, unknown)
                .unwrap_err()
                .contains("gpt-6.1-terra"));
        }
    }

    #[test]
    fn omp_catalog_keeps_the_upstream_provider_in_model_ids() {
        let rows = omp_models(
            &json!({"models":[{"provider":"openai","id":"same","name":"A","reasoning":true},{"provider":"anthropic","id":"same","name":"B"}]}),
        );
        assert_eq!(rows[0].id, "openai/same");
        assert_eq!(rows[1].id, "anthropic/same");
        assert!(rows[0].efforts.contains(&"xhigh".into()));
        assert!(rows[1].efforts.is_empty());
        assert!(rows.iter().all(|m| m.fast));
    }
}
