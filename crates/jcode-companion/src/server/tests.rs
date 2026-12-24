// Purpose: Exercise advertised features, lease expiry, terminal metadata and Unix socket ownership.
// Invariants: Capture launches without opening a terminal and preserve a replacement socket when the old owner exits.
// Outbound module/file tree:
// crates/jcode-companion/src/server/tests.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-companion/src/server.rs
// ├── crates/jcode-companion/src/server/terminal.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

fn companion() -> Companion {
    companion_with_terminal_launcher(Arc::new(|_, _| Ok(true)))
}

fn companion_with_terminal_launcher(terminal_launcher: Arc<TerminalLauncher>) -> Companion {
    Companion {
        lid: Mutex::new(LidState {
            lid: None,
            active_until: None,
        }),
        capabilities: vec!["open".into(), "reveal".into(), "spawn_terminal".into()],
        terminal_launcher,
    }
}

#[tokio::test]
async fn disabled_features_answer_as_unavailable_to_clients() {
    let mut options = CompanionOptions {
        open: false,
        spawn_terminal: false,
        lid: false,
        voice: false,
        ..Default::default()
    };
    assert!(options.capabilities().is_empty());
    let disabled = Companion::new(options.capabilities());
    let response = disabled
        .handle(CompanionRequest::Open {
            target: "https://example.com".into(),
        })
        .await;
    assert!(!response.ok);
    assert!(
        response
            .message
            .ends_with(jcode_base::companion_client::DISABLED_SUFFIX)
    );
    options.open = true;
    options.spawn_terminal = true;
    assert_eq!(
        options.capabilities(),
        vec!["open".to_string(), "reveal".into(), "spawn_terminal".into()]
    );
}

#[tokio::test]
async fn status_reports_protocol_and_capabilities() {
    let response = companion().handle(CompanionRequest::Status).await;
    assert!(response.ok);
    assert_eq!(response.protocol, PROTOCOL_VERSION);
    assert_eq!(response.capabilities[0], "open");
}

#[test]
fn contextual_spawn_request_reconstructs_runtime_and_target_metadata() {
    let request = CompanionRequest::SpawnTerminalWithRuntime {
        program: "/usr/bin/jcode".into(),
        args: vec!["--resume".into(), "ses_context".into()],
        cwd: "/work".into(),
        title: Some("context window".into()),
        kind: Some("swarm-agent".into()),
        session_id: Some("ses_context".into()),
        env: vec![("JCODE_SPAWN_SWARM_ID".into(), "swarm-1".into())],
        client_terminal_env: vec![("TMUX_PANE".into(), "%12".into())],
        runtime_env: vec![
            ("JCODE_SOCKET".into(), "/tmp/connected.sock".into()),
            ("JCODE_API_KEY".into(), "drop".into()),
        ],
        fresh_spawn: true,
    };
    let (command, cwd) = terminal_command_from_request(request).expect("terminal request");
    assert_eq!(command.program, PathBuf::from("/usr/bin/jcode"));
    assert_eq!(command.args, ["--resume", "ses_context"]);
    assert_eq!(command.title.as_deref(), Some("context window"));
    assert_eq!(command.kind.as_deref(), Some("swarm-agent"));
    assert_eq!(command.session_id.as_deref(), Some("ses_context"));
    assert_eq!(
        command.extra_env,
        [("JCODE_SPAWN_SWARM_ID".into(), "swarm-1".into())]
    );
    assert_eq!(
        command.client_terminal_env,
        [("TMUX_PANE".into(), "%12".into())]
    );
    assert_eq!(
        command.runtime_env,
        [("JCODE_SOCKET".into(), "/tmp/connected.sock".into())]
    );
    assert_eq!(cwd, PathBuf::from("/work"));
}

#[tokio::test]
async fn open_rejects_missing_paths_without_launching() {
    let response = companion()
        .handle(CompanionRequest::Open {
            target: "/definitely/not/here/xyz".into(),
        })
        .await;
    assert!(!response.ok);
    assert!(response.message.contains("does not exist"));
}

