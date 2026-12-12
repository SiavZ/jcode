//! Purpose: Keep usage probes off the socket reader and validate status arguments.
use super::super::{session_metadata::SocketClient, system_prompt::SystemPromptSocketFixture};
use super::*;
use serde_json::json;

#[tokio::test]
async fn blocked_usage_keeps_ping_cancel_and_invalid_arguments_responsive() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let fixture = SystemPromptSocketFixture::new();
    let mut client = SocketClient::new(&fixture);
    client.subscribe(&home, None).await;
    crate::server::account_usage::with_runtime_snapshot_blocked_for_test(async {
        for request in [
            json!({"type":"runtime_command","id":901,"command":"usage","args":[]}),
            json!({"type":"ping","id":902}),
            json!({"type":"cancel","id":903}),
            json!({"type":"runtime_command","id":904,"command":"usage","args":["invalid"]}),
        ] {
            client.send_raw(request).await;
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut observed = std::collections::HashSet::new();
            while observed.len() != 3 {
                let event = client.next_event().await;
                match event {
                    ServerEvent::Pong { id: 902, .. } => { observed.insert(902); }
                    ServerEvent::Ack { id: 903 } => { observed.insert(903); }
                    ServerEvent::Error { id: 904, message, .. } => {
                        assert!(message.contains("accepts only status"), "{message}");
                        observed.insert(904);
                    }
                    ServerEvent::RuntimeCommandResult { id: 901, .. } => panic!("probe bypassed held usage state"),
                    _ => {}
                }
            }
        }).await.expect("usage blocked socket controls or argument rejection");
    }).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let ServerEvent::RuntimeCommandResult { id: 901, command, .. } = client.next_event().await {
                assert_eq!(command, "usage");
                break;
            }
        }
    }).await.expect("usage did not finish after probe was released");
    client.close().await;
}
