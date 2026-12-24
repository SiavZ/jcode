// Purpose: Test that retry attaches without local history leave the live clients connected.
// Invariants: Client identities must be unchanged after the burst.
// Outbound module/file tree:
// tests/e2e/burst_spawn/live_takeover.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/e2e/burst_spawn.rs
// └── tests/e2e/test_support/mod.rs
use super::{BurstAttachClientMetrics, burst_attach_resumed_client};
use crate::test_support::*;
use futures::future::join_all;
use std::path::PathBuf;

enum BurstAttachOutcome {
    Attached(BurstAttachClientMetrics),
    Rejected(String),
}

async fn burst_attach_resumed_client_with_options(
    socket_path: PathBuf,
    target_session_id: String,
    client_has_local_history: bool,
    allow_session_takeover: bool,
) -> Result<BurstAttachOutcome> {
    let mut client = wait_for_server_client(&socket_path).await?;
    let subscribe_start = Instant::now();
    let subscribe_id = client
        .subscribe_with_info(
            None,
            None,
            Some(target_session_id.clone()),
            client_has_local_history,
            allow_session_takeover,
        )
        .await?;

    let mut event_count = 0usize;
    let mut ack_count = 0usize;
    let mut history_count = 0usize;
    let mut done_count = 0usize;
    let mut other_count = 0usize;
    let mut returned_session_id = None;
    let mut history_message_count = 0usize;
    let mut provider_model = None;

    // Hosted CI runners intermittently stall a single socket read past 1s when
    // many burst clients contend for the runtime. Tolerate per-read timeouts and
    // only bound the total attach wait, mirroring the deflake applied elsewhere.
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let event = match timeout(Duration::from_secs(1), client.read_event()).await {
            Ok(result) => result?,
            Err(_) => continue,
        };
        event_count += 1;
        match event {
            ServerEvent::Ack { .. } => ack_count += 1,
            ServerEvent::History {
                id,
                session_id,
                messages,
                provider_model: event_provider_model,
                ..
            } if id == subscribe_id => {
                history_count += 1;
                returned_session_id = Some(session_id);
                history_message_count = messages.len();
                provider_model = event_provider_model;
            }
            ServerEvent::Done { id } if id == subscribe_id => {
                done_count += 1;
                let metrics = BurstAttachClientMetrics {
                    target_session_id,
                    returned_session_id: returned_session_id
                        .ok_or_else(|| anyhow::anyhow!("missing subscribe history event"))?,
                    attach_ms: subscribe_start.elapsed().as_millis(),
                    history_message_count,
                    provider_model,
                    event_count,
                    ack_count,
                    history_count,
                    done_count,
                    other_count,
                };
                drop(client);
                return Ok(BurstAttachOutcome::Attached(metrics));
            }
            ServerEvent::Error { id, message, .. } if id == subscribe_id => {
                return Ok(BurstAttachOutcome::Rejected(message));
            }
            _ => other_count += 1,
        }
    }

    anyhow::bail!(
        "timed out attaching resumed client to {} after {} events",
        target_session_id,
        event_count
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn burst_retry_takeover_without_local_history_keeps_existing_live_clients_connected()
-> Result<()> {
    let _env = setup_test_env()?;

    let runtime_dir = short_runtime_dir(format!(
        "jcode-burst-spawn-live-clients-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;
    let unique_suffix = runtime_dir
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("burst-live");
    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let live_session_count = 10usize;
    let mut live_session_ids = Vec::with_capacity(live_session_count);
    for idx in 0..live_session_count {
        let mut session = Session::create_with_id(
            format!("session_live_attach_{idx}_{unique_suffix}"),
            None,
            Some(format!("Live Attach {idx}")),
        );
        session.model = Some("burst-model".to_string());
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("resume me live {idx}"),
                cache_control: None,
            }],
        );
        session.add_message(
            Role::Assistant,
            vec![ContentBlock::Text {
                text: format!("live reply {idx}"),
                cache_control: None,
            }],
        );
        session.save()?;
        live_session_ids.push(session.id);
    }

    let provider = Arc::new(MockProvider::with_models(vec!["burst-model"]));
    let provider_dyn: Arc<dyn jcode::provider::Provider> = provider;
    let server_instance = server::Server::new_with_paths(
        provider_dyn,
        socket_path.clone(),
        debug_socket_path.clone(),
    );
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let mut live_clients = Vec::with_capacity(live_session_count);
    for session_id in live_session_ids.iter().cloned() {
        let (client, metrics) =
            burst_attach_resumed_client(socket_path.clone(), session_id.clone()).await?;
        assert_eq!(metrics.returned_session_id, session_id);
        live_clients.push((session_id, client));
    }

    // A client is `Done` (from its own perspective) slightly before the server
    // finishes registering it in `clients:map`. Wait until all live clients are
    // registered AND the map is stable across two reads before snapshotting it;
    // otherwise a retry burst can race a not-yet-settled live registration and
    // legitimately-but-nondeterministically take it over, flaking the assertion
    // below. (Was an intermittent CI failure under load.)
    wait_for_debug_client_count(
        &debug_socket_path,
        live_session_count,
        Duration::from_secs(10),
    )
    .await?;
    let initial_session_to_client = {
        let mut previous: Option<std::collections::HashMap<String, String>> = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot = client_id_map(
                &debug_run_command_json(debug_socket_path.clone(), "clients:map", None).await?,
            )?;
            if snapshot.len() == live_session_count && previous.as_ref() == Some(&snapshot) {
                break snapshot;
            }
            if Instant::now() >= deadline {
                break snapshot;
            }
            previous = Some(snapshot);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };

    let retry_results = join_all(live_session_ids.iter().map(|session_id| {
        let socket_path = socket_path.clone();
        async move {
            burst_attach_resumed_client_with_options(
                socket_path,
                session_id.to_string(),
                false,
                true,
            )
            .await
        }
    }))
    .await;

    for result in retry_results {
        match result? {
            BurstAttachOutcome::Attached(metrics) => {
                assert_eq!(metrics.returned_session_id, metrics.target_session_id);
                assert_eq!(metrics.history_count, 1);
                assert_eq!(metrics.done_count, 1);
            }
            BurstAttachOutcome::Rejected(message) => {
                anyhow::bail!("retry attach should succeed for live shared session: {message}");
            }
        }
    }

    // Each retry attaches as a short-lived observer and then drops, so after
    // the burst the server asynchronously drains those extra connections. The
    // invariant we actually care about is that none of the *original* live
    // client connections were superseded. Wait for the connection set to settle
    // back to exactly the live clients, then compare the set of live client ids.
    // (Comparing a session->client_id map directly is ill-defined here because
    // multiple connections can momentarily share a session id and the lossy map
    // collapses them, which flaked under CI load.)
    let initial_client_ids: std::collections::BTreeSet<String> =
        initial_session_to_client.values().cloned().collect();
    wait_for_debug_client_count(
        &debug_socket_path,
        live_session_count,
        Duration::from_secs(15),
    )
    .await?;
    let final_client_ids = {
        let mut previous: Option<std::collections::BTreeSet<String>> = None;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snapshot: std::collections::BTreeSet<String> = client_id_map(
                &debug_run_command_json(debug_socket_path.clone(), "clients:map", None).await?,
            )?
            .into_values()
            .collect();
            if snapshot.len() == live_session_count && previous.as_ref() == Some(&snapshot) {
                break snapshot;
            }
            if Instant::now() >= deadline {
                break snapshot;
            }
            previous = Some(snapshot);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    assert_eq!(
        final_client_ids, initial_client_ids,
        "existing live client connections should not be replaced during burst retries"
    );

    drop(live_clients);
    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    Ok(())
}
