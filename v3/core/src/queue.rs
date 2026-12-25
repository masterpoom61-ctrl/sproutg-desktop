//! Queue decisions operate on immutable snapshots. Only the Electron adapter
//! holds timers, IPC callbacks and references to in-flight JS objects.
use crate::values::{clean, identity, list, logical_key, number};
use serde_json::{json, Value as V};
use std::collections::{HashMap, HashSet};

pub fn key(action: &str, p: &V) -> String {
    let id = identity(&p["identity"]);
    let parts = match action {
        "mcc.updateProfileName" => json!([clean(&p["oldProfileName"])]),
        "mcc.toggleProfileDeleted" => json!([clean(&p["profileName"])]),
        "pack.create" | "pack.mark" => json!([p["id"], p["name"]]),
        "company.addRow" => json!([clean(&p["values"][0])]),
        "pass.updateCell" => {
            let col = clean(&p["col"]).to_uppercase();
            match p["identity"].get("expectedValue") {
                Some(v) => json!(["expected", col, clean(v)]),
                None => json!(["row", col, p["row"]]),
            }
        }
        _ => {
            let extra = if action == "o1.setNumber" {
                clean(&p["group"])
            } else {
                String::new()
            };
            if id["profileName"] == "" {
                json!(["row", p["row"], extra])
            } else {
                json!(["identity", id["profileName"], id["accountName"], extra])
            }
        }
    };
    format!("{action}:{parts}")
}

fn peer(a: &V, b: &V) -> bool {
    a["endpointKey"] == b["endpointKey"] && a["id"] != b["id"]
}
fn action(a: &V) -> &str {
    a["action"].as_str().unwrap_or("")
}
fn seq(a: &V) -> u64 {
    number(&a["seq"]).unwrap_or(0)
}
fn name(a: &V) -> &str {
    let p = &a["payload"];
    match action(a) {
        "mcc.updateProfileName" => &p["oldProfileName"],
        "mcc.toggleProfileDeleted" => &p["profileName"],
        "mcc.updateCells" | "mcc.toggleAccountDeleted" | "mcc.setUnderReviewBg" => {
            &p["identity"]["profileName"]
        }
        _ => &V::Null,
    }
    .as_str()
    .unwrap_or("")
}
fn precedes(older: &V, newer: &V) -> bool {
    if !peer(older, newer) || seq(older) >= seq(newer) {
        return false;
    }
    let old = &older["payload"];
    let next = &newer["payload"];
    if action(older) == "pass.updateCell" && action(newer) == "pass.updateCell" {
        return old["col"] == next["col"] && old["value"] == next["identity"]["expectedValue"];
    }
    let profile = name(newer);
    !profile.is_empty()
        && ((action(older) == "mcc.updateProfileName" && old["value"] == profile)
            || (action(newer) == "mcc.updateProfileName" && name(older) == profile))
}

/// Dependencies are strictly increasing in sequence. A forward pass suffices
/// for transitive locking and selecting the descendants of archived operations.
pub fn plan(input: &V) -> V {
    let mut items: Vec<_> = list(&input["items"]).iter().collect();
    items.sort_by_key(|x| seq(x));
    let mut selected: HashSet<&str> = list(&input["seeds"]).iter().filter_map(V::as_str).collect();
    let inflight: HashSet<&str> = list(&input["inflight"])
        .iter()
        .filter_map(V::as_str)
        .collect();
    let mut deps = Vec::new();
    let mut blocked = Vec::new();
    let mut ready = Vec::new();
    let mut due: Option<u64> = None;
    let now = number(&input["now"]).unwrap_or(0);
    let mut times: HashMap<&str, u64> = HashMap::new();
    let mut prior: Vec<&V> = vec![];
    let has_rename = items.iter().any(|x| action(x) == "mcc.updateProfileName");
    for item in &items {
        let id = item["id"].as_str().unwrap_or("");
        let mut when = number(&item["nextAttemptAt"]).unwrap_or(0);
        let mut parents = vec![];
        if action(item).starts_with("mcc.") || action(item) == "pass.updateCell" {
            for old in &prior {
                if precedes(old, item) {
                    let parent = old["id"].as_str().unwrap_or("");
                    parents.push(parent);
                    if selected.contains(parent) {
                        selected.insert(id);
                    }
                    when = when.max(*times.get(parent).unwrap_or(&0));
                }
            }
            if matches!(action(item), "mcc.updateProfileName" | "pass.updateCell")
                || (!name(item).is_empty() && has_rename)
            {
                prior.push(item);
            }
        }
        times.insert(id, when);
        if !parents.is_empty() {
            deps.push((id, parents))
        }
        if input.get("seeds").is_none() && item["blocked"] == true {
            selected.insert(id);
        }
        if selected.contains(id) {
            blocked.push(id);
            continue;
        }
        if item["endpointKey"] != input["endpoint"] || inflight.contains(id) {
            continue;
        }
        due = Some(due.unwrap_or(when).min(when));
        if when <= now && ready.len() < 80 {
            ready.push(id)
        }
    }
    json!({"blocked":blocked,"ready":ready,"nextAt":due,"dependencies":deps})
}

