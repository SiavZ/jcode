// Purpose: Register session test groups and scope environment changes to guarded fixtures.
// Invariants: Serialize environment mutation and restore the prior value or absence on drop.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/mod.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/session_tests/compaction_elision.rs
// ├── crates/jcode-base/src/session_tests/export_sharing.rs
// ├── crates/jcode-base/src/session_tests/tool_image_decay.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/session_tests/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/session_tests/cases/startup.rs
// ├── crates/jcode-base/src/session_tests/cases_additional_tests.rs
// ├── crates/jcode-base/src/session_tests/compaction_elision.rs
// ├── crates/jcode-base/src/session_tests/provider_identity_tests.rs
// ├── crates/jcode-base/src/session_tests/reasoning_render_tests.rs
// └── crates/jcode-base/src/session_tests/tool_image_decay.rs
use super::*;
use std::ffi::OsString;

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvVarGuard {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }

    fn remove(key: &'static str) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::remove_var(key);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.prev {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

mod cases;

#[path = "tool_image_decay.rs"]
mod tool_image_decay;

mod compaction_elision;
mod export_sharing;
