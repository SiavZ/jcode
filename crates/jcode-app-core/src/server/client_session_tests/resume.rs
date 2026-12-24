// Purpose: Supply runtime directory isolation and paired writers to live and restored attachment scenarios.
// Invariants: Return the original runtime override for restoration and keep the peer stream alive during replay.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/parked_wait.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/session_mcp.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session_tests/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/attach_without_local_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/busy_existing_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/different_client_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/live_events_before_history.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/multiple_live_attach.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/reconnect_takeover_with_history.rs
// └── crates/jcode-app-core/src/server/client_session_tests/resume/same_client_takeover.rs
use super::*;
use crate::transport::WriteHalf;
use anyhow::{Result, anyhow};

fn setup_runtime_dir() -> Result<(tempfile::TempDir, Option<std::ffi::OsString>)> {
    let runtime = tempfile::TempDir::new().map_err(|e| anyhow!(e))?;
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", runtime.path());
    Ok((runtime, prev_runtime))
}

fn restore_runtime_dir(prev_runtime: Option<std::ffi::OsString>) {
    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }
}

fn test_writer() -> Result<(Arc<Mutex<WriteHalf>>, crate::transport::Stream)> {
    let (stream_a, stream_b) = crate::transport::stream_pair().map_err(|e| anyhow!(e))?;
    let (_reader, writer_half) = stream_a.into_split();
    Ok((Arc::new(Mutex::new(writer_half)), stream_b))
}

include!("resume/multiple_live_attach.rs");
include!("resume/busy_existing_attach.rs");
include!("resume/reconnect_takeover_with_history.rs");
include!("resume/attach_without_local_history.rs");
include!("resume/different_client_attach.rs");
include!("resume/live_events_before_history.rs");
include!("resume/same_client_takeover.rs");

#[path = "resume/session_mcp.rs"]
mod session_mcp;

#[path = "resume/parked_wait.rs"]
mod parked_wait;
