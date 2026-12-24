// Purpose: Check token totals of one prompt across acks, retries and late receipts.
// Invariants: The daemon is a private stream.
// Outbound module/file tree:
// src/cli/acp/tests/prompt_usage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── src/cli/acp/tests.rs
use super::*;

/// Upstream 470d6bbb33's socket test on the fork's prompt fixture: counters before
/// the ack, partial snapshots and retries stay out of the turn totals.
#[tokio::test]
async fn prompt_usage_socket_scopes_acks_retries_and_late_receipts() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = Arc::new(DaemonSession::new("usage".into(), reader, writer, 1));
    session.ui_state.lock().await.provider_name = Some("Claude".into());
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(65536);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let (read, mut write) = daemon.into_split();
    let peer = tokio::spawn(async move {
        let mut read = BufReader::new(read);
        let id = loop {
            let mut line = String::new();
            read.read_line(&mut line).await.unwrap();
            if let Request::Message { id, .. } = serde_json::from_str(&line).unwrap() {
                break id;
            }
        };
        for event in [
            json!({"type":"tokens","input":900,"output":900}),
            json!({"type":"ack","id":id}),
            json!({"type":"tokens","input":0,"output":2,"pricing":{"status":"partial"}}),
            json!({"type":"tokens","input":10,"output":2,"cache_read_input":8,"prompt_tokens":10,"effective_budget":123}),
            json!({"type":"retry_rollback","attempt":1,"max":2}),
            json!({"type":"message_end"}),
            json!({"type":"tokens","input":1,"output":2,"cache_read_input":3,"prompt_tokens":4,"pricing":{"status":"metered","nanos":0}}),
            json!({"type":"done","id":id}),
        ] {
            write
                .write_all(format!("{event}\n").as_bytes())
                .await
                .unwrap();
        }
        write
    });
    session.prompt_running.store(true, Ordering::SeqCst);
    let prompt = runtime.run_prompt(json!(1), session.clone(), "count".into(), vec![], None);
    tokio::time::timeout(std::time::Duration::from_secs(5), prompt)
        .await
        .expect("prompt timed out")
        .unwrap();
    drop(peer.await.unwrap());
    let mut lines = BufReader::new(capture).lines();
    let mut updates = Vec::new();
    let result = loop {
        let line = lines.next_line().await.unwrap().expect("prompt result");
        let frame: Value = serde_json::from_str(&line).unwrap();
        if frame["id"] == 1 {
            break frame;
        }
        if frame["params"]["update"]["sessionUpdate"] == "usage_update" {
            updates.push(frame["params"]["update"].clone());
        }
    };
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert_eq!(
        updates[0],
        json!({"sessionUpdate":"usage_update","used":10,"size":123})
    );
    assert_eq!(updates[1]["used"], 4);
    // The fork's ACP convention (usage.rs): inputTokens excludes the 11 cached reads.
    assert_eq!(
        result["result"]["usage"],
        json!({"inputTokens":3,"outputTokens":4,"totalTokens":18,"cachedReadTokens":11})
    );
}
