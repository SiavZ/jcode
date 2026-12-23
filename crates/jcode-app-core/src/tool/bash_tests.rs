// Purpose: Check BashTool defaults, repository wrappers, command environment, progress classification and background handoff guidance.
// Invariants: Serialize process environment overrides and use a session-keyed gate to control deferred launches.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/progress.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_promoted_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/background_timeouts.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/delete_gate.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/handoff.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/progress_parsing.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/progress_reporting.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/session_environment.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/bash.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash_promoted_tests.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/background_timeouts.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/handoff.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/progress_reporting.rs
// └── crates/jcode-app-core/src/tool/bash_tests/session_environment.rs
// Bash-running tests hold the JCODE_HOME lock across awaits: every spawn reads it.
#![allow(clippy::await_holding_lock)]
use super::*;
use crate::bus::{BackgroundTaskProgressSource, BackgroundTaskStatus};
use crate::tool::ClientInputRequest;
use crate::tool::bash::{
    BashTool, ProgressLineUpdate, parse_heuristic_progress, parse_progress_line,
};
use serde_json::json;
use tokio::sync::mpsc;

type SessionEnvLaunchGate = (
    tokio::sync::oneshot::Sender<()>,
    tokio::sync::oneshot::Receiver<()>,
);
static SESSION_ENV_LAUNCH_GATES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, SessionEnvLaunchGate>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(super) async fn wait_for_session_env_launch_gate(session_id: &str) {
    let gate = SESSION_ENV_LAUNCH_GATES.lock().unwrap().remove(session_id);
    if let Some((reached, release)) = gate {
        let _ = reached.send(());
        let _ = release.await;
    }
}

#[path = "bash_tests/session_environment.rs"]
mod session_environment;

#[cfg(not(windows))]
#[path = "bash_tests/client_identity.rs"]
mod client_identity;

#[test]
fn bash_definition_directs_searches_to_agentgrep() {
    let definition = BashTool::new().to_definition();
    assert_eq!(definition.name, "bash");
    assert!(definition.description.contains("Use agentgrep"));
    assert!(!definition.description.contains("/rg"));
    assert!(!definition.description.contains("--no-ignore"));
}

#[test]
fn bash_optional_nulls_use_omitted_defaults() {
    let omitted: BashInput = serde_json::from_value(json!({"command": "printf ok"})).unwrap();
    let nulls: BashInput = serde_json::from_value(json!({
        "command": "printf ok",
        "intent": null,
        "accept_large_output": null,
        "timeout": null,
        "run_in_background": null,
        "notify": null,
        "wake": null,
        "stall_wake_seconds": null,
        "justification": null
    }))
    .unwrap();
    assert!(nulls.notify);
    assert!(nulls.wake(), "an omitted wake follows notify");
    let silent: BashInput =
        serde_json::from_value(json!({"command": "printf ok", "notify": false})).unwrap();
    assert!(!silent.wake(), "notify=false opts out of model delivery");
    assert_eq!(nulls.notify, omitted.notify);
    assert_eq!(nulls.wake, omitted.wake);
    assert_eq!(nulls.run_in_background, omitted.run_in_background);
    assert_eq!(nulls.timeout, omitted.timeout);
    assert_eq!(nulls.stall_wake_seconds, omitted.stall_wake_seconds);
    assert_eq!(nulls.justification, omitted.justification);
    assert_eq!(nulls.intent, omitted.intent);
}

#[test]
fn bash_optional_booleans_preserve_explicit_values() {
    for value in [false, true] {
        let input: BashInput = serde_json::from_value(json!({
            "command": "printf ok", "notify": value, "wake": value,
            "run_in_background": value
        }))
        .unwrap();
        assert_eq!(input.notify, value);
        assert_eq!(input.wake, Some(value));
        assert_eq!(input.run_in_background, Some(value));
    }
}

