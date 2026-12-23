// Purpose: Interrupt an in-progress daemon line read with another select branch.
// Invariants: Resume from the buffered prefix and decode the complete request exactly once.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_lifecycle_request_line_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use tokio::io::AsyncWriteExt;

#[tokio::test]
async fn request_line_survives_losing_a_select_mid_line() {
    // A prompt larger than one socket read arrives in pieces; bus events
    // win the daemon's select! between them.
    let (mut client, server) = tokio::io::duplex(64);
    let mut reader = BufReader::new(server);
    let mut frame = Vec::new();
    client
        .write_all(br#"{"type":"message","id":6,"#)
        .await
        .unwrap();
    tokio::select! {
        biased;
        read = read_request_line(&mut reader, &mut frame) => panic!("no full line yet: {read:?}"),
        _ = tokio::time::sleep(Duration::from_millis(50)) => {}
    }
    client.write_all(b"\"content\":\"hi\"}\n").await.unwrap();
    let line = read_request_line(&mut reader, &mut frame).await.unwrap();
    assert_eq!(
        line.as_deref(),
        Some("{\"type\":\"message\",\"id\":6,\"content\":\"hi\"}\n")
    );
}