#[test]
fn power_lease_expires_without_renewal() {
    let companion = companion();
    let start = Instant::now();
    companion.set_power_active(true, start);
    companion.expire_power_lease(start + POWER_LEASE / 2);
    assert!(companion.lid.lock().unwrap().active_until.is_some());
    companion.expire_power_lease(start + POWER_LEASE);
    assert!(companion.lid.lock().unwrap().active_until.is_none());
    companion.set_power_active(true, start);
    companion.set_power_active(false, start);
    assert!(companion.lid.lock().unwrap().active_until.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn a_line_without_an_end_is_refused_at_the_size_limit() {
    let (mut client, server) = jcode_transport::Stream::pair().unwrap();
    let companion = companion();
    // The client keeps its end open, so only the size check can finish this.
    let (sent, served) = tokio::join!(
        client.write_all(&[b'x'; MAX_REQUEST_BYTES + 1]),
        tokio::time::timeout(Duration::from_secs(5), serve(server, &companion)),
    );
    sent.unwrap();
    let error = served.expect("the size limit ends the connection");
    assert_eq!(error.unwrap_err().to_string(), "request too large");
}

#[cfg(unix)]
#[tokio::test]
async fn serves_requests_over_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("companion.sock");
    let listener = bind(&path).await.unwrap().listener;
    let companion = Arc::new(companion());
    let server = {
        let companion = companion.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            serve(stream, &companion).await.unwrap();
        })
    };
    let client_path = path.clone();
    let response = tokio::task::spawn_blocking(move || {
        jcode_base::companion_client::request_at(
            &client_path,
            &CompanionRequest::Status,
            Duration::from_secs(2),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert!(response.ok);
    assert!(response.message.starts_with("jcode companion"));
    server.await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn contextual_spawn_crosses_socket_and_launches_with_filtered_runtime() {
    async fn request(path: PathBuf, request: CompanionRequest) -> CompanionResponse {
        tokio::task::spawn_blocking(move || {
            jcode_base::companion_client::request_at(&path, &request, Duration::from_secs(2))
        })
        .await
        .unwrap()
        .unwrap()
    }

    let dir = tempfile::Builder::new()
        .prefix("jcode-companion-socket-test-")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().join("contextual-companion.sock");
    let listener = bind(&path).await.unwrap().listener;
    let captured = Arc::new(Mutex::new(Vec::new()));
    let launcher_capture = captured.clone();
    let companion = Arc::new(companion_with_terminal_launcher(Arc::new(
        move |command, cwd| {
            launcher_capture.lock().unwrap().push((command, cwd));
            Ok(true)
        },
    )));
    let server = {
        let companion = companion.clone();
        tokio::spawn(async move {
            for _ in 0..2 {
                let (stream, _) = listener.accept().await.unwrap();
                serve(stream, &companion).await.unwrap();
            }
        })
    };

    let contextual = request(
        path.clone(),
        CompanionRequest::SpawnTerminalWithRuntime {
            program: "/usr/bin/jcode".into(),
            args: vec![
                "--resume".into(),
                "ses_context".into(),
                "--label".into(),
                "work tree".into(),
            ],
            cwd: "/work/tree".into(),
            title: Some("context window".into()),
            kind: Some("swarm-agent".into()),
            session_id: Some("ses_context".into()),
            env: vec![("JCODE_SPAWN_SWARM_ID".into(), "swarm-1".into())],
            client_terminal_env: vec![("TMUX_PANE".into(), "%12".into())],
            runtime_env: vec![
                ("JCODE_SOCKET".into(), "/tmp/new-pane.sock".into()),
                ("JCODE_RUNTIME_DIR".into(), "/tmp/new-pane-runtime".into()),
                ("JCODE_API_KEY".into(), "must-not-cross".into()),
            ],
            fresh_spawn: true,
        },
    )
    .await;
    assert!(contextual.ok, "{}", contextual.message);

    let legacy = request(
        path.clone(),
        CompanionRequest::SpawnTerminal {
            program: "/usr/bin/jcode".into(),
            args: vec!["--version".into()],
            cwd: "/work/no-context".into(),
            title: Some("plain window".into()),
            kind: Some("manual".into()),
            session_id: None,
            env: vec![("JCODE_SPAWN_SWARM_ID".into(), "swarm-2".into())],
            client_terminal_env: vec![("TMUX_PANE".into(), "%13".into())],
        },
    )
    .await;
    assert!(legacy.ok, "{}", legacy.message);
    server.await.unwrap();

    let captured = captured.lock().unwrap();
    assert_eq!(captured.len(), 2);
    let (contextual, cwd) = &captured[0];
    assert_eq!(contextual.program, PathBuf::from("/usr/bin/jcode"));
    assert_eq!(
        contextual.args,
        ["--resume", "ses_context", "--label", "work tree"]
    );
    assert_eq!(cwd, &PathBuf::from("/work/tree"));
    assert_eq!(contextual.title.as_deref(), Some("context window"));
    assert_eq!(contextual.kind.as_deref(), Some("swarm-agent"));
    assert_eq!(contextual.session_id.as_deref(), Some("ses_context"));
    assert_eq!(
        contextual.extra_env,
        [("JCODE_SPAWN_SWARM_ID".into(), "swarm-1".into())]
    );
    assert_eq!(
        contextual.client_terminal_env,
        [("TMUX_PANE".into(), "%12".into())]
    );
    assert!(contextual.fresh_spawn);
    assert_eq!(
        contextual.runtime_env,
        [
            ("JCODE_SOCKET".into(), "/tmp/new-pane.sock".into()),
            ("JCODE_RUNTIME_DIR".into(), "/tmp/new-pane-runtime".into()),
        ]
    );
    assert!(
        !contextual
            .runtime_env
            .iter()
            .any(|(key, _)| key == "JCODE_API_KEY")
    );

    let (legacy, cwd) = &captured[1];
    assert_eq!(legacy.program, PathBuf::from("/usr/bin/jcode"));
    assert_eq!(legacy.args, ["--version"]);
    assert_eq!(cwd, &PathBuf::from("/work/no-context"));
    assert_eq!(legacy.title.as_deref(), Some("plain window"));
    assert_eq!(legacy.kind.as_deref(), Some("manual"));
    assert_eq!(legacy.session_id, None);
    assert_eq!(
        legacy.extra_env,
        [("JCODE_SPAWN_SWARM_ID".into(), "swarm-2".into())]
    );
    assert_eq!(
        legacy.client_terminal_env,
        [("TMUX_PANE".into(), "%13".into())]
    );
    assert!(!legacy.fresh_spawn);
    assert!(legacy.runtime_env.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn bind_never_unlinks_an_unrelated_file_or_a_contended_socket() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("companion.sock");
    std::fs::write(&path, "not a socket").unwrap();
    assert!(bind(&path).await.is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "not a socket");
    std::fs::remove_file(&path).unwrap();

    let original = bind(&path).await.unwrap().identity;
    let _other_start = lock_socket_dir(&path).unwrap();
    assert!(bind(&path).await.is_err());
    assert_eq!(socket_identity(&path).unwrap(), Some(original));
}

#[cfg(unix)]
#[tokio::test]
async fn refuses_to_replace_a_live_companion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("companion.sock");
    let listener = bind(&path).await.unwrap().listener;
    let Err(error) = bind(&path).await else {
        panic!("second bind must fail");
    };
    assert!(error.to_string().contains("already running"), "{error:#}");
    // The original listener has not accepted or answered even the probe.
    listener.accept().await.unwrap();
    let original = socket_identity(&path).unwrap().unwrap();
    std::fs::remove_file(&path).unwrap();
    let replacement = bind(&path).await.unwrap().listener;
    remove_if_same_socket(&path, original).unwrap();
    jcode_transport::Stream::connect(&path).await.unwrap();
    replacement.accept().await.unwrap();
    drop(replacement);
    // A concurrent fork can briefly hold the listener open until exec.
    tokio::time::timeout(Duration::from_secs(2), async {
        while jcode_transport::Stream::connect(&path).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    drop(bind(&path).await.unwrap());
}
