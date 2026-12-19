// Purpose: Convert native environment values to Unicode for single-key reads and iteration.
// Invariants: Report missing and non-Unicode values separately for var. Skip unrepresentable keys or values in vars.
// Outbound module/file tree:
// crates/jcode-env/src/unicode.rs
// ├── crates/jcode-env/src/overlay.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-env/src/unicode.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-env/src/tests.rs
use super::overlay::{var_os, vars_os};
use std::env::VarError;
use std::ffi::OsStr;

/// Overlay-aware `std::env::var`.
pub fn var<K: AsRef<OsStr>>(key: K) -> Result<String, VarError> {
    match var_os(key) {
        Some(value) => value.into_string().map_err(VarError::NotUnicode),
        None => Err(VarError::NotPresent),
    }
}

/// Overlay-visible Unicode environment. Use [`vars_os`] to include non-Unicode entries.
pub fn vars() -> std::vec::IntoIter<(String, String)> {
    vars_os()
        .filter_map(|(k, v)| match (k.into_string(), v.into_string()) {
            (Ok(k), Ok(v)) => Some((k, v)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .into_iter()
}
