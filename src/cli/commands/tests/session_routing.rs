// Purpose: Verify CLI session restoration, transcript routing and remote lease enforcement.
// Invariants: Resume restores the saved ID. Linux transcripts reach the registered daemon and remote leases prevent both rename and clear.
// Outbound module/file tree:
// src/cli/commands/tests/session_routing.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: sleep [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── src/cli/commands.rs
// └── src/cli/commands_tests.rs
use super::*;

#[tokio::test]
async fn restore_agent_session_if_requested_restores_resumed_session() {
    let _guard = crate::storage::lock_test_env();

    let provider: Arc<dyn Provider> = Arc::new(TestProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut original = crate::agent::Agent::new(provider.clone(), registry);
    let original_session_id = original.session_id().to_string();
    original
        .run_once_capture("seed session for resume test")
        .await
        .expect("seed session");

    let registry = Registry::new(provider.clone()).await;
    let mut resumed = crate::agent::Agent::new(provider, registry);
    let fresh_session_id = resumed.session_id().to_string();
    assert_ne!(fresh_session_id, original_session_id);

    let busy = restore_agent_session_if_requested(&mut resumed, Some(&original_session_id))
        .expect_err("the original agent still owns the session");
    assert!(busy.to_string().contains("busy"), "{busy}");
    assert_eq!(resumed.session_id(), fresh_session_id);
    drop(original);
    restore_agent_session_if_requested(&mut resumed, Some(&original_session_id))
        .expect("restore session");

    assert_eq!(resumed.session_id(), original_session_id);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn transcript_uses_registered_session_daemon() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let _guard = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", root);
    let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", root.join("default.sock"));
    let default = tokio::net::UnixListener::bind(root.join("default-debug.sock")).unwrap();
    let dedicated = tokio::net::UnixListener::bind(root.join("custom-debug")).unwrap();

    // Client registration requires another live process whose executable starts with jcode.
    let executable = root.join("jcode-client");
    std::fs::copy("/bin/sleep", &executable).unwrap();
    let mut client = jcode_env::tokio_command(executable)
        .arg("10")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = client.id().unwrap().to_string();
    for (name, value) in [
        ("client_sessions", "session_target".into()),
        ("client_sockets", root.join("custom")),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(&pid), value.as_os_str().as_encoded_bytes()).unwrap();
    }
    let receive = async {
        let (mut stream, _) = tokio::select! {
            _ = default.accept() => panic!("transcript reached the default daemon"),
            result = dedicated.accept() => result.unwrap(),
        };
        let mut line = String::new();
        BufReader::new(&mut stream)
            .read_line(&mut line)
            .await
            .unwrap();
        let request: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["session_id"], "session_target");
        stream
            .write_all(b"{\"type\":\"done\",\"id\":1}\n")
            .await
            .unwrap();
    };
    let send = run_transcript_command(
        Some("hello".into()),
        crate::protocol::TranscriptMode::Send,
        Some("session_target".into()),
    );
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let (result, ()) = tokio::join!(send, receive);
        result.unwrap();
    })
    .await
    .unwrap();
    client.kill().await.unwrap();
}

#[test]
fn session_rename_and_clear_refuse_remote_lease() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
    let mut session = session::Session::create(None, None);
    session.rename_title(Some("original".into()));
    session.save().unwrap();
    crate::storage::write_session_lease(&crate::storage::SessionLease {
        session_id: session.id.clone(),
        epoch: 1,
        away_host: Some("elsewhere".into()),
        repo_root: None,
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: chrono::Utc::now().to_rfc3339(),
    })
    .unwrap();
    for (title, clear) in [(Some("renamed"), false), (None, true)] {
        let error = run_session_rename_command(&session.id, title, clear, true).unwrap_err();
        assert!(error.to_string().contains("elsewhere"), "{error}");
        let saved = session::Session::load(&session.id).unwrap();
        assert_eq!(saved.custom_title.as_deref(), Some("original"));
    }
}
