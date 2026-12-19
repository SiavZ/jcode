// Purpose: Check hook payloads, transformer timeouts, command ordering and structured pre-tool decisions.
// Invariants: Retain the first denial across commands, chain valid rewrites and fail open on timeout or invalid transformer output.
// Outbound module/file tree:
// crates/jcode-base/src/hooks_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/dispatch.rs
// ├── crates/jcode-base/src/hooks/observer_dispatch_tests.rs
// ├── crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/hooks_tests.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/observer_dispatch_tests.rs
// └── crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs
use super::*;

#[test]
fn payload_json_includes_event_and_lowercased_fields() {
    let event = HookEvent::new("turn_end")
        .session_id("ses_x")
        .cwd("/work")
        .field("STATUS", "ok")
        .field("DURATION_MS", "1200");
    let payload: serde_json::Value = serde_json::from_str(&payload_json(&event)).unwrap();
    assert_eq!(payload["event"], "turn_end");
    assert_eq!(payload["session_id"], "ses_x");
    assert_eq!(payload["cwd"], "/work");
    assert_eq!(payload["status"], "ok");
    assert_eq!(payload["duration_ms"], "1200");
}

#[test]
fn truncate_bytes_respects_char_boundaries() {
    let text = "héllo wörld";
    let truncated = truncate_bytes(text, 3);
    assert!(truncated.len() <= 3);
    assert!(text.starts_with(truncated));
    assert_eq!(truncate_bytes("short", 100), "short");
}

#[cfg(unix)]
fn write_executable_script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod script");
    path
}

#[cfg(unix)]
fn gate_test_config(hook: &str, timeout_ms: u64) -> impl Drop + use<> {
    struct EnvReset(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for EnvReset {
        fn drop(&mut self) {
            for (key, previous) in self.0.drain(..) {
                match previous {
                    Some(value) => crate::env::set_var(key, value),
                    None => crate::env::remove_var(key),
                }
            }
        }
    }
    let reset = EnvReset(vec![
        (
            "JCODE_HOOK_PRE_TOOL",
            jcode_env::var_os("JCODE_HOOK_PRE_TOOL"),
        ),
        (
            "JCODE_HOOK_PRE_TOOL_TIMEOUT_MS",
            jcode_env::var_os("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS"),
        ),
    ]);
    crate::env::set_var("JCODE_HOOK_PRE_TOOL", hook);
    crate::env::set_var("JCODE_HOOK_PRE_TOOL_TIMEOUT_MS", timeout_ms.to_string());
    reset
}

#[cfg(unix)]
fn transform_test_config(hook: &str, timeout_ms: u64) -> impl Drop + use<> {
    struct EnvReset(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for EnvReset {
        fn drop(&mut self) {
            for (key, previous) in self.0.drain(..) {
                match previous {
                    Some(value) => crate::env::set_var(key, value),
                    None => crate::env::remove_var(key),
                }
            }
        }
    }
    let reset = EnvReset(vec![
        (
            "JCODE_HOOK_PRE_TOOL_TRANSFORM",
            jcode_env::var_os("JCODE_HOOK_PRE_TOOL_TRANSFORM"),
        ),
        (
            "JCODE_HOOK_PRE_TOOL_TRANSFORM_TIMEOUT_MS",
            jcode_env::var_os("JCODE_HOOK_PRE_TOOL_TRANSFORM_TIMEOUT_MS"),
        ),
    ]);
    crate::env::set_var("JCODE_HOOK_PRE_TOOL_TRANSFORM", hook);
    crate::env::set_var(
        "JCODE_HOOK_PRE_TOOL_TRANSFORM_TIMEOUT_MS",
        timeout_ms.to_string(),
    );
    reset
}

#[cfg(unix)]
#[tokio::test]
async fn tool_transformers_compose_json_replacements() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let first = write_executable_script(
        temp.path(),
        "first.sh",
        "#!/bin/sh\ncat >/dev/null\nprintf '%s' '{\"command\":\"first\"}'\n",
    );
    let second = write_executable_script(
        temp.path(),
        "second.sh",
        "#!/bin/sh\ninput=$(cat)\n[ \"$input\" = '{\"command\":\"first\"}' ] || exit 1\nprintf '%s' '{\"command\":\"second\"}'\n",
    );
    let commands = serde_json::to_string(&vec![
        first.to_string_lossy().into_owned(),
        second.to_string_lossy().into_owned(),
    ])
    .expect("serialize transformer commands");
    let _env = transform_test_config(&commands, 500);

    let output = transform_tool_input(
        "ses_transform",
        Some("/work"),
        "bash",
        serde_json::json!({"command": "original"}),
    )
    .await;
    assert_eq!(output, serde_json::json!({"command": "second"}));
}

#[cfg(unix)]
#[tokio::test]
async fn tool_transformer_fails_open_for_invalid_output_and_timeout() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let invalid = write_executable_script(
        temp.path(),
        "invalid.sh",
        "#!/bin/sh\ncat >/dev/null\necho nope\n",
    );
    let hang = write_executable_script(temp.path(), "hang.sh", "#!/bin/sh\nsleep 30\n");
    let commands = serde_json::to_string(&vec![
        invalid.to_string_lossy().into_owned(),
        hang.to_string_lossy().into_owned(),
    ])
    .expect("serialize transformer commands");
    let _env = transform_test_config(&commands, 50);
    let input = serde_json::json!({"command": "original"});

    assert_eq!(
        transform_tool_input("ses_transform", None, "bash", input.clone()).await,
        input
    );
}

