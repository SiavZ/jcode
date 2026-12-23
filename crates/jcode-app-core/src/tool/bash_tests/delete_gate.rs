// Purpose: Exercise refused home deletion, justified temporary deletes and ordinary commands through the shell tool.
// Invariants: Refuse unsafe operations before spawn even through indirect dispatch.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_tests/delete_gate.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash_destructive_gate.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
//!
//! The unit-level policy is covered in jcode-command-risk. These tests pin the
//! wiring: that the gate actually sits in the bash tool's execute path, that it
//! refuses before spawning a process, and that it does not disturb normal work.

use super::*;

fn gate_ctx(working_dir: &str) -> ToolContext {
    ToolContext {
        session_id: "gate-test".to_string(),
        message_id: "m".to_string(),
        tool_call_id: "c".to_string(),
        working_dir: Some(std::path::PathBuf::from(working_dir)),
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

#[tokio::test]
async fn bash_refuses_to_delete_the_home_directory() {
    let _env = crate::storage::lock_test_env();
    // The #604 incident, at the real tool boundary.
    let temp = tempfile::tempdir().expect("temp home");
    let home = temp.path().to_string_lossy().to_string();
    let previous = jcode_env::var("HOME").ok();
    // SAFETY: single-threaded test setup; restored below.
    jcode_env::set_var("HOME", &home);

    let canary = temp.path().join("precious.txt");
    std::fs::write(&canary, "user data").expect("write canary");

    let result = BashTool::new()
        .execute(
            serde_json::json!({ "command": format!("rm -rf {home}") }),
            gate_ctx("/tmp"),
        )
        .await;

    match previous {
        Some(value) => jcode_env::set_var("HOME", value),
        None => jcode_env::remove_var("HOME"),
    }

    let error = result.expect_err("deleting HOME must be refused");
    assert!(
        error.to_string().contains("blocked"),
        "expected an outright block, got: {error}"
    );
    assert!(
        canary.exists(),
        "the gate must refuse before the process runs; the file was deleted"
    );
}

#[tokio::test]
async fn bash_holds_a_risky_delete_until_justified_then_runs_it() {
    let _env = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let workdir = temp.path().join("work");
    let target = temp.path().join("outside");
    std::fs::create_dir_all(&workdir).expect("workdir");
    std::fs::create_dir_all(&target).expect("target");
    std::fs::write(target.join("f.txt"), "x").expect("file");

    // Temp paths are deliberately low risk. Use a shell-expanded target to
    // exercise Confirm for a target the static assessor cannot resolve.
    let command = format!(
        "fixture_target=\"{}\"; rm -rf \"$fixture_target\"/* && rmdir \"$fixture_target\"",
        target.display()
    );
    let tool = BashTool::new();

    // First attempt: no justification, so it is held.
    let held = tool
        .execute(
            serde_json::json!({ "command": command }),
            gate_ctx(workdir.to_str().expect("utf8")),
        )
        .await
        .expect_err("first attempt should be held");
    assert!(held.to_string().contains("justification"), "{held}");
    assert!(target.exists(), "nothing should have been deleted yet");

    // A blind retry is held identically: repetition is not consent.
    let retried = tool
        .execute(
            serde_json::json!({ "command": command }),
            gate_ctx(workdir.to_str().expect("utf8")),
        )
        .await
        .expect_err("a blind retry should still be held");
    assert!(retried.to_string().contains("justification"));
    assert!(target.exists());

    // With a real justification it proceeds.
    tool.execute(
        serde_json::json!({
            "command": command,
            "justification": "The user asked me to remove the outside/ fixture \
                              directory they created earlier in this session.",
        }),
        gate_ctx(workdir.to_str().expect("utf8")),
    )
    .await
    .expect("a justified command should run");
    assert!(!target.exists(), "the justified delete should have run");
}

#[tokio::test]
async fn bash_does_not_interfere_with_ordinary_commands() {
    let _env = crate::storage::lock_test_env();
    // If the gate fires on routine work it will be worked around, so this is a
    // load-bearing test, not a formality.
    let temp = tempfile::tempdir().expect("temp dir");
    let workdir = temp.path().to_str().expect("utf8");
    std::fs::create_dir_all(temp.path().join("build")).expect("build dir");

    for command in ["echo hello", "rm -rf build", "ls -la"] {
        BashTool::new()
            .execute(serde_json::json!({ "command": command }), gate_ctx(workdir))
            .await
            .unwrap_or_else(|e| panic!("{command:?} should run untouched: {e}"));
    }
}

#[tokio::test]
async fn indirect_dispatch_paths_cannot_bypass_the_gate() {
    let _env = crate::storage::lock_test_env();
    // batch, and every other caller, dispatch through Tool::execute rather than
    // reimplementing it, so the gate lives at the only chokepoint. Assert that
    // directly: calling execute for a background job (the one path that returns
    // early) is still gated.
    let temp = tempfile::tempdir().expect("temp home");
    let home = temp.path().to_string_lossy().to_string();
    let previous = jcode_env::var("HOME").ok();
    // SAFETY: single-threaded test setup; restored below.
    jcode_env::set_var("HOME", &home);
    let canary = temp.path().join("precious.txt");
    std::fs::write(&canary, "user data").expect("canary");

    let result = BashTool::new()
        .execute(
            serde_json::json!({
                "command": format!("rm -rf {home}"),
                "run_in_background": true,
            }),
            gate_ctx("/tmp"),
        )
        .await;

    match previous {
        Some(value) => jcode_env::set_var("HOME", value),
        None => jcode_env::remove_var("HOME"),
    }

    assert!(
        result.is_err(),
        "background dispatch must be gated too, not just foreground"
    );
    assert!(canary.exists(), "the file must survive a backgrounded call");
}
