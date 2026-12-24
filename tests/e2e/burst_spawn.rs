// Purpose: Hold the resumed-client attach helper and test detach and reattach of many clients.
// Invariants: A single slow read is tolerated. Only the total attach time is bounded.
// Outbound module/file tree:
// tests/e2e/burst_spawn.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/e2e/burst_spawn/live_takeover.rs
// ├── tests/e2e/burst_spawn/resume_stress.rs
// └── tests/e2e/test_support/mod.rs
use crate::test_support::*;
use futures::future::join_all;
use std::path::PathBuf;

mod live_takeover;
mod resume_stress;

#[derive(Debug)]
struct BurstAttachClientMetrics {
    target_session_id: String,
    returned_session_id: String,
    attach_ms: u128,
    history_message_count: usize,
    provider_model: Option<String>,
    event_count: usize,
    ack_count: usize,
    history_count: usize,
    done_count: usize,
    other_count: usize,
}

async fn burst_attach_resumed_client(
    socket_path: PathBuf,
    target_session_id: String,
) -> Result<(server::Client, BurstAttachClientMetrics)> {
    let mut client = wait_for_server_client(&socket_path).await?;
    let subscribe_start = Instant::now();
    let subscribe_id = client
        .subscribe_with_info(None, None, Some(target_session_id.clone()), false, false)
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
                return Ok((client, metrics));
            }
            ServerEvent::Error { id, message, .. } if id == subscribe_id => {
                anyhow::bail!("subscribe failed for {}: {}", target_session_id, message);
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
async fn burst_attach_detach_reattach_restores_live_clients_cleanly() -> Result<()> {
    let _env = setup_test_env()?;

    let runtime_dir = short_runtime_dir(format!(
        "jcode-burst-spawn-reattach-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&runtime_dir)?;
    let unique_suffix = runtime_dir
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("burst-reattach");
    let socket_path = runtime_dir.join("jcode.sock");
    let debug_socket_path = runtime_dir.join("jcode-debug.sock");

    let burst_size = 6usize;
    let mut session_ids = Vec::with_capacity(burst_size);
    for idx in 0..burst_size {
        let mut session = Session::create_with_id(
            format!("session_burst_reattach_{idx}_{unique_suffix}"),
            None,
            Some(format!("Burst Reattach {idx}")),
        );
        session.model = Some("burst-model".to_string());
        session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("resume me reattach {idx}"),
                cache_control: None,
            }],
        );
        session.add_message(
            Role::Assistant,
            vec![ContentBlock::Text {
                text: format!("reattach reply {idx}"),
                cache_control: None,
            }],
        );
        session.save()?;
        session_ids.push(session.id);
    }

    let provider = Arc::new(MockProvider::with_models(vec!["burst-model"]));
    let provider_dyn: Arc<dyn jcode::provider::Provider> = provider;
    let server_instance = server::Server::new_with_paths(
        provider_dyn,
        socket_path.clone(),
        debug_socket_path.clone(),
    );
    let server_handle = tokio::spawn(async move { server_instance.run().await });

    let initial_results = join_all(session_ids.iter().map(|session_id| {
        let socket_path = socket_path.clone();
        async move { burst_attach_resumed_client(socket_path, session_id.to_string()).await }
    }))
    .await;

    let mut initial_clients = Vec::with_capacity(burst_size);
    for result in initial_results {
        let (client, metrics) = result?;
        assert_eq!(metrics.returned_session_id, metrics.target_session_id);
        initial_clients.push(client);
    }
    wait_for_debug_client_count(&debug_socket_path, burst_size, Duration::from_secs(5)).await?;

    drop(initial_clients);
    wait_for_debug_client_count(&debug_socket_path, 0, Duration::from_secs(5)).await?;

    let reattach_results = join_all(session_ids.iter().map(|session_id| {
        let socket_path = socket_path.clone();
        async move { burst_attach_resumed_client(socket_path, session_id.to_string()).await }
    }))
    .await;

    let mut reattached_clients = Vec::with_capacity(burst_size);
    for result in reattach_results {
        let (client, metrics) = result?;
        assert_eq!(metrics.returned_session_id, metrics.target_session_id);
        assert_eq!(metrics.history_count, 1);
        assert_eq!(metrics.done_count, 1);
        reattached_clients.push(client);
    }
    wait_for_debug_client_count(&debug_socket_path, burst_size, Duration::from_secs(5)).await?;

    drop(reattached_clients);
    abort_server_and_cleanup(&server_handle, &socket_path, &debug_socket_path);

    Ok(())
}
