// Purpose: Check turn-end hook delivery for real and intentionally empty replies.
// Invariants: Use an isolated Unix hook and exclude quiet replies from completion notifications.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_loops_tests/turn_end.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: sh [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// A deliberate empty reply fires no `turn_end` hook; a real turn does.
#[cfg(unix)]
#[tokio::test]
async fn deliberate_empty_reply_fires_no_turn_end_hook() {
    use std::os::unix::fs::PermissionsExt;
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    let previous_hook = jcode_env::var_os("JCODE_HOOK_TURN_END");
    crate::env::set_var("JCODE_HOME", home.path());
    let record = home.path().join("turn_end.log");
    let script = home.path().join("turn_end.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$JCODE_HOOK_SESSION_ID\" >> '{}'\n",
            record.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    crate::env::set_var("JCODE_HOOK_TURN_END", &script);
    crate::config::Config::invalidate_cache();
    let provider = RecordingProvider {
        no_reply_turns: 1,
        ..Default::default()
    };
    let mut agent = Agent::new_with_initial_working_dir(
        Arc::new(provider),
        crate::tool::Registry::empty(),
        home.path().to_str(),
    );
    for prompt in ["provider wake", "user prompt"] {
        let (tx, _rx) = mpsc::unbounded_channel();
        agent
            .run_once_streaming_mpsc(prompt, vec![], None, tx)
            .await
            .unwrap();
    }
    // The hook env var is process-wide, so count only this agent's turns.
    let session_id = agent.session_id().to_string();
    let count = || {
        std::fs::read_to_string(&record)
            .map(|data| data.lines().filter(|line| *line == session_id).count())
            .unwrap_or(0)
    };
    for _ in 0..100 {
        if count() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let lines = count();
    match previous_hook {
        Some(value) => crate::env::set_var("JCODE_HOOK_TURN_END", value),
        None => crate::env::remove_var("JCODE_HOOK_TURN_END"),
    }
    assert_eq!(lines, 1, "only the real turn fires turn_end");
}
