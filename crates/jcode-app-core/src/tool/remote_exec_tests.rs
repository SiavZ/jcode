// Purpose: Exercise pipelined upgrades, call ownership compatibility, worker isolation and remote deadlines.
// Invariants: Keep the first buffered request, reject runtime-only tools and ensure timeout cancellation reaches descendants.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/routing.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── external: tokio_util [test]
// └── external: uuid [test]
use super::*;

#[tokio::test]
async fn upgrade_keeps_a_pipelined_first_call() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("first.txt"), "first frame survived").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let workspace = dir.path().to_owned();
    let worker = tokio::spawn(async move {
        connect_worker_to_gateway(
            &address,
            "pipelined-upgrade",
            "private-grant",
            Some(&workspace),
        )
        .await
    });
    let worker = tokio_util::task::AbortOnDropHandle::new(worker);
    let (stream, _) = listener.accept().await.unwrap();
    let mut gateway = BufReader::new(stream);
    loop {
        let mut line = String::new();
        assert_ne!(gateway.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
    }
    let first_call = Frame::Call {
        id: 1,
        name: "read".into(),
        input: serde_json::json!({"file_path": "first.txt"}),
        session_id: "pipelined-upgrade".into(),
        message_id: "message".into(),
        tool_call_id: "first-call".into(),
        working_dir: Some(dir.path().to_owned()),
        outer_handoff: false,
    };
    // One write deliberately pipelines the protocol frame behind the headers.
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\r\n{}\n",
        serde_json::to_string(&first_call).unwrap()
    );
    gateway
        .get_mut()
        .write_all(response.as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    let reply = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        gateway.read_line(&mut line),
    )
    .await;
    drop(gateway);
    worker.abort();
    assert!(matches!(reply, Ok(Ok(bytes)) if bytes > 0), "{reply:?}");
    let Frame::Result {
        id, output, error, ..
    } = serde_json::from_str(&line).unwrap()
    else {
        panic!("expected the pipelined call's result: {line}");
    };
    assert_eq!(id, 1);
    assert!(error.is_none(), "{error:?}");
    assert!(output.contains("first frame survived"), "{output}");
}

#[tokio::test]
async fn hook_input_failure_is_reported_instead_of_running_with_partial_input() {
    let input = "x".repeat(1024 * 1024);
    let outcome = execute_worker_hook("exec 0<&-; sleep 0.01", &input, None, 5_000).await;
    assert_eq!(outcome.exit_code, -1);
    assert!(outcome.stderr.contains("failed to write hook input"));
    assert!(!outcome.timed_out);
}

#[tokio::test]
async fn hook_receives_complete_input_and_eof() {
    let input = r#"{"event":"pre_tool","tool":"read"}"#;
    let outcome = execute_worker_hook("cat", input, None, 5_000).await;
    assert_eq!(outcome.exit_code, 0);
    assert_eq!(outcome.stdout, input);
    assert!(outcome.stderr.is_empty());
    assert!(!outcome.timed_out);
}

async fn call(
    to_worker: &mut (impl AsyncWrite + Unpin),
    from_worker: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>,
    id: u64,
    name: &str,
    input: Value,
    dir: &std::path::Path,
) -> Frame {
    let frame = Frame::Call {
        id,
        name: name.into(),
        input,
        session_id: "exec-test".into(),
        message_id: "m".into(),
        tool_call_id: format!("call-{id}"),
        working_dir: Some(dir.to_path_buf()),
        outer_handoff: true,
    };
    let line = serde_json::to_string(&frame).unwrap() + "\n";
    to_worker.write_all(line.as_bytes()).await.unwrap();
    loop {
        let line = from_worker.next_line().await.unwrap().unwrap();
        match serde_json::from_str(&line).unwrap() {
            Frame::HandoffRequest { id: requested } => assert_eq!(requested, id),
            result => return result,
        }
    }
}

