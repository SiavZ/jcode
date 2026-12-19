// Purpose: Expose overlay-aware environment reads, changes, directory lookup and child command construction.
// Invariants: Re-export the shared environment implementation so callers see the same process-local overrides.
// Outbound module/file tree:
// crates/jcode-core/src/env.rs
// └── crates/jcode-env/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-core/src/env.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-env/src/tests.rs
// ├── crates/jcode-storage/src/active_pids/tests.rs
// ├── crates/jcode-storage/src/env_file_tests.rs
// └── crates/jcode-storage/src/session_lease.rs
//! jcode's environment access. See [`jcode_env`]: mutations go to an
//! in-process overlay rather than the real (unsafe to mutate) process env.
pub use jcode_env::{
    EnvVarGuard, apply, apply_tokio, cache_dir, command, config_dir, data_dir, home_dir,
    overlay_entries, remove_var, set_var, tokio_command, var, var_os, vars, vars_os,
};
