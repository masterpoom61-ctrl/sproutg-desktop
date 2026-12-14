//! Best-effort, one-time import of the scoped MCC tab strip from the old UI.
//! Chromium owns its database, so all LevelDB recovery is confined to a
//! temporary copy. Never open the Google partition or enumerate stored keys.
use crate::{s, V};
use rusty_leveldb::{Options, DB};
use serde_json::json;
use std::fs;
use std::path::Path;

fn key(endpoint: &str) -> Vec<u8> {
    format!(
        "_file://\0\u{1}mcc:profileTabs:v3:{}",
        sproutg_core::wal::checksum(endpoint)
    )
    .into_bytes()
}
fn decode(bytes: &[u8]) -> Option<V> {
    let (encoding, value) = bytes.split_first()?;
    let text = match *encoding {
        0 if value.len() % 2 == 0 => String::from_utf16(
            &value
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                .collect::<Vec<_>>(),
        )
        .ok()?,
        1 => value.iter().map(|b| char::from(*b)).collect(),
        _ => return None,
    };
    let rows: Vec<V> = serde_json::from_str(&text).ok()?;
    Some(V::Array(
        rows.into_iter()
            .filter_map(|row| {
                let name = s(&row["profileName"]).trim();
                if name.is_empty() || name.len() > 1024 {
                    return None;
                }
                Some(
                    json!({"profileName":name,"profileRow":row["profileRow"].as_u64(),
         "lastAccount":s(&row["lastAccount"]).chars().take(100).collect::<String>(),
         "lastUsed":row["lastUsed"].as_u64().unwrap_or_default()}),
                )
            })
            .take(30)
            .collect(),
    ))
}
pub fn import(home: &Path, endpoint: &str) -> Option<V> {
    if endpoint.is_empty() {
        return None;
    }
    let location = home.join("Local Storage").join("leveldb");
    if !location.join("CURRENT").is_file() || location.symlink_metadata().ok()?.is_symlink() {
        return None;
    }
    let scratch = tempfile::Builder::new()
        .prefix("tabs-")
        .tempdir_in(home.join("tauri-v1"))
        .ok()?;
    let mut budget = 64 * 1024 * 1024u64;
    for file in fs::read_dir(location).ok()?.flatten() {
        if !file.file_type().ok()?.is_file() {
            continue;
        }
        let filename = file.file_name();
        let name = filename.to_str()?;
        if name != "CURRENT"
            && !name.starts_with("MANIFEST-")
            && ![".log", ".ldb", ".sst"].iter().any(|e| name.ends_with(e))
        {
            continue;
        }
        budget = budget.checked_sub(file.metadata().ok()?.len())?;
        fs::copy(file.path(), scratch.path().join(name)).ok()?;
    }
    let mut db = DB::open(
        scratch.path(),
        Options {
            create_if_missing: false,
            paranoid_checks: true,
            ..Default::default()
        },
    )
    .ok()?;
    let data = db.get(&key(endpoint))?;
    decode(data.as_ref())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imports_only_active_endpoint_and_navigation() {
        let dir = tempfile::tempdir().unwrap();
        let dbdir = dir.path().join("Local Storage").join("leveldb");
        fs::create_dir_all(&dbdir).unwrap();
        fs::create_dir_all(dir.path().join("tauri-v1")).unwrap();
        let mut bytes = vec![0];
        let value =
            json!([{"profileName":"Группа 1","lastAccount":"06","rows":["private"]}]).to_string();
        bytes.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
        {
            let mut db = DB::open(dbdir, Default::default()).unwrap();
            db.put(&key("sample"), &bytes).unwrap();
            db.flush().unwrap();
            db.close().unwrap();
        }
        let nav = import(dir.path(), "sample").unwrap();
        assert_eq!(nav[0]["profileName"], "Группа 1");
        assert_eq!(nav[0]["lastAccount"], "06");
        assert!(nav[0].get("rows").is_none());
        assert!(import(dir.path(), "other").is_none());
        assert_eq!(
            fs::read_dir(dir.path().join("tauri-v1")).unwrap().count(),
            0
        );
    }
}
