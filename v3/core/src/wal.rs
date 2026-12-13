//! The JSON bytes retain the Desktop 2.x field order and number spelling.
//! No removal of the live generation on a failed rename.
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn checksum(payload: &str) -> String {
    format!("{:x}", Sha256::digest(payload.as_bytes()))
}

fn suffix(path: &Path, tail: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(tail);
    PathBuf::from(name)
}

fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut file;
    let temp = loop {
        let name = suffix(
            path,
            &format!(
                ".{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
        );
        match OpenOptions::new().create_new(true).write(true).open(&name) {
            Ok(handle) => {
                file = handle;
                break name;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn valid_previous(bytes: &[u8]) -> bool {
    let Ok(data) = std::str::from_utf8(bytes) else {
        return false;
    };
    // Both Windows versions append checksum as the last member, over the
    // exact compact JSON that preceded it. Never re-encode floating points.
    let Some((prefix, tail)) = data.rsplit_once(",\"checksum\":\"") else {
        return false;
    };
    let Some(digest) = tail.strip_suffix("\"}") else {
        return false;
    };
    if !digest.eq_ignore_ascii_case(&checksum(&format!("{prefix}}}"))) {
        return false;
    }
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    doc["schemaVersion"] == 1
        && doc["revision"]
            .as_u64()
            .is_some_and(|x| (1..=9_007_199_254_740_991).contains(&x))
        && doc["completedIds"].is_array()
        && doc["items"].is_array()
}

pub fn commit(path: &Path, payload: &str, digest: &str) -> io::Result<()> {
    let Some(prefix) = payload.strip_suffix('}') else {
        return Err(io::Error::other("Invalid WAL envelope"));
    };
    if digest != checksum(payload) {
        return Err(io::Error::other("WAL checksum mismatch"));
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?
    }
    match fs::read(path) {
        Ok(bytes) if valid_previous(&bytes) => replace(&suffix(path, ".bak"), &bytes)?,
        Ok(_) => {} // Keep a known good backup on recovery.
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let bytes = format!("{prefix},\"checksum\":\"{digest}\"}}");
    replace(path, bytes.as_bytes())?;
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}
