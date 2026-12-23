// Purpose: Retire a worker while its terminal reply is blocked by a one-byte output buffer.
// Invariants: Wait for the complete newline-terminated error frame before EOF without running local tools.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/worker/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use tokio::io::AsyncReadExt;
use tokio::time::{Duration, timeout};

#[tokio::test]
async fn retiring_worker_flushes_a_backpressured_terminal_reply_before_eof() {
    let (mut input, reader) = tokio::io::duplex(1024);
    let (writer, mut output) = tokio::io::duplex(1);
    let lifecycle = WorkerLifecycle::default();
    let retire = lifecycle.retire.clone();
    let mut worker = tokio::spawn(run_worker_bound(reader, writer, false, None, lifecycle));
    // An unsupported tool gives a deterministic terminal result without
    // invoking any local tools. Only one byte can reach the peer at a time.
    let call = serde_json::json!({
        "type": "call", "id": 7, "name": "unsupported", "input": {},
        "session_id": "s", "message_id": "m", "tool_call_id": "t"
    });
    input
        .write_all(format!("{call}\n").as_bytes())
        .await
        .unwrap();
    let mut bytes = vec![0];
    timeout(Duration::from_secs(5), output.read_exact(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    retire.cancel();
    tokio::time::pause();
    assert!(timeout(Duration::from_secs(1), &mut worker).await.is_err());
    tokio::time::resume();
    timeout(Duration::from_secs(5), output.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    worker.await.unwrap().unwrap();
    assert_eq!(bytes.last(), Some(&b'\n'));
    assert!(matches!(
        serde_json::from_slice::<Frame>(&bytes).unwrap(),
        Frame::Result {
            id: 7,
            error: Some(_),
            ..
        }
    ));
}
