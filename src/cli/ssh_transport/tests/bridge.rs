// Purpose: Check the handshake, the daemon probe and the stdio bridge.
// Invariants: Bytes that follow the handshake are kept.
// Outbound module/file tree:
// src/cli/ssh_transport/tests/bridge.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── src/cli/ssh_transport/tests.rs
use super::*;

#[tokio::test]
async fn handshake_preserves_following_native_bytes() {
    let wire = hello() + "{\"event\":\"native\"}\n";
    let mut reader = BufReader::new(wire.as_bytes());
    let header = read_handshake(&mut reader).await.unwrap();
    assert_eq!(header.working_dir, "/remote/home");
    let mut remainder = String::new();
    reader.read_to_string(&mut remainder).await.unwrap();
    assert_eq!(remainder, "{\"event\":\"native\"}\n");
}

#[tokio::test]
async fn handshake_rejects_contamination_unknown_protocol_and_oversize() {
    for wire in [
        "Welcome!\n".to_owned() + &hello(),
        hello().replace("\"protocol\":1", "\"protocol\":99"),
        "x".repeat(HANDSHAKE_LIMIT + 1),
        String::new(),
    ] {
        let mut reader = BufReader::new(wire.as_bytes());
        assert!(read_handshake(&mut reader).await.is_err());
    }
}

#[tokio::test]
async fn bridge_exchanges_native_frames_and_exits_when_daemon_dies() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (client, bridge) = tokio::io::duplex(4096);
    let (input, output) = tokio::io::split(bridge);
    let task = tokio::spawn(bridge_stream(input, output, socket));
    let (daemon, _) = listener.accept().await.unwrap();
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    read.read_line(&mut line).await.unwrap();
    assert_eq!(line, "{\"type\":\"ping\",\"id\":0}\n");
    write
        .write_all(b"{\"type\":\"pong\",\"id\":0,\"native_ssh_protocol\":1}\n")
        .await
        .unwrap();
    let (mut client_read, mut client_write) = tokio::io::split(client);
    let mut client_read = BufReader::new(&mut client_read);
    read_handshake(&mut client_read).await.unwrap();
    client_write
        .write_all(b"{\"type\":\"ping\",\"id\":1}\n")
        .await
        .unwrap();
    line.clear();
    read.read_line(&mut line).await.unwrap();
    assert!(line.contains("ping"));
    write
        .write_all(b"{\"type\":\"pong\",\"id\":1}\n")
        .await
        .unwrap();
    line.clear();
    client_read.read_line(&mut line).await.unwrap();
    assert!(line.contains("pong"));
    drop(read);
    drop(write);
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    // client_write deliberately remains open: daemon EOF must still exit.
    drop(client_write);
}

