use napi_derive::napi;
use sproutg_core::{command, wal};

#[napi]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[napi]
pub fn execute(operation: String, data: String) -> napi::Result<String> {
    command(&operation, &data).map_err(napi::Error::from_reason)
}

#[napi]
pub fn checksum(payload: String) -> String {
    wal::checksum(&payload)
}

#[napi]
pub fn commit(path: String, payload: String, checksum: String) -> napi::Result<()> {
    wal::commit(std::path::Path::new(&path), &payload, &checksum)
        .map_err(|error| napi::Error::from_reason(format!("WAL: {error}")))
}
