// Purpose: Scope temporary credential paths and runtime mode overrides for completion tests.
// Invariants: Restore the prior environment value or remove the temporary key when the guard drops.
// Outbound module/file tree:
// crates/jcode-base/src/sidecar_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/sidecar_part_01_tests.rs
// ├── crates/jcode-base/src/sidecar_part_02_tests.rs
// └── crates/jcode-env/src/lib.rs
use super::response_helpers::*;
use super::*;
use std::ffi::OsString;

struct EnvVarGuard {
    key: &'static str,
    previous: Option<OsString>,
}

impl EnvVarGuard {
    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, previous }
    }

    fn unset(key: &'static str) -> Self {
        let previous = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, previous }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var(self.key, previous);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[path = "sidecar_part_02_tests.rs"]
mod providers;
#[path = "sidecar_part_01_tests.rs"]
mod responses;
