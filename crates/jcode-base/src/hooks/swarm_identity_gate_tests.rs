// Purpose: Exercise identity capture across asynchronous phases and complete structured hook verdicts.
// Invariants: Distinguish absent worker data from a later registration and block oversized verdicts without accepting partial rewrites.
// Outbound module/file tree:
// crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/hooks/context.rs
// ├── crates/jcode-base/src/hooks/dispatch.rs
// ├── crates/jcode-base/src/hooks/feedback.rs
// ├── crates/jcode-base/src/hooks/identity.rs
// ├── crates/jcode-base/src/hooks/types.rs
// ├── crates/jcode-base/src/hooks_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── external: jcode_env [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn captured_context_keeps_presence_and_absence_after_registry_changes() {
    let session = "captured-observer-context";
    let mut absent = HookEvent::new("turn_end").session_id(session);
    crate::hooks::context::capture_event_context(&mut absent);
    register_swarm_identity(
        session,
        SwarmIdentity {
            swarm_id: "captured-observer-swarm".into(),
            coordinator_session_id: "coordinator-before".into(),
            parent_session_id: "parent-before".into(),
            label: None,
            agent_type: None,
        },
    );
    let mut present = HookEvent::new("turn_end").session_id(session);
    crate::hooks::context::capture_event_context(&mut present);
    set_swarm_parent(session, "parent-after");
    forget_swarm_identity(session);
    let absent: serde_json::Value = serde_json::from_str(&payload_json(&absent)).unwrap();
    let present: serde_json::Value = serde_json::from_str(&payload_json(&present)).unwrap();
    assert!(absent.get("swarm_id").is_none());
    assert_eq!(present["swarm_id"], "captured-observer-swarm");
    assert_eq!(present["parent_session_id"], "parent-before");
}

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn gates_and_transformers_keep_context_across_awaited_phases() {
    let _guard = crate::storage::lock_test_env();
    struct Restore(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, previous) in self.0.drain(..) {
                match previous {
                    Some(value) => crate::env::set_var(key, value),
                    None => crate::env::remove_var(key),
                }
            }
        }
    }
    let mut restored = Restore(Vec::new());
    for key in [
        "JCODE_HOOK_SWARM_ID",
        "JCODE_HOOK_COORDINATOR_SESSION_ID",
        "JCODE_HOOK_PARENT_SESSION_ID",
        "JCODE_HOOK_AGENT_ID",
        "JCODE_HOOK_AGENT_TYPE",
        "JCODE_HOOK_SWARM_LABEL",
    ] {
        restored.0.push((key, jcode_env::var_os(key)));
        crate::env::set_var(key, "stale-inherited-identity");
    }
    for key in [
        "JCODE_HOOK_POST_TOOL_FEEDBACK",
        "JCODE_HOOK_POST_TOOL_FEEDBACK_TIMEOUT_MS",
    ] {
        restored.0.push((key, jcode_env::var_os(key)));
    }
    for mode in ["gate", "transform", "feedback"] {
        let transform = mode == "transform";
        for initially_registered in [false, true] {
            let temp = tempfile::TempDir::new().unwrap();
            let started = temp.path().join("started");
            let release = temp.path().join("release");
            let record = temp.path().join("record");
            let session = format!("captured-phases-{mode}-{initially_registered}");
            let swarm = format!("swarm-{session}");
            let identity = SwarmIdentity {
                swarm_id: swarm.clone(),
                coordinator_session_id: "coordinator-before".into(),
                parent_session_id: "parent-before".into(),
                label: None,
                agent_type: None,
            };
            if initially_registered {
                register_swarm_identity(&session, identity.clone());
            }
            let first_output = if mode == "feedback" {
                "first-feedback"
            } else if transform {
                r#"{"command":"first"}"#
            } else {
                r#"{"hookSpecificOutput":{"updatedInput":{"command":"first"}}}"#
            };
            let first = write_executable_script(
                temp.path(),
                "first.sh",
                &format!(
                    "#!/bin/sh\ncat >/dev/null\nprintf started > {}\nwhile [ ! -f {} ]; do sleep 0.01; done\nprintf '%s' '{}'\n",
                    crate::terminal_launch::sh_escape(&started.to_string_lossy()),
                    crate::terminal_launch::sh_escape(&release.to_string_lossy()),
                    first_output,
                ),
            );
            let second = write_executable_script(
                temp.path(),
                "second.sh",
                &format!(
                    "#!/bin/sh\ninput=$(cat)\nprintf '%s\\n' \"${{JCODE_HOOK_SWARM_ID-unset}}\" \"${{JCODE_HOOK_COORDINATOR_SESSION_ID-unset}}\" \"${{JCODE_HOOK_PARENT_SESSION_ID-unset}}\" \"$JCODE_HOOK_PAYLOAD\" \"$input\" > {}\nprintf '%s' '{{\"command\":\"second\"}}'\n",
                    crate::terminal_launch::sh_escape(&record.to_string_lossy()),
                ),
            );
            let commands = serde_json::to_string(&vec![first, second]).unwrap();
            let _gate = gate_test_config(if mode == "gate" { &commands } else { "" }, 10_000);
            let _transform = transform_test_config(if transform { &commands } else { "" }, 10_000);
            crate::env::set_var(
                "JCODE_HOOK_POST_TOOL_FEEDBACK",
                if mode == "feedback" { &commands } else { "" },
            );
            crate::env::set_var("JCODE_HOOK_POST_TOOL_FEEDBACK_TIMEOUT_MS", "10000");
            crate::config::invalidate_config_cache();
            let task_session = session.clone();
            let task = tokio::spawn(async move {
                let input = serde_json::json!({"command":"original", "swarm_id":"forged-input"});
                if mode == "feedback" {
                    let event = HookEvent::new("post_tool_feedback").session_id(task_session);
                    let feedback = run_post_tool_feedback(&event, &input.to_string())
                        .await
                        .unwrap();
                    assert!(feedback.starts_with("first-feedback\n\n"), "{feedback}");
                    assert!(feedback.contains("second"), "{feedback}");
                } else if transform {
                    assert_eq!(
                        transform_tool_input(&task_session, None, "bash", input).await["command"],
                        "second"
                    );
                } else {
                    let result =
                        run_pre_tool_gate(&task_session, None, "bash", &input.to_string()).await;
                    assert_eq!(result.decision, GateDecision::Allow);
                    assert_eq!(result.updated_input.unwrap()["command"], "first");
                }
            });
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                while !started.exists() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .expect("first hook phase started");
            if initially_registered {
                set_swarm_parent(&session, "parent-after");
                set_swarm_coordinator(&swarm, "coordinator-after");
            } else {
                register_swarm_identity(&session, identity);
            }
            std::fs::write(&release, "release").unwrap();
            task.await.unwrap();
            forget_swarm_identity(&session);
            let recorded = std::fs::read_to_string(record).unwrap();
            let lines = recorded.lines().collect::<Vec<_>>();
            let expected = if initially_registered {
                swarm.as_str()
            } else {
                "unset"
            };
            assert_eq!(lines[0], expected, "{recorded}");
            assert_eq!(
                lines[1],
                if initially_registered {
                    "coordinator-before"
                } else {
                    "unset"
                }
            );
            assert_eq!(
                lines[2],
                if initially_registered {
                    "parent-before"
                } else {
                    "unset"
                }
            );
            let payload: serde_json::Value = serde_json::from_str(lines[3]).unwrap();
            if initially_registered {
                assert_eq!(payload["swarm_id"], swarm);
            } else {
                assert!(payload.get("swarm_id").is_none());
            }
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(lines[4]).unwrap()["command"],
                if mode == "feedback" {
                    "original"
                } else {
                    "first"
                }
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn observer_with_swarm_identity_gets_env_payload_and_stdin_json() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let record = temp.path().join("identity.txt");
    let script = write_executable_script(
        temp.path(),
        "identity.sh",
        &format!(
            "#!/bin/sh\nstdin=$(cat)\nprintf '%s|%s|%s|%s|%s|%s' \"$JCODE_HOOK_SWARM_ID\" \"$JCODE_HOOK_COORDINATOR_SESSION_ID\" \"$JCODE_HOOK_AGENT_ID\" \"$JCODE_HOOK_AGENT_TYPE\" \"$stdin\" \"$JCODE_HOOK_PAYLOAD\" > {}\n",
            crate::terminal_launch::sh_escape(&record.to_string_lossy())
        ),
    );
    register_swarm_identity(
        "ses_worker_id",
        SwarmIdentity {
            swarm_id: "sw1".into(),
            coordinator_session_id: "coord1".into(),
            parent_session_id: "coord1".into(),
            label: Some("task".into()),
            agent_type: Some("reviewer".into()),
        },
    );
    let prev = jcode_env::var_os("JCODE_HOOK_TURN_END");
    crate::env::set_var("JCODE_HOOK_TURN_END", script.to_string_lossy().to_string());
    dispatch_observer(
        HookEvent::new("turn_end")
            .session_id("ses_worker_id")
            .stdin_json("{\"hello\":1}"),
    );
    let mut recorded = String::new();
    for _ in 0..100 {
        if let Ok(data) = std::fs::read_to_string(&record)
            && !data.is_empty()
        {
            recorded = data;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    match prev {
        Some(value) => crate::env::set_var("JCODE_HOOK_TURN_END", value),
        None => crate::env::remove_var("JCODE_HOOK_TURN_END"),
    }
    forget_swarm_identity("ses_worker_id");
    assert!(
        recorded.starts_with("sw1|coord1|ses_worker_id|reviewer|{\"hello\":1}|"),
        "{recorded}"
    );
    assert!(recorded.contains("\"swarm_id\":\"sw1\""), "{recorded}");
    assert!(
        recorded.contains("\"agent_type\":\"reviewer\""),
        "{recorded}"
    );
}

#[test]
fn normal_sessions_get_no_swarm_fields() {
    let event = HookEvent::new("turn_end").session_id("ses_plain_not_registered");
    let payload: serde_json::Value = serde_json::from_str(&payload_json(&event)).unwrap();
    assert!(payload.get("swarm_id").is_none());
    assert!(payload.get("agent_id").is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_honours_large_updated_input() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    // Valid JSON well over the default 1 MiB capture limit.
    let script = write_executable_script(
        temp.path(),
        "large.sh",
        "#!/bin/sh\nprintf '{\"hookSpecificOutput\":{\"updatedInput\":{\"command\":\"'\nhead -c 2097152 /dev/zero | tr '\\0' 'a'\nprintf '\"}}}'\n",
    );
    let _env = gate_test_config(&script.to_string_lossy(), 20_000);
    let outcome = run_pre_tool_gate("ses_g", None, "bash", "{}").await;
    assert_eq!(outcome.decision, GateDecision::Allow);
    let updated = outcome.updated_input.expect("large updatedInput honoured");
    assert_eq!(updated["command"].as_str().map(str::len), Some(2_097_152));
}

#[cfg(unix)]
#[tokio::test]
async fn pre_tool_gate_blocks_when_output_exceeds_limit() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    // Exit 0 with more output than the gate limit: never an ordinary allow.
    let script = write_executable_script(
        temp.path(),
        "huge.sh",
        "#!/bin/sh\nhead -c 70000000 /dev/zero | tr '\\0' 'a'\n",
    );
    let _env = gate_test_config(&script.to_string_lossy(), 30_000);
    let outcome = run_pre_tool_gate("ses_g", None, "bash", "{}").await;
    assert!(
        matches!(outcome.decision, GateDecision::Block { .. }),
        "oversized gate output must fail safe, got {:?}",
        outcome.decision
    );
    assert_eq!(outcome.updated_input, None);
}

#[cfg(unix)]
#[tokio::test]
async fn tool_transformer_keeps_output_larger_than_default_capture_limit() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    // ~2 MiB of valid JSON, above the 1 MiB default stream capture.
    let big = write_executable_script(
        temp.path(),
        "big.sh",
        "#!/bin/sh\ncat >/dev/null\nprintf '{\"command\":\"'\nhead -c 2097152 /dev/zero | tr '\\0' 'a'\nprintf '\"}'\n",
    );
    let _env = transform_test_config(&big.to_string_lossy(), 10_000);

    let output = transform_tool_input(
        "ses_transform",
        None,
        "bash",
        serde_json::json!({"command": "original"}),
    )
    .await;
    assert_eq!(
        output["command"].as_str().map(str::len),
        Some(2 * 1024 * 1024)
    );
}