#[test]
fn bash_optional_booleans_still_reject_invalid_types() {
    for key in ["notify", "wake", "run_in_background"] {
        for value in [json!("false"), json!(0), json!([]), json!({})] {
            let mut input = json!({"command": "printf ok"});
            input[key] = value;
            assert!(serde_json::from_value::<BashInput>(input).is_err());
        }
    }
    assert!(serde_json::from_value::<BashInput>(json!({"command": null})).is_err());
    assert!(serde_json::from_value::<BashInput>(json!({})).is_err());
}

#[tokio::test]
async fn bash_executes_with_null_optional_arguments() {
    let _env = crate::storage::lock_test_env();
    let output = BashTool::new()
        .execute(
            json!({
                "command": "printf null-options-ok",
                "notify": null, "wake": null, "run_in_background": null,
                "timeout": null, "stall_wake_seconds": null, "justification": null,
                "intent": null, "accept_large_output": null
            }),
            make_ctx(None),
        )
        .await
        .unwrap();
    assert!(output.output.contains("null-options-ok"));
}

#[test]
fn repository_commands_export_a_logged_cargo_function() {
    let fixture = tempfile::tempdir().expect("repo fixture");
    let repo = fixture.path();
    std::fs::create_dir(repo.join(".git")).expect("git marker");
    std::fs::create_dir(repo.join("scripts")).expect("scripts directory");
    std::fs::write(repo.join("Cargo.toml"), "[package]\nname = \"jcode\"\n").expect("manifest");
    std::fs::write(repo.join("scripts/dev_cargo.sh"), "#!/bin/sh\n").expect("wrapper");
    let wrapped = wrap_repo_cargo_commands("cargo test -p demo && echo done", Some(repo))
        .expect("jcode repository has dev_cargo.sh");

    assert!(wrapped.contains("export JCODE_DEV_CARGO_SCRIPT="));
    assert!(wrapped.contains("JCODE_IN_DEV_CARGO=1 \"$JCODE_DEV_CARGO_SCRIPT\" \"$@\""));
    assert!(wrapped.contains("export -f cargo"));
    assert!(wrapped.ends_with("cargo test -p demo && echo done"));
}

#[test]
fn cargo_routing_is_limited_to_the_jcode_repository() {
    assert!(wrap_repo_cargo_commands("cargo test", Some(std::path::Path::new("/"))).is_none());
    assert!(wrap_repo_cargo_commands("cargo test", None).is_none());
}

#[test]
fn cargo_wrapper_path_is_shell_quoted() {
    assert_eq!(shell_single_quote("a'b"), "'a'\"'\"'b'");
}

#[tokio::test]
async fn background_command_stdin_is_null() {
    let _env = crate::storage::lock_test_env();
    let mut command =
        build_shell_command("if IFS= read -r _; then printf inherited; else printf eof; fi");

    // Start with a readable pipe so this test does not depend on, or modify, the
    // test runner's process-wide stdin. Background configuration must replace it.
    command.stdin(Stdio::piped());
    configure_background_command_stdio(&mut command);

    let child = command.spawn().expect("background command should spawn");
    assert!(
        child.stdin.is_none(),
        "background commands must not retain a writable stdin pipe"
    );

    let output = tokio::time::timeout(Duration::from_secs(2), child.wait_with_output())
        .await
        .expect("background command should observe EOF instead of blocking")
        .expect("background command should exit cleanly");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "eof");
}

fn make_ctx(stdin_tx: Option<mpsc::UnboundedSender<ClientInputRequest>>) -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        message_id: "test-msg".to_string(),
        tool_call_id: "test-call".to_string(),
        working_dir: Some(std::path::PathBuf::from("/tmp")),
        stdin_request_tx: stdin_tx,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    }
}

