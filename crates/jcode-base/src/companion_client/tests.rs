// Purpose: Round-trip terminal requests and exercise missing, slow and failed companion replies.
// Invariants: Keep the legacy decoder independent and use temporary local sockets for transport cases.
// Outbound module/file tree:
// crates/jcode-base/src/companion_client/tests.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── external: serde [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[cfg(all(test, unix))]
use std::io::{BufRead, BufReader, Write};

#[test]
fn requests_round_trip_as_tagged_json() {
    let request = CompanionRequest::SpawnTerminal {
        program: "/usr/bin/jcode".into(),
        args: vec!["--resume".into(), "ses_1".into()],
        cwd: "/tmp".into(),
        title: Some("jcode".into()),
        kind: Some("resume".into()),
        session_id: Some("ses_1".into()),
        env: vec![("JCODE_SPAWN_SWARM_ID".into(), "s".into())],
        client_terminal_env: vec![("TMUX".into(), "x".into())],
    };
    let json = serde_json::to_string(&request).unwrap();
    assert!(json.starts_with("{\"op\":\"spawn_terminal\""));
    assert_eq!(
        serde_json::from_str::<CompanionRequest>(&json).unwrap(),
        request
    );
    let open: CompanionRequest =
        serde_json::from_str(r#"{"op":"open","target":"https://example.com"}"#).unwrap();
    assert_eq!(
        open,
        CompanionRequest::Open {
            target: "https://example.com".into()
        }
    );
}

#[test]
fn contextual_terminal_requests_use_a_distinct_filtered_wire_variant() {
    let command = crate::terminal_launch::TerminalCommand::new(
        "/usr/bin/jcode",
        vec!["--resume".into(), "ses_context".into()],
    )
    .title("context window")
    .kind("swarm-agent")
    .session_id("ses_context")
    .fresh_spawn()
    .spawn_env("JCODE_SPAWN_SWARM_ID", "swarm-1")
    .client_terminal_env(vec![("TMUX_PANE".into(), "%12".into())])
    .runtime_env(vec![
        ("JCODE_HOME".into(), "/tmp/jcode home".into()),
        ("JCODE_SOCKET".into(), "/tmp/connected.sock".into()),
        ("JCODE_API_KEY".into(), "never-send".into()),
    ]);
    let request = CompanionRequest::spawn_terminal(&command, std::path::Path::new("/work"));
    let CompanionRequest::SpawnTerminalWithRuntime {
        program,
        args,
        cwd,
        title,
        kind,
        session_id,
        env,
        client_terminal_env,
        fresh_spawn,
        runtime_env,
    } = request
    else {
        panic!("runtime identity must select the explicit contextual variant");
    };
    assert_eq!(program, PathBuf::from("/usr/bin/jcode"));
    assert_eq!(args, ["--resume", "ses_context"]);
    assert_eq!(cwd, PathBuf::from("/work"));
    assert_eq!(title.as_deref(), Some("context window"));
    assert_eq!(kind.as_deref(), Some("swarm-agent"));
    assert_eq!(session_id.as_deref(), Some("ses_context"));
    assert!(fresh_spawn);
    assert_eq!(env, [("JCODE_SPAWN_SWARM_ID".into(), "swarm-1".into())]);
    assert_eq!(client_terminal_env, [("TMUX_PANE".into(), "%12".into())]);
    assert_eq!(
        runtime_env,
        [
            ("JCODE_HOME".into(), "/tmp/jcode home".into()),
            ("JCODE_SOCKET".into(), "/tmp/connected.sock".into()),
        ]
    );

    let contextual = CompanionRequest::SpawnTerminalWithRuntime {
        program,
        args,
        cwd,
        title,
        kind,
        session_id,
        env,
        client_terminal_env,
        fresh_spawn,
        runtime_env: vec![
            ("JCODE_SOCKET".into(), "/tmp/connected.sock".into()),
            ("JCODE_API_KEY".into(), "must-filter-at-wire".into()),
        ],
    };
    let wire = serde_json::to_value(&contextual).unwrap();
    assert_eq!(wire["op"], "spawn_terminal_with_runtime");
    assert_eq!(
        wire["runtime_env"],
        serde_json::json!([["JCODE_SOCKET", "/tmp/connected.sock"]])
    );
    let old_spawn = serde_json::to_value(CompanionRequest::spawn_terminal(
        &crate::terminal_launch::TerminalCommand::new("jcode", vec!["--resume".into()]),
        std::path::Path::new("/work"),
    ))
    .unwrap();
    assert_eq!(old_spawn["op"], "spawn_terminal");
    assert!(old_spawn.get("runtime_env").is_none());
    assert!(
        serde_json::from_str::<CompanionRequest>(
            r#"{"op":"spawn_terminal","program":"jcode","args":[],"cwd":"/work"}"#
        )
        .is_ok()
    );

    let unsupported_variant = serde_json::to_value(&contextual).unwrap();
    assert_eq!(unsupported_variant["op"], "spawn_terminal_with_runtime");
    let old_peer_error = serde_json::from_value::<OldCompanionRequest>(unsupported_variant)
        .expect_err("old peers reject unknown operation names");
    assert!(old_peer_error.to_string().contains("unknown variant"));

    let decoded: CompanionRequest = serde_json::from_value(serde_json::json!({
        "op": "spawn_terminal_with_runtime",
        "program": "jcode",
        "args": [],
        "cwd": "/work",
        "runtime_env": [["JCODE_SOCKET", "/tmp/ok.sock"], ["JCODE_API_KEY", "drop"]]
    }))
    .unwrap();
    let CompanionRequest::SpawnTerminalWithRuntime { runtime_env, .. } = decoded else {
        panic!("decoded contextual request variant");
    };
    assert_eq!(
        runtime_env,
        [("JCODE_SOCKET".into(), "/tmp/ok.sock".into())]
    );
}

#[cfg(unix)]
#[test]
fn missing_socket_reports_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let error = request_at(
        &dir.path().join("none.sock"),
        &CompanionRequest::Status,
        Duration::from_millis(100),
    )
    .unwrap_err();
    assert!(matches!(error, CompanionError::Unavailable));
}

