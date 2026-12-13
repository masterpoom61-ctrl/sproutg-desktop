use crate::{queue, values::*};
use serde_json::{json, Value as V};
use std::collections::BTreeSet;

// A 2.4 receipt is proof of the operation, not a live read. The server
// hashes [writer, writeId, target, column, value] and rejects collisions.
// Keep the stricter "decide" API for protocols with a fresh observation.
fn receipt(input: &V) -> &'static str {
    let item = &input["item"];
    let result = &input["result"];
    if result["ok"] != true || item["id"] != result["writeId"] || !item["id"].is_string() {
        return "unknown";
    }
    let Some(action) = item["action"].as_str() else {
        return "unknown";
    };
    let Some(updates) = item["payload"]["updates"].as_object() else {
        return "unknown";
    };
    if updates.is_empty() {
        return "unknown";
    }
    if let Some(row) = result.get("requestedRow") {
        if number(row) != number(&item["payload"]["row"]) {
            return "conflict";
        }
    }
    let sent = &input["sent"];
    let applied = &result["applied"];
    if !applied.is_null() && !applied.is_object() {
        return "conflict";
    }
    let mut skipped = BTreeSet::new();
    if let Some(cols) = result.get("supersededColumns") {
        let Some(cols) = cols.as_array() else {
            return "conflict";
        };
        for col in cols {
            let Some(name) = col.as_str() else {
                return "conflict";
            };
            if !skipped.insert(name) || applied.get(name).is_some() || sent.get(name).is_none() {
                return "conflict";
            }
        }
    }
    if let Some(fields) = applied.as_object() {
        for (col, value) in fields {
            let Some(expected) = sent.get(col) else {
                return "conflict";
            };
            if value.is_object() || value.is_array() || value.is_null() {
                return "conflict";
            }
            let original = canonical(action, col, expected);
            if original.is_none() || original != canonical(action, col, value) {
                return "conflict";
            }
        }
    }
    for (col, value) in updates {
        if sent.get(col) != Some(value) {
            return "conflict";
        }
        if !skipped.contains(col.as_str()) && applied.get(col).is_none() {
            return "unknown";
        }
    }
    "accepted"
}

pub fn command(operation: &str, raw: &str) -> Result<String, String> {
    let data: V = serde_json::from_str(raw)
        .map_err(|e| format!("Invalid request at {}:{}", e.line(), e.column()))?;
    let action = data["action"].as_str().unwrap_or("");
    let out = match operation {
        "bridge" => crate::bridge::policy(&data),
        "scoreKey" => json!(crate::score::key(&data)),
        "score" => crate::score::apply(&data),
        "normalize" => normalize(action, &data["payload"]).unwrap_or(V::Null),
        "identity" => identity(&data),
        "updates" => updates(&data).unwrap_or(V::Null),
        "expense" => json!(expense(&text(&data))),
        "target" => json!(queue::key(action, &data["payload"])),
        "plan" => queue::plan(&data),
        "enqueue" => queue::enqueue(&data),
        "retry" => queue::retry(&data),
        "sequence" => queue::sequence(&data),
        "partition" => queue::partition(&data),
        "failure" => queue::failure(&data),
        "receipt" => json!(receipt(&data)),
        _ => return Err(format!("Unknown SproutG operation {operation}")),
    };
    Ok(out.to_string())
}