#[test]
fn cloud_environment_hydrates_commands_without_transcript_values() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(temp.path()).unwrap();
    let state = root.join("state");
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir(repo.join("subdir")).unwrap();
    let original_home = jcode_env::var_os("JCODE_HOME");
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _restore = RestoreHome(original_home);
    crate::env::set_var("JCODE_HOME", &state);
    let name = "CLOUD_TEST_RESOURCE_TOKEN";
    let secret = "opaque-sentinel-do-not-return";
    let original_value = jcode_env::var_os(name);
    crate::cloud_environment::save_environment(&repo, name, secret).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        for persistent in [false, true] {
            let mut ctx = make_ctx(None);
            ctx.working_dir = Some(repo.join("subdir"));
            if persistent {
                ctx.execution_mode = crate::tool::ToolExecutionMode::AgentTurn;
                ctx.graceful_shutdown_signal = Some(jcode_agent_runtime::InterruptSignal::new());
            }
            let result = BashTool::new().execute(json!({
                "command": "test \"${CLOUD_TEST_RESOURCE_TOKEN:+present}\" = present && printf resource-ready"
            }), ctx).await.unwrap();
            assert_eq!(result.output.lines().next(), Some("resource-ready"));
            assert!(!result.output.contains(secret));
        }
        let mut ctx = make_ctx(None);
        ctx.working_dir = Some(repo.join("subdir"));
        let result = BashTool::new().execute(json!({
            "command": "test \"${CLOUD_TEST_RESOURCE_TOKEN:+present}\" = present && printf resource-ready",
            "run_in_background": true,
            "notify": false,
            "wake": false
        }), ctx).await.unwrap();
        let id = result.metadata.as_ref().unwrap()["task_id"].as_str().unwrap();
        let mut completed = false;
        for _ in 0..100 {
            if let Some(status) = crate::background::global().status(id).await
                && status.status != BackgroundTaskStatus::Running
            {
                assert_eq!(status.status, BackgroundTaskStatus::Completed);
                completed = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(completed, "background command did not finish");
        let output = crate::background::global().output(id).await.unwrap();
        assert!(output.contains("resource-ready"));
        assert!(!output.contains(secret));
    });
    assert_eq!(
        jcode_env::var_os(name),
        original_value,
        "daemon environment must not change"
    );
}

#[tokio::test]
async fn background_handoff_names_reason_task_and_productive_wait_without_bg_tutorial() {
    let _env = crate::storage::lock_test_env();
    let result = BashTool::new()
        .execute(
            json!({"command": "printf done", "run_in_background": true}),
            make_ctx(None),
        )
        .await
        .expect("background command should start");
    assert!(
        result
            .output
            .contains("Command started in background as requested.")
    );
    assert!(result.output.contains(BACKGROUND_WAIT_GUIDANCE));
    assert!(
        result.output.contains(
            "You will be notified when it completes — do not poll or sleep while waiting."
        )
    );
    assert!(!result.output.contains("action=\"wait\""));
    assert!(!result.output.contains("To check progress"));
    let metadata = result.metadata.expect("background metadata");
    let id = metadata["task_id"].as_str().expect("task id");
    assert!(result.output.contains(&format!("Task ID: {id}")));
    let status = crate::background::global()
        .status(id)
        .await
        .expect("background status");
    assert!(
        status.notify && status.wake,
        "default background delivery reaches the model"
    );
    crate::background::global()
        .wait(id, Duration::from_secs(5), false)
        .await;
}

fn make_agent_ctx(signal: jcode_agent_runtime::InterruptSignal) -> ToolContext {
    ToolContext {
        session_id: "test-session".to_string(),
        message_id: "test-msg".to_string(),
        tool_call_id: "test-call-agent".to_string(),
        working_dir: Some(std::path::PathBuf::from("/tmp")),
        stdin_request_tx: None,
        graceful_shutdown_signal: Some(signal),
        execution_mode: crate::tool::ToolExecutionMode::AgentTurn,
    }
}

#[path = "bash_tests/foreground.rs"]
mod foreground;
#[path = "bash_tests/handoff.rs"]
mod handoff;
#[path = "bash_tests/progress_reporting.rs"]
mod progress_reporting;

#[path = "bash_tests/progress_parsing.rs"]
mod progress_parsing;