fn overlap(older: &V, newer: &V) -> bool {
    peer(older, newer)
        && action(older) == action(newer)
        && seq(older) < seq(newer)
        && key(action(older), &older["payload"]) == key(action(newer), &newer["payload"])
}
fn pruned(old: &V, new: &V) -> Option<V> {
    if old["kind"] != "cells" {
        return (!matches!(action(old), "company.addRow" | "mcc.updateProfileName"))
            .then_some(V::Null);
    }
    let mut kept = old["payload"]["updates"].as_object()?.clone();
    kept.retain(|col, _| new["payload"]["updates"].get(col).is_none());
    if kept.len() == old["payload"]["updates"].as_object()?.len() {
        return None;
    }
    Some(if kept.is_empty() {
        V::Null
    } else {
        V::Object(kept)
    })
}
pub fn enqueue(input: &V) -> V {
    let mut new = input["item"].clone();
    let mut items: Vec<_> = list(&input["items"])
        .iter()
        .filter(|x| peer(x, &new) && seq(x) < seq(&new) && action(x) == action(&new))
        .collect();
    items.sort_by_key(|x| seq(x));
    if action(&new) == "pass.updateCell" {
        for old in &items {
            let p = &old["payload"];
            if p["col"] == new["payload"]["col"]
                && p["identity"]["expectedValue"] == new["payload"]["identity"]["expectedValue"]
            {
                new["payload"]["identity"]["expectedValue"] = p["value"].clone();
            }
        }
    }
    let mut changes = vec![];
    for old in items {
        if list(&input["inflight"]).contains(&old["id"]) || !overlap(old, &new) {
            continue;
        }
        if let Some(fields) = pruned(old, &new) {
            changes.push((&old["id"], fields));
        }
    }
    json!({"expectedValue":new["payload"]["identity"]["expectedValue"],"changes":changes})
}
pub fn retry(input: &V) -> V {
    let mut old = input["item"].clone();
    for new in list(&input["items"]) {
        if overlap(&old, new) {
            if let Some(fields) = pruned(&old, new) {
                if fields.is_null() {
                    return V::Null;
                }
                old["payload"]["updates"] = fields;
            }
        }
    }
    if old["kind"] == "cells" {
        old["payload"]["updates"].take()
    } else {
        json!(true)
    }
}

pub fn partition(input: &V) -> V {
    let mut identities = HashSet::new();
    let mut sizes = Vec::new();
    let mut size = 0;
    let mut writer = &V::Null;
    let limit = number(&input["limit"]).unwrap_or(4).max(1);
    for group in list(&input["groups"]) {
        let key = logical_key(action(input), &identity(&group["identity"]));
        if size != 0
            && (size >= limit
                || writer != &group["writer"]
                || key.as_ref().is_some_and(|k| identities.contains(k)))
        {
            sizes.push(size);
            size = 0;
            identities.clear();
        }
        if let Some(k) = key {
            identities.insert(k);
        }
        writer = &group["writer"];
        size += 1;
    }
    if size > 0 {
        sizes.push(size);
    }
    json!(sizes)
}

pub fn failure(input: &V) -> V {
    let code = clean(&input["code"]).to_ascii_uppercase();
    let msg = clean(&input["error"]).to_lowercase();
    let permanent = matches!(
        code.as_str(),
        "BAD_ROW"
            | "BAD_COL"
            | "BAD_DATE"
            | "BAD_WRITE"
            | "SHEET_WRITE_REJECTED"
            | "VALIDATION_FAILED"
            | "NO_UPDATES"
            | "SHEET_EMPTY"
            | "IDENTITY_COLUMN_PROTECTED"
            | "COMPANY_SHEET_FULL"
            | "COMPANY_TARGET_OCCUPIED"
            | "PASS_WRITE_SUPERSEDED_EXTERNALLY"
            | "PASS_WRITE_OUTCOME_UNCERTAIN"
            | "MCC_RENAME_TARGET_EXISTS"
            | "MCC_RENAME_OUTCOME_UNCERTAIN"
            | "PARTIAL_WRITE"
            | "WRITE_TARGET_UNCERTAIN"
    ) || ["NOT_FOUND", "AMBIGUOUS", "CONFLICT", "REQUIRED"]
        .iter()
        .any(|tag| code == *tag || code.ends_with(&format!("_{tag}")))
        || [
            "bad row",
            "bad col",
            "bad date",
            "not found",
            "duplicate",
            "дубли",
            "не найден",
            "некоррект",
            "unknown action",
            "no updates",
        ]
        .iter()
        .any(|part| msg.contains(part));
    let attempts = number(&input["attempts"]).unwrap_or(1).max(1);
    let delay = if permanent {
        300_000
    } else if attempts <= 2 {
        900 * attempts
    } else {
        (5000 << (attempts - 3).min(4)).min(60_000)
    };
    json!({"blocked":permanent,"delay":delay})
}

pub fn sequence(data: &V) -> V {
    let max = list(&data["completedIds"])
        .iter()
        .filter_map(|id| {
            let (time, seq) = id.as_str()?.strip_prefix("write-")?.split_once('-')?;
            time.parse::<u64>().ok()?;
            seq.parse::<u64>()
                .ok()
                .filter(|x| *x <= 9_007_199_254_740_991)
        })
        .max()
        .unwrap_or(0);
    json!(max.max(number(&data["lastSequence"]).unwrap_or(0)))
}