#[test]
fn worker_call_ownership_defaults_for_older_clients_and_roundtrips() {
    let mut value = serde_json::json!({"type":"call", "id":1, "name":"agentgrep", "input":{},
        "session_id":"worker-session", "message_id":"message", "tool_call_id":"call"});
    let Frame::Call { outer_handoff, .. } = serde_json::from_value(value.clone()).unwrap() else {
        panic!("call frame")
    };
    assert!(!outer_handoff);
    value["outer_handoff"] = Value::Bool(true);
    let frame: Frame = serde_json::from_value(value).unwrap();
    assert_eq!(serde_json::to_value(frame).unwrap()["outer_handoff"], true);
}

/// The worker performs file and shell work in its own directory, and
/// refuses tools that belong to the runtime.
#[tokio::test]
async fn worker_runs_workspace_tools_and_refuses_runtime_tools() {
    let dir = tempfile::tempdir().unwrap();
    let (mut to_worker, worker_in) = tokio::io::duplex(1 << 16);
    let (worker_out, from_worker) = tokio::io::duplex(1 << 16);
    let worker = tokio::spawn(run_worker_inner(worker_in, worker_out, false));
    let mut from_worker = BufReader::new(from_worker).lines();

    let wrote = call(
        &mut to_worker,
        &mut from_worker,
        1,
        "write",
        serde_json::json!({"file_path": "note.txt", "content": "from the worker\n"}),
        dir.path(),
    )
    .await;
    assert!(matches!(
        wrote,
        Frame::Result {
            id: 1,
            error: None,
            ..
        }
    ));
    assert_eq!(
        std::fs::read_to_string(dir.path().join("note.txt")).unwrap(),
        "from the worker\n"
    );

    let ran = call(
        &mut to_worker,
        &mut from_worker,
        2,
        "bash",
        serde_json::json!({"command": "cat note.txt && pwd"}),
        dir.path(),
    )
    .await;
    let Frame::Result { output, error, .. } = ran else {
        panic!("expected a result")
    };
    assert_eq!(error, None);
    assert!(output.contains("from the worker"), "{output}");
    let real = dir.path().canonicalize().unwrap();
    assert!(output.contains(&*real.to_string_lossy()), "{output}");

    let refused = call(
        &mut to_worker,
        &mut from_worker,
        3,
        "todo",
        serde_json::json!({}),
        dir.path(),
    )
    .await;
    let Frame::Result { error, .. } = refused else {
        panic!("expected a result")
    };
    assert!(error.unwrap().contains("does not run in the execution"));

    drop(to_worker);
    worker.await.unwrap().unwrap();
}

