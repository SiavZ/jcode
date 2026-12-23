// Purpose: Exercise user-response registration through subscribe, resume and disconnect on shared sessions.
// Invariants: Retain support while another capable renderer remains and remove it after the last one leaves.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_response_registry_tests.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/client_response_capability_tests.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Verify live, restored, and cleared sessions use their canonical independent registries.
use super::*;
#[tokio::test]
async fn user_response_multiclient_subscribe_resume_and_disconnect() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider_template: Arc<dyn Provider> = Arc::new(SdkCallbackProvider::default());
    let sessions: SessionAgents = Arc::new(crate::server::session_manager::SessionManager::new());
    let global_session_id = Arc::new(RwLock::new(String::new()));
    let client_count = Arc::new(RwLock::new(0usize));
    let client_connections = Arc::new(RwLock::new(HashMap::new()));
    let swarm_members = Arc::new(RwLock::new(HashMap::new()));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::new()));
    let shared_context = Arc::new(RwLock::new(HashMap::new()));
    let swarm_plans = Arc::new(RwLock::new(HashMap::new()));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::new()));
    let file_touch = FileTouchService::new();
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::new()));
    let channel_subscriptions_by_session = Arc::new(RwLock::new(HashMap::new()));
    let client_debug_state = Arc::new(RwLock::new(ClientDebugState::default()));
    let (debug_response_tx, _) = broadcast::channel(8);
    let event_history = Arc::new(RwLock::new(std::collections::VecDeque::new()));
    let event_counter = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (swarm_event_tx, _) = broadcast::channel(8);
    let (global_event_tx, _) = broadcast::channel(8);
    let global_is_processing = Arc::new(RwLock::new(false));
    let shutdown_signals = Arc::new(RwLock::new(HashMap::new()));
    let soft_interrupt_queues: SessionInterruptQueues = Arc::new(RwLock::new(HashMap::new()));
    let mcp_pool = Arc::new(crate::mcp::SharedMcpPool::new(Default::default()));
    let connect = || {
        let (server_stream, client_stream) = crate::transport::Stream::pair().unwrap();
        let task = tokio::spawn(handle_client(
            server_stream,
            sessions.clone(),
            global_event_tx.clone(),
            provider_template.clone(),
            global_is_processing.clone(),
            global_session_id.clone(),
            client_count.clone(),
            client_connections.clone(),
            swarm_members.clone(),
            swarms_by_id.clone(),
            shared_context.clone(),
            swarm_plans.clone(),
            swarm_coordinators.clone(),
            file_touch.clone(),
            channel_subscriptions.clone(),
            channel_subscriptions_by_session.clone(),
            client_debug_state.clone(),
            debug_response_tx.clone(),
            event_history.clone(),
            event_counter.clone(),
            swarm_event_tx.clone(),
            "jcode-test".into(),
            "test".into(),
            mcp_pool.clone(),
            shutdown_signals.clone(),
            soft_interrupt_queues.clone(),
            AwaitMembersRuntime::default(),
            SwarmMutationRuntime::default(),
        ));
        let (reader, writer) = client_stream.into_split();
        (task, BufReader::new(reader), writer)
    };
    let subscribe = |id, target: Option<&str>, supports| {
        json!({
            "type":"subscribe", "id":id, "working_dir":home._home.path(),
            "target_session_id":target, "supports_user_response":supports,
            "supports_pdf_panels":true,
        })
    };

    let (desktop_task, mut desktop_reader, mut desktop_writer) = connect();
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(1, None, true),
    )
    .await;
    let source = sessions.read().await.keys().next().unwrap().clone();
    catalog(&mut desktop_reader, &mut desktop_writer, true).await;

    let (tui_task, mut tui_reader, mut tui_writer) = connect();
    done(
        &mut tui_reader,
        &mut tui_writer,
        subscribe(2, Some(&source), false),
    )
    .await;
    catalog(&mut tui_reader, &mut tui_writer, true).await;
    // Repeated non-supporting snapshots must not override the Desktop.
    done(&mut tui_reader, &mut tui_writer, subscribe(3, None, false)).await;
    catalog(&mut tui_reader, &mut tui_writer, true).await;

    let (second_task, mut second_reader, mut second_writer) = connect();
    done(
        &mut second_reader,
        &mut second_writer,
        subscribe(4, Some(&source), true),
    )
    .await;
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(5, None, false),
    )
    .await;
    catalog(&mut tui_reader, &mut tui_writer, true).await;
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(51, None, true),
    )
    .await;
    // Disconnecting one Desktop must leave the other responder available.
    drop(second_reader);
    drop(second_writer);
    connection_count(&client_connections, 2).await;
    catalog(&mut tui_reader, &mut tui_writer, true).await;
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(52, None, false),
    )
    .await;
    catalog(&mut tui_reader, &mut tui_writer, false).await;
    tokio::time::timeout(Duration::from_secs(10), second_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(6, None, true),
    )
    .await;
    catalog(&mut tui_reader, &mut tui_writer, true).await;
    let (target_task, mut target_reader, mut target_writer) = connect();
    done(
        &mut target_reader,
        &mut target_writer,
        subscribe(7, None, false),
    )
    .await;
    let target = sessions
        .read()
        .await
        .keys()
        .find(|id| **id != source)
        .unwrap()
        .clone();
    catalog(&mut target_reader, &mut target_writer, false).await;

    // Resume carries this connection's support to the target and removes it
    // from the old session, whose non-supporting subscriber remains attached.
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        json!({
            "type":"resume_session", "id":8, "session_id":target,
        }),
    )
    .await;
    catalog(&mut tui_reader, &mut tui_writer, false).await;
    catalog(&mut target_reader, &mut target_writer, true).await;
    done(
        &mut target_reader,
        &mut target_writer,
        subscribe(9, None, false),
    )
    .await;
    catalog(&mut target_reader, &mut target_writer, true).await;

    // Explicit detach withdraws capability before the socket actually closes.
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        json!({
            "type":"prepare_disconnect", "id":10,
        }),
    )
    .await;
    catalog(&mut target_reader, &mut target_writer, false).await;
    done(
        &mut desktop_reader,
        &mut desktop_writer,
        subscribe(11, None, true),
    )
    .await;
    catalog(&mut target_reader, &mut target_writer, true).await;
    drop(desktop_reader);
    drop(desktop_writer);
    connection_count(&client_connections, 2).await;
    catalog(&mut target_reader, &mut target_writer, false).await;
    tokio::time::timeout(Duration::from_secs(10), desktop_task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    // Clearing a creator must not share its new registry with the source viewer.
    let previous_ids: HashSet<_> = sessions.read().await.keys().cloned().collect();
    let (creator_task, mut creator_reader, mut creator_writer) = connect();
    done(
        &mut creator_reader,
        &mut creator_writer,
        subscribe(12, None, false),
    )
    .await;
    let shared_source = sessions
        .read()
        .await
        .keys()
        .find(|id| !previous_ids.contains(*id))
        .unwrap()
        .clone();
    let (viewer_task, mut viewer_reader, mut viewer_writer) = connect();
    done(
        &mut viewer_reader,
        &mut viewer_writer,
        subscribe(13, Some(&shared_source), true),
    )
    .await;
    catalog(&mut creator_reader, &mut creator_writer, true).await;
    catalog(&mut viewer_reader, &mut viewer_writer, true).await;

    // Restoring a disk-only target must also leave the source registry private.
    let mut disk_target =
        crate::session::Session::create_with_id("capability-disk-target".into(), None, None);
    disk_target.save_prepared().unwrap();
    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"resume_session", "id":14, "session_id":disk_target.id}),
    )
    .await;
    catalog(&mut creator_reader, &mut creator_writer, false).await;
    catalog(&mut viewer_reader, &mut viewer_writer, true).await;

    // A later Subscribe must update this restored Agent's MCP registry.
    let next_project = home._home.path().join("post-resume-project");
    write_mcp_config(&next_project, "post-resume-marker");
    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"subscribe", "id":141, "working_dir":next_project,
            "supports_user_response":false}),
    )
    .await;
    let restored_agent = sessions.read().await.get(&disk_target.id).unwrap().clone();
    let registry = restored_agent.lock().await.registry();
    assert!(
        mcp_servers(&registry, &disk_target.id, &next_project)
            .await
            .contains("post-resume-marker")
    );
    done(
        &mut viewer_reader,
        &mut viewer_writer,
        json!({"type":"subscribe", "id":15, "target_session_id":disk_target.id,
            "working_dir":next_project, "supports_user_response":true}),
    )
    .await;
    catalog(&mut creator_reader, &mut creator_writer, true).await;

    // Busy attachment stays responsive; its MCP catalog changes after the turn.
    let live_project = home._home.path().join("live-project-b");
    write_mcp_config(&live_project, "live-project-marker");
    let live_agent = sessions.read().await.get(&target).unwrap().clone();
    let busy = live_agent.lock().await;
    let live_registry = busy.registry();
    let mut snapshot = busy.session_for_split().clone();
    snapshot.save_prepared().unwrap();
    send(
        &mut creator_writer,
        json!({"type":"subscribe", "id":151,
        "target_session_id":target, "working_dir":live_project,
        "supports_user_response":false}),
    )
    .await;
    until(&mut creator_reader, |event| {
        matches!(event, ServerEvent::Done { id: 151 })
    })
    .await;
    send(&mut creator_writer, json!({"type":"ping", "id":152})).await;
    until(&mut creator_reader, |event| {
        matches!(event, ServerEvent::Pong { id: 152, .. })
    })
    .await;
    let source_tools = mcp_servers(&registry, &disk_target.id, &next_project).await;
    let target_tools_while_busy = mcp_servers(&live_registry, &target, &live_project).await;
    drop(busy);
    assert!(
        source_tools.contains("post-resume-marker"),
        "{source_tools}"
    );
    assert!(
        !source_tools.contains("live-project-marker"),
        "{source_tools}"
    );
    assert!(
        !target_tools_while_busy.contains("live-project-marker"),
        "MCP catalog changed during the held turn: {target_tools_while_busy}"
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while !mcp_servers(&live_registry, &target, &live_project)
            .await
            .contains("live-project-marker")
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("target canonical MCP registry did not reconcile after the turn");

    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"subscribe", "id":153,
        "target_session_id":disk_target.id, "working_dir":next_project,
        "supports_user_response":false}),
    )
    .await;
    // Explicit Resume uses this connection's cwd, but must mutate only B's map.
    write_mcp_config(&next_project, "explicit-resume-marker");
    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"resume_session", "id":154, "session_id":target}),
    )
    .await;
    let source_tools = mcp_servers(&registry, &disk_target.id, &next_project).await;
    assert!(
        source_tools.contains("post-resume-marker"),
        "{source_tools}"
    );
    assert!(
        !source_tools.contains("explicit-resume-marker"),
        "{source_tools}"
    );
    assert!(
        mcp_servers(&live_registry, &target, &next_project)
            .await
            .contains("explicit-resume-marker")
    );
    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"subscribe", "id":155,
        "target_session_id":disk_target.id, "working_dir":next_project,
        "supports_user_response":false}),
    )
    .await;
    catalog(&mut creator_reader, &mut creator_writer, true).await;

    done(
        &mut creator_reader,
        &mut creator_writer,
        json!({"type":"clear", "id":16}),
    )
    .await;
    catalog(&mut creator_reader, &mut creator_writer, false).await;
    catalog(&mut viewer_reader, &mut viewer_writer, true).await;

    // Avoid idle unsaved-session grace timers in this isolated fixture.
    sessions.clear_for_test().await;
    drop(tui_reader);
    drop(tui_writer);
    drop(target_reader);
    drop(target_writer);
    drop(creator_reader);
    drop(creator_writer);
    drop(viewer_reader);
    drop(viewer_writer);
    for task in [tui_task, target_task, creator_task, viewer_task] {
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}