#[tokio::test]
async fn bridge_forwards_background_tool_before_busy_tool_completes() {
    use crate::protocol::{Request, ServerEvent};

    // Exercise the production remote stdio bridge, not a JSON echo. The
    // mock daemon deliberately keeps its tool unfinished until the client
    // receives the background acknowledgement. Waiting for tool completion
    // (or EOF) before forwarding either direction therefore deadlocks.
    tokio::time::timeout(Duration::from_secs(2), async {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("daemon.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let (client, bridge) = tokio::io::duplex(4096);
        let (input, output) = tokio::io::split(bridge);
        let bridge_task = tokio::spawn(bridge_stream(input, output, socket));
        let (finished, finish_tool) = tokio::sync::oneshot::channel();

        let daemon = async {
            let (daemon, _) = listener.accept().await.unwrap();
            let (read, mut write) = daemon.into_split();
            let mut read = BufReader::new(read);
            let mut line = String::new();
            read.read_line(&mut line).await.unwrap();
            assert!(matches!(
                serde_json::from_str::<Request>(&line).unwrap(),
                Request::Ping { id: 0 }
            ));
            write
                .write_all(b"{\"type\":\"pong\",\"id\":0,\"native_ssh_protocol\":1}\n")
                .await
                .unwrap();
            let event = ServerEvent::ToolExec {
                id: "busy-tool".into(),
                name: "bash".into(),
            };
            let frame = serde_json::to_string(&event).unwrap() + "\n";
            write.write_all(frame.as_bytes()).await.unwrap();

            // No ToolDone or further output: the download copy is pending
            // while the upload must still deliver the control request.
            line.clear();
            assert!(read.read_line(&mut line).await.unwrap() > 0);
            assert!(matches!(
                serde_json::from_str::<Request>(&line).unwrap(),
                Request::BackgroundTool { id: 73 }
            ));
            let event = ServerEvent::BackgroundToolResult {
                id: 73,
                moved: true,
                tool_call_id: Some("busy-tool".into()),
                tool_name: Some("bash".into()),
            };
            let frame = serde_json::to_string(&event).unwrap() + "\n";
            write.write_all(frame.as_bytes()).await.unwrap();
            finish_tool.await.unwrap();
            let event = ServerEvent::ToolDone {
                id: "busy-tool".into(),
                name: "bash".into(),
                output: "finished after background acknowledgement".into(),
                error: None,
            };
            let frame = serde_json::to_string(&event).unwrap() + "\n";
            write.write_all(frame.as_bytes()).await.unwrap();
        };
        let client = async {
            let (read, mut write) = tokio::io::split(client);
            let mut read = BufReader::new(read);
            read_handshake(&mut read).await.unwrap();
            let mut line = String::new();
            read.read_line(&mut line).await.unwrap();
            assert!(matches!(
                serde_json::from_str::<ServerEvent>(&line).unwrap(),
                ServerEvent::ToolExec { id, .. } if id == "busy-tool"
            ));
            let frame = serde_json::to_string(&Request::BackgroundTool { id: 73 }).unwrap() + "\n";
            write.write_all(frame.as_bytes()).await.unwrap();
            // Keep stdin open throughout: interactive requests cannot rely
            // on EOF to flush, and the tool is still blocked on our signal.
            line.clear();
            read.read_line(&mut line).await.unwrap();
            assert!(matches!(
                serde_json::from_str::<ServerEvent>(&line).unwrap(),
                ServerEvent::BackgroundToolResult {
                    id: 73, moved: true, tool_call_id: Some(id), tool_name: Some(name)
                } if id == "busy-tool" && name == "bash"
            ));
            finished.send(()).unwrap();
            line.clear();
            read.read_line(&mut line).await.unwrap();
            assert!(matches!(
                serde_json::from_str::<ServerEvent>(&line).unwrap(),
                ServerEvent::ToolDone { id, .. } if id == "busy-tool"
            ));
            bridge_task.await.unwrap().unwrap();
            drop(write);
        };
        tokio::join!(daemon, client);
    })
    .await
    .expect("native SSH must forward BackgroundTool and its reply while the tool is busy");
}

#[tokio::test]
async fn bridge_does_not_claim_handshake_without_daemon() {
    let (client, bridge) = tokio::io::duplex(1024);
    let (input, output) = tokio::io::split(bridge);
    let directory = tempfile::tempdir().unwrap();
    assert!(
        bridge_stream(input, output, directory.path().join("missing.sock"))
            .await
            .is_err()
    );
    let mut client = client;
    let mut output = Vec::new();
    client.read_to_end(&mut output).await.unwrap();
    assert!(output.is_empty());
}

#[tokio::test]
async fn stdio_eof_half_closes_daemon_and_drains_last_reply() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let (client, bridge) = tokio::io::duplex(4096);
    let (input, output) = tokio::io::split(bridge);
    let task = tokio::spawn(bridge_stream(input, output, socket));
    let (daemon, _) = listener.accept().await.unwrap();
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    read.read_line(&mut line).await.unwrap();
    write
        .write_all(b"{\"type\":\"pong\",\"id\":0,\"native_ssh_protocol\":1}\n")
        .await
        .unwrap();
    let (read_client, mut write_client) = tokio::io::split(client);
    let mut read_client = BufReader::new(read_client);
    read_handshake(&mut read_client).await.unwrap();
    write_client
        .write_all(b"{\"type\":\"ping\",\"id\":1}\n")
        .await
        .unwrap();
    write_client.shutdown().await.unwrap();
    line.clear();
    read.read_line(&mut line).await.unwrap();
    assert!(line.contains("ping"));
    line.clear();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), read.read_line(&mut line))
            .await
            .unwrap()
            .unwrap(),
        0
    );
    // Deliberately reply only after observing the client's write EOF.
    write
        .write_all(b"{\"type\":\"pong\",\"id\":1}\n")
        .await
        .unwrap();
    drop(write);
    drop(read);
    read_client.read_to_string(&mut line).await.unwrap();
    assert!(line.contains("pong"));
    tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn daemon_capability_requires_supported_protocol_and_matching_ping() {
    for frame in [
        "{\"type\":\"pong\",\"id\":0}\n",
        "{\"type\":\"pong\",\"id\":0,\"native_ssh_protocol\":2}\n",
        "{\"type\":\"pong\",\"id\":1,\"native_ssh_protocol\":1}\n",
    ] {
        let mut reader = BufReader::new(frame.as_bytes());
        let mut sink = tokio::io::sink();
        let error = verify_daemon_protocol(&mut reader, &mut sink)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("update/reload"));
    }
    let frame = b"{\"type\":\"pong\",\"id\":0,\"native_ssh_protocol\":1}\nnative-frame\n";
    let mut reader = BufReader::new(&frame[..]);
    verify_daemon_protocol(&mut reader, &mut tokio::io::sink())
        .await
        .unwrap();
    let mut remaining = String::new();
    reader.read_to_string(&mut remaining).await.unwrap();
    assert_eq!(remaining, "native-frame\n");
}
