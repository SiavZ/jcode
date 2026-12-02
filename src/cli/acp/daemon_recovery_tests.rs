//! Purpose: Keep ACP prompts alive through transient daemon trouble.
//! Invariants: Fixtures use private streams and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/daemon_recovery_tests.rs
//! ├── crates/jcode-base/src/transport/mod.rs
//! └── src/cli/acp.rs
//! Inbound consuming file tree:
//! src/cli/acp/daemon_recovery_tests.rs
//! └── src/cli/acp.rs
use super::*;
use std::time::Duration;

#[tokio::test]
async fn prompt_survives_a_send_that_waits_past_the_deadline() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let mut session = DaemonSession::new("fixture".into(), reader, writer, 1);
    session.control_timeout = Duration::from_millis(50);
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(65536);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    session.prompt_running.store(true, Ordering::SeqCst);
    // Another request holds the wire past the deadline, as under heavy load.
    let busy = session.writer.lock().await;
    let prompt = session.clone();
    let task = tokio::spawn(async move {
        runtime
            .run_prompt(json!(1), prompt, "hello".into(), vec![], None)
            .await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(busy);
    let (read, mut write) = daemon.into_split();
    let mut read = BufReader::new(read);
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(2), read.read_line(&mut line))
        .await
        .expect("the prompt gave up instead of sending its message")
        .unwrap();
    let Request::Message { id, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("expected the prompt's message, got {line}");
    };
    write
        .write_all(format!("{}\n", json!({"type":"done","id":id})).as_bytes())
        .await
        .unwrap();
    task.await.unwrap().unwrap();
    let mut output = BufReader::new(capture);
    line.clear();
    output.read_line(&mut line).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["result"]["stopReason"],
        "end_turn"
    );
}