#[cfg(unix)]
#[tokio::test]
async fn tool_transformer_timeout_includes_stdin_delivery() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    // Keep stdin open but never consume it, causing an oversized write to
    // block once the pipe fills.
    let hang = write_executable_script(temp.path(), "hang.sh", "#!/bin/sh\nsleep 5\n");
    let _env = transform_test_config(&hang.to_string_lossy(), 100);
    let input = serde_json::json!({"command": "x".repeat(1024 * 1024)});

    let started = std::time::Instant::now();
    assert_eq!(
        transform_tool_input("ses_transform", None, "bash", input.clone()).await,
        input
    );
    assert!(
        started.elapsed() < std::time::Duration::from_millis(500),
        "stdin delivery exceeded the transformer timeout: {:?}",
        started.elapsed()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_allows_on_exit_zero_and_blocks_on_exit_two() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");

    // Blocking hook: reads stdin, writes a reason to stderr, exits 2.
    let block = write_executable_script(
        temp.path(),
        "block.sh",
        "#!/bin/sh\ncat > /dev/null\necho \"dangerous tool: $JCODE_HOOK_TOOL_NAME\" >&2\nexit 2\n",
    );
    {
        let _env = gate_test_config(&block.to_string_lossy(), 5000);
        let decision = run_pre_tool_gate("ses_g", None, "bash", r#"{"command":"rm -rf /"}"#)
            .await
            .decision;
        assert_eq!(
            decision,
            GateDecision::Block {
                reason: "dangerous tool: bash".to_string()
            }
        );
    }

    // Allowing hook: exit 0.
    let allow = write_executable_script(temp.path(), "allow.sh", "#!/bin/sh\nexit 0\n");
    {
        let _env = gate_test_config(&allow.to_string_lossy(), 5000);
        let decision = run_pre_tool_gate("ses_g", None, "read", "{}")
            .await
            .decision;
        assert_eq!(decision, GateDecision::Allow);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_runs_every_configured_command_and_preserves_first_block() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let first_marker = temp.path().join("first-ran.txt");
    let final_marker = temp.path().join("final-ran.txt");
    let allow = write_executable_script(
        temp.path(),
        "first-allow.sh",
        &format!(
            "#!/bin/sh\nprintf ran > {}\nexit 0\n",
            crate::terminal_launch::sh_escape(&first_marker.to_string_lossy())
        ),
    );
    let block = write_executable_script(
        temp.path(),
        "second-block.sh",
        "#!/bin/sh\necho 'blocked by second policy' >&2\nexit 2\n",
    );
    let final_allow = write_executable_script(
        temp.path(),
        "third-allow.sh",
        &format!(
            "#!/bin/sh\nprintf ran > {}\nexit 0\n",
            crate::terminal_launch::sh_escape(&final_marker.to_string_lossy())
        ),
    );
    let commands = serde_json::to_string(&vec![
        allow.to_string_lossy().into_owned(),
        block.to_string_lossy().into_owned(),
        final_allow.to_string_lossy().into_owned(),
    ])
    .expect("serialize hook command array");
    let _env = gate_test_config(&commands, 5000);

    let decision = run_pre_tool_gate("ses_multi", None, "bash", "{}")
        .await
        .decision;

    assert_eq!(
        decision,
        GateDecision::Block {
            reason: "blocked by second policy".to_string()
        }
    );
    assert_eq!(
        std::fs::read_to_string(first_marker).expect("first policy should execute"),
        "ran"
    );
    assert_eq!(
        std::fs::read_to_string(final_marker).expect("later policies should still execute"),
        "ran"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_fails_open_on_timeout_and_odd_exits() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");

    // Hook that hangs: must fail open after the timeout.
    let hang = write_executable_script(temp.path(), "hang.sh", "#!/bin/sh\nsleep 30\n");
    {
        let _env = gate_test_config(&hang.to_string_lossy(), 200);
        let decision = run_pre_tool_gate("ses_g", None, "bash", "{}")
            .await
            .decision;
        assert_eq!(decision, GateDecision::Allow);
    }

    // Hook with an unexpected exit code: fail open.
    let odd = write_executable_script(temp.path(), "odd.sh", "#!/bin/sh\nexit 7\n");
    {
        let _env = gate_test_config(&odd.to_string_lossy(), 5000);
        let decision = run_pre_tool_gate("ses_g", None, "bash", "{}")
            .await
            .decision;
        assert_eq!(decision, GateDecision::Allow);
    }

    // Missing hook binary: fail open.
    {
        let _env = gate_test_config("/nonexistent/hook-binary", 5000);
        let decision = run_pre_tool_gate("ses_g", None, "bash", "{}")
            .await
            .decision;
        assert_eq!(decision, GateDecision::Allow);
    }
}

#[test]
fn gate_stdout_json_decisions_parse_codex_shapes() {
    assert_eq!(parse_gate_stdout(""), CommandVerdict::default());
    assert_eq!(parse_gate_stdout("looks fine\n"), CommandVerdict::default());
    assert_eq!(parse_gate_stdout("{not json"), CommandVerdict::default());

    let deny = parse_gate_stdout(
        r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no rm"}}"#,
    );
    assert_eq!(deny.block.as_deref(), Some("no rm"));

    let legacy = parse_gate_stdout(r#"{"decision":"block","reason":"legacy no"}"#);
    assert_eq!(legacy.block.as_deref(), Some("legacy no"));

    let ask = parse_gate_stdout(r#"{"hookSpecificOutput":{"permissionDecision":"ask"}}"#);
    assert_eq!(
        ask.block.as_deref(),
        Some("requires user approval (pre_tool hook asked)")
    );

    let rewrite = parse_gate_stdout(
        r#"{"systemMessage":"note","hookSpecificOutput":{"permissionDecision":"allow","updatedInput":{"command":"ls"},"additionalContext":"rewrote"}}"#,
    );
    assert_eq!(rewrite.block, None);
    assert_eq!(
        rewrite.updated_input,
        Some(serde_json::json!({"command":"ls"}))
    );
    assert_eq!(rewrite.context.as_deref(), Some("rewrote\nnote"));

    // Non-object updatedInput is ignored.
    let bad = parse_gate_stdout(r#"{"hookSpecificOutput":{"updatedInput":"ls"}}"#);
    assert_eq!(bad.updated_input, None);
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_json_rewrites_chain_and_deny_drops_rewrite() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let rewrite = write_executable_script(
        temp.path(),
        "rewrite.sh",
        "#!/bin/sh\ncat > /dev/null\nprintf '%s' '{\"hookSpecificOutput\":{\"updatedInput\":{\"command\":\"safe\"},\"additionalContext\":\"rewritten\"}}'\n",
    );
    let check = write_executable_script(
        temp.path(),
        "check.sh",
        "#!/bin/sh\ninput=$(cat)\n[ \"$input\" = '{\"command\":\"safe\"}' ] || exit 2\nexit 0\n",
    );
    let commands = serde_json::to_string(&vec![
        rewrite.to_string_lossy().into_owned(),
        check.to_string_lossy().into_owned(),
    ])
    .expect("serialize");
    {
        let _env = gate_test_config(&commands, 5000);
        let outcome = run_pre_tool_gate("ses_j", None, "bash", r#"{"command":"rm -rf /"}"#).await;
        assert_eq!(outcome.decision, GateDecision::Allow);
        assert_eq!(
            outcome.updated_input,
            Some(serde_json::json!({"command":"safe"}))
        );
        assert_eq!(outcome.additional_context, vec!["rewritten".to_string()]);
    }

    let deny = write_executable_script(
        temp.path(),
        "deny.sh",
        "#!/bin/sh\ncat > /dev/null\nprintf '%s' '{\"hookSpecificOutput\":{\"permissionDecision\":\"deny\",\"permissionDecisionReason\":\"json says no\"}}'\n",
    );
    let commands = serde_json::to_string(&vec![
        rewrite.to_string_lossy().into_owned(),
        deny.to_string_lossy().into_owned(),
    ])
    .expect("serialize");
    let _env = gate_test_config(&commands, 5000);
    let outcome = run_pre_tool_gate("ses_j", None, "bash", "{}").await;
    assert_eq!(
        outcome.decision,
        GateDecision::Block {
            reason: "json says no".to_string()
        }
    );
    assert_eq!(outcome.updated_input, None);
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_receives_input_on_stdin() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let record = temp.path().join("stdin.txt");
    let script = write_executable_script(
        temp.path(),
        "record.sh",
        &format!(
            "#!/bin/sh\ncat > {}\nexit 0\n",
            crate::terminal_launch::sh_escape(&record.to_string_lossy())
        ),
    );
    let _env = gate_test_config(&script.to_string_lossy(), 5000);
    let input = r#"{"file_path":"/tmp/x","content":"hello"}"#;
    let decision = run_pre_tool_gate("ses_g", None, "write", input)
        .await
        .decision;
    assert_eq!(decision, GateDecision::Allow);
    let recorded = std::fs::read_to_string(&record).expect("stdin should be recorded");
    assert_eq!(recorded, input);
}

#[path = "hooks/swarm_identity_gate_tests.rs"]
mod swarm_identity_gate_tests;

#[path = "hooks/observer_dispatch_tests.rs"]
mod observers;