#[path = "bash_tests/background_timeouts.rs"]
mod background_timeouts;

#[cfg(unix)]
#[tokio::test]
async fn process_group_kill_guard_terminates_descendants() {
    let _env = crate::storage::lock_test_env();
    // build_shell_command runs the child in its own session (setsid), which
    // also makes it a process group leader.
    let mut cmd = build_shell_command("sleep 60 & echo $!; wait");
    cmd.kill_on_drop(true).stdout(Stdio::piped());

    let mut child = cmd.spawn().expect("spawn process group probe");
    let mut lines = BufReader::new(child.stdout.take().expect("probe stdout")).lines();
    let descendant_pid = lines
        .next_line()
        .await
        .expect("read descendant pid")
        .expect("descendant pid line")
        .parse::<u32>()
        .expect("numeric descendant pid");

    let guard = ProcessGroupKillGuard::new(child.id());
    drop(guard);
    tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .expect("shell should exit after process-group kill")
        .expect("wait for shell");

    // Wall-clock deadline: process teardown is asynchronous and 100 x 10ms was
    // too tight under parallel load (issue #593).
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while std::time::Instant::now() < deadline {
        if !crate::platform::is_process_running(descendant_pid) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("descendant process {descendant_pid} survived process-group cleanup");
}

#[test]
fn test_bash_tool_schema_advertises_background_progress_guidance() {
    let schema = BashTool::new().parameters_schema();
    let command_description = schema["properties"]["command"]["description"]
        .as_str()
        .expect("command description should be a string");
    let background_description = schema["properties"]["run_in_background"]["description"]
        .as_str()
        .expect("run_in_background description should be a string");

    assert!(
        command_description.contains("JCODE_SCRATCH_DIR"),
        "command description should keep the scratch-dir guidance"
    );
    assert!(
        background_description.contains("JCODE_PROGRESS"),
        "background description should mention the progress marker format"
    );
}

#[path = "bash_tests/delete_gate.rs"]
mod delete_gate;

#[test]
fn parse_progress_line_classifies_markers_checkpoints_and_heuristics() {
    let update = parse_progress_line(r#"JCODE_PROGRESS {"percent":40,"message":"Working"}"#)
        .expect("parser should not fail")
        .expect("progress marker should parse");
    match update {
        ProgressLineUpdate::Progress(progress) => assert_eq!(progress.percent, Some(40.0)),
        other => panic!("expected a progress update, got {other:?}"),
    }

    let update = parse_progress_line(r#"JCODE_CHECKPOINT {"message":"Tests passed"}"#)
        .expect("parser should not fail")
        .expect("checkpoint marker should parse");
    match update {
        ProgressLineUpdate::Checkpoint(progress) => {
            assert_eq!(progress.message.as_deref(), Some("Tests passed"))
        }
        other => panic!("expected a checkpoint update, got {other:?}"),
    }

    let update = parse_progress_line("Copied 7/10 files")
        .expect("parser should not fail")
        .expect("heuristic ratio should parse");
    match update {
        ProgressLineUpdate::Progress(progress) => {
            assert_eq!(progress.percent, Some(70.0));
            assert_eq!(progress.source, BackgroundTaskProgressSource::ParsedOutput);
        }
        other => panic!("expected a progress update, got {other:?}"),
    }

    assert!(
        parse_progress_line("plain log line with no progress")
            .expect("parser should not fail")
            .is_none(),
        "non-progress output must not produce updates"
    );
}

#[path = "bash_promoted_tests.rs"]
mod promoted;

#[test]
fn background_timeout_honors_values_above_the_foreground_cap() {
    // Field report: run_in_background with timeout=1800000 (30 min) was
    // recorded as "timed out after 600000ms" and killed at 10 minutes.
    assert_eq!(background_timeout_ms(Some(1_800_000)), Some(1_800_000));
    assert_eq!(background_timeout_ms(Some(100)), Some(100));
    assert_eq!(background_timeout_ms(None), None);
}