#[cfg(unix)]
#[tokio::test]
async fn slow_response_respects_short_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slow.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let peer = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        for _ in 0..20 {
            if stream.write_all(b" ").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let start = std::time::Instant::now();
    let error =
        request_at(&path, &CompanionRequest::Status, Duration::from_millis(100)).unwrap_err();
    assert!(
        matches!(error, CompanionError::Io(ref err) if matches!(err.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock))
    );
    assert!(start.elapsed() < Duration::from_millis(800));
    peer.join().unwrap();
}

#[cfg(unix)]
#[test]
fn failed_reply_maps_to_failed_error() {
    use std::os::unix::net::UnixListener;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("c.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.contains("\"op\":\"open\""));
        let reply = serde_json::to_string(&CompanionResponse::error("no opener")).unwrap();
        (&stream)
            .write_all(format!("{reply}\n").as_bytes())
            .unwrap();
    });
    let error = request_at(
        &path,
        &CompanionRequest::Open { target: "x".into() },
        Duration::from_secs(2),
    )
    .unwrap_err();
    server.join().unwrap();
    assert!(matches!(error, CompanionError::Failed(ref m) if m == "no opener"));
}

#[derive(Debug, Deserialize)]
#[expect(
    dead_code,
    reason = "reference legacy wire schema used only to check rejection of new variants"
)]
#[serde(tag = "op", rename_all = "snake_case")]
enum OldCompanionRequest {
    Status,
    Open {
        target: String,
    },
    Reveal {
        path: PathBuf,
    },
    SpawnTerminal {
        program: PathBuf,
        args: Vec<String>,
        cwd: PathBuf,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        env: Vec<(String, String)>,
        #[serde(default)]
        client_terminal_env: Vec<(String, String)>,
    },
    PowerActivity {
        active: bool,
    },
}