#[tokio::test]
async fn worker_probes_env_and_runs_shell_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let (mut to_worker, worker_in) = tokio::io::duplex(1 << 16);
    let (worker_out, from_worker) = tokio::io::duplex(1 << 16);
    let worker = tokio::spawn(run_worker_inner(worker_in, worker_out, false));
    let mut from_worker = BufReader::new(from_worker).lines();

    let probe = Frame::ProbeEnv {
        id: 10,
        working_dir: Some(dir.path().to_path_buf()),
    };
    to_worker
        .write_all((serde_json::to_string(&probe).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let line = from_worker.next_line().await.unwrap().unwrap();
    let Frame::EnvInfo { id: 10, info } = serde_json::from_str(&line).unwrap() else {
        panic!("expected EnvInfo frame, got {line}");
    };
    assert_eq!(info.os, std::env::consts::OS);
    assert_eq!(info.arch, std::env::consts::ARCH);
    assert_eq!(info.working_dir.as_deref(), Some(dir.path()));

    let hook = Frame::RunHook {
        id: 11,
        command: "cat && pwd".into(),
        stdin_json: r#"{"event":"pre_tool"}"#.into(),
        working_dir: Some(dir.path().to_path_buf()),
        timeout_ms: 5_000,
    };
    to_worker
        .write_all((serde_json::to_string(&hook).unwrap() + "\n").as_bytes())
        .await
        .unwrap();
    let line = from_worker.next_line().await.unwrap().unwrap();
    let Frame::HookResult { id: 11, outcome } = serde_json::from_str(&line).unwrap() else {
        panic!("expected HookResult frame, got {line}");
    };
    assert_eq!(outcome.exit_code, 0);
    assert!(!outcome.timed_out);
    assert!(outcome.stdout.contains("pre_tool"), "{}", outcome.stdout);

    drop(to_worker);
    worker.await.unwrap().unwrap();
}

#[tokio::test]
async fn per_session_worker_registration_isolates_routing() {
    assert!(!has_remote_worker("session-local-only"));
    register_session_worker("session-remote-1", "cat", Some(PathBuf::from("/tmp/w1")));
    assert!(has_remote_worker("session-remote-1"));
    assert!(routes("bash", "session-remote-1"));
    assert!(!routes("todo", "session-remote-1"));
    assert!(!has_remote_worker("session-local-only"));
    unregister_session_worker("session-remote-1").await;
    assert!(!has_remote_worker("session-remote-1"));
}

#[cfg(unix)]
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn remote_background_deadline_cancels_the_worker_process_group() {
    use std::time::Duration;

    let _env = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let session = "exec-remote-background-deadline";
    let (runtime, worker) = tokio::io::duplex(1 << 16);
    let (reader, writer) = tokio::io::split(runtime);
    attach_session_worker_stream(session, reader, writer, Some(dir.path().into())).await;
    // Keep routing isolated from concurrent stdio tests that enable global worker mode.
    let child = format!("gateway-swarm:::{}", uuid::Uuid::new_v4());
    let _binding = bind_swarm_child(session, &child).unwrap();
    let ctx = ToolContext {
        session_id: child,
        message_id: "m".into(),
        tool_call_id: "deadline".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::AgentTurn,
    };
    // Check the wire contract independently of the runtime's own timer.
    let mut peer = BufReader::new(worker);
    let started = execute(
        "bash",
        serde_json::json!({"command":"long", "run_in_background":true, "timeout":1800000, "notify":false}),
        &ctx,
    )
    .await
    .unwrap();
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), peer.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let frame: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(frame["outer_handoff"], true);
    assert_eq!(frame["input"]["timeout"], 1_800_000);
    assert_eq!(frame["input"]["run_in_background"], false);
    for reply in [
        serde_json::json!({"type":"handoff_request", "id":frame["id"]}),
        serde_json::json!({"type":"result", "id":frame["id"], "metadata":{"exit_code":23}}),
    ] {
        peer.get_mut()
            .write_all(format!("{reply}\n").as_bytes())
            .await
            .unwrap();
    }
    let metadata = started.metadata.unwrap();
    let manager = crate::background::global();
    let result = manager
        .wait(
            metadata["task_id"].as_str().unwrap(),
            Duration::from_secs(5),
            false,
        )
        .await
        .unwrap();
    assert_eq!(result.task.exit_code, Some(23));

    // Finish worker initialization before measuring the shell deadline.
    let (reader, writer) = tokio::io::split(peer.into_inner());
    let worker = tokio::spawn(run_worker_inner(reader, writer, false));
    tokio::time::timeout(Duration::from_secs(10), probe_env(&ctx.session_id, None))
        .await
        .unwrap()
        .unwrap();
    let input = serde_json::json!({
        "command": "sleep 30 & echo $! > child.pid; wait",
        "run_in_background": true, "timeout": 500, "notify": false
    });
    let started = execute("bash", input, &ctx).await.unwrap();
    let metadata = started.metadata.unwrap();
    let id = metadata["task_id"].as_str().unwrap();
    let finished = manager
        .wait(id, Duration::from_secs(5), false)
        .await
        .unwrap();
    assert_eq!(
        finished.task.status,
        crate::bus::BackgroundTaskStatus::Failed
    );
    assert_eq!(finished.task.exit_code, Some(124));
    assert!(
        manager
            .output(id)
            .await
            .unwrap()
            .contains("timed out after 500ms")
    );
    let pid = std::fs::read_to_string(dir.path().join("child.pid")).unwrap();
    let pid = pid.trim().parse().unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while crate::platform::is_process_running(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Cancel must stop the worker shell's descendants");
    unregister_session_worker(session).await;
    worker.abort();
}
