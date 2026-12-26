// Purpose: Construct server resources, restore swarm state and publish listener readiness.
// Invariants: Start both accept loops before signaling readiness and defer expensive recovery until afterward.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/ambient_runner.rs
// ├── crates/jcode-app-core/src/server/await_members_state.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/lane_dispatch.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/server_name_config.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-app-core/src/server/worker_revive.rs
// ├── crates/jcode-app-core/src/tool/ambient.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/gateway.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/recent_session_index.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/daemon.rs
use super::*;

impl Server {
    pub fn new(provider: Arc<dyn Provider>) -> Self {
        Self::new_with_name(provider, None)
    }

    pub fn new_with_name(provider: Arc<dyn Provider>, server_name: Option<String>) -> Self {
        Self::new_with_name_and_paths(provider, server_name, socket_path(), debug_socket_path())
    }

    fn new_with_name_and_paths(
        provider: Arc<dyn Provider>,
        server_name: Option<String>,
        socket_path: PathBuf,
        debug_socket_path: PathBuf,
    ) -> Self {
        // Register the live provider so background helpers (the memory sidecar)
        // can make cheap model calls on whatever provider the user is running.
        // Without this, the sidecar only works on OpenAI/Claude OAuth and
        // silently degrades (rerank -> hybrid order, no relevance/extraction) on
        // Copilot, Antigravity, Gemini, Cursor, Bedrock, and OpenRouter.
        crate::provider::set_active_provider(Arc::clone(&provider));

        let (event_tx, _) = broadcast::channel(1024);
        let (client_debug_response_tx, _) = broadcast::channel(64);

        let identity = server_name_config::server_identity(&socket_path, server_name);
        crate::process_title::set_server_title(&identity.name);

        // Initialize the background runner even when ambient mode is disabled so
        // session-targeted scheduled tasks still have a live delivery loop.
        let client_count = Arc::new(RwLock::new(0));
        let ambient_runner = {
            let safety = Arc::new(crate::safety::SafetySystem::new());
            let handle = AmbientRunnerHandle::with_client_count(safety, Arc::clone(&client_count));
            crate::tool::ambient::init_schedule_runner(handle.clone());
            Some(handle)
        };

        let LoadedSwarmRuntimeState {
            plans: restored_swarm_plans,
            coordinators: restored_swarm_coordinators,
            members: restored_swarm_members,
            swarms_by_id: restored_swarms_by_id,
        } = load_persisted_swarm_runtime_state();

        Self {
            provider,
            socket_path,
            debug_socket_path,
            gateway_config_override: None,
            identity,
            event_tx,
            sessions: Arc::new(SessionManager::new()),
            is_processing: Arc::new(RwLock::new(false)),
            session_id: Arc::new(RwLock::new(String::new())),
            client_count,
            client_connections: Arc::new(RwLock::new(HashMap::new())),
            file_touch: FileTouchService::new(),
            swarm_state: SwarmState::new(
                restored_swarm_members,
                restored_swarms_by_id,
                restored_swarm_plans,
                restored_swarm_coordinators,
            ),
            shared_context: Arc::new(RwLock::new(HashMap::new())),
            client_debug_state: Arc::new(RwLock::new(ClientDebugState::default())),
            client_debug_response_tx,
            debug_jobs: Arc::new(RwLock::new(HashMap::new())),
            channel_subscriptions: Arc::new(RwLock::new(HashMap::new())),
            channel_subscriptions_by_session: Arc::new(RwLock::new(HashMap::new())),
            event_history: Arc::new(RwLock::new(std::collections::VecDeque::new())),
            event_counter: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            swarm_event_tx: broadcast::channel(256).0,
            ambient_runner,
            mcp_pool: Arc::new(OnceCell::new()),
            shutdown_signals: Arc::new(RwLock::new(HashMap::new())),
            soft_interrupt_queues: Arc::new(RwLock::new(HashMap::new())),
            await_members_runtime: AwaitMembersRuntime::default(),
            swarm_mutation_runtime: SwarmMutationRuntime::default(),
        }
    }

    pub fn new_with_paths(
        provider: Arc<dyn Provider>,
        socket_path: PathBuf,
        debug_socket_path: PathBuf,
    ) -> Self {
        Self::new_with_name_and_paths(provider, None, socket_path, debug_socket_path)
    }

    pub fn with_gateway_config(mut self, gateway_config: crate::gateway::GatewayConfig) -> Self {
        self.gateway_config_override = Some(gateway_config);
        self
    }

    /// Get the server identity
    pub fn identity(&self) -> &ServerIdentity {
        &self.identity
    }

    fn runtime(&self) -> ServerRuntime {
        ServerRuntime::from_server(self)
    }

    pub(super) fn build_registry_info(&self) -> crate::registry::ServerInfo {
        let previous = crate::registry::find_server_by_socket_sync(&self.socket_path)
            .filter(|info| info.id == self.identity.id && info.pid == std::process::id());
        crate::registry::ServerInfo {
            id: self.identity.id.clone(),
            name: self.identity.name.clone(),
            icon: self.identity.icon.clone(),
            socket: self.socket_path.clone(),
            debug_socket: self.debug_socket_path.clone(),
            git_hash: self.identity.git_hash.clone(),
            version: self.identity.version.clone(),
            pid: std::process::id(),
            started_at: previous
                .as_ref()
                .map(|info| info.started_at.clone())
                .unwrap_or_else(|| chrono::Utc::now().to_rfc3339()),
            sessions: previous.map(|info| info.sessions).unwrap_or_default(),
        }
    }

    fn spawn_registry_prewarm(&self) {
        let registry_warm_provider = Arc::clone(&self.provider);
        tokio::spawn(async move {
            let start = Instant::now();
            let provider = registry_warm_provider.fork();
            let _ = crate::tool::Registry::new(provider).await;
            crate::logging::info(&format!(
                "Registry prewarm completed in {}ms",
                start.elapsed().as_millis()
            ));
        });
    }

    pub(super) async fn recover_headless_sessions_on_startup(&self) {
        if let Err(error) = crate::tool::client_approval::sweep_notes() {
            crate::logging::warn(&format!("Could not sweep the approval notes: {error:#}"));
        }
        headless_recovery::recover(self).await;
        if let Err(error) = self.runtime().resume_unattended_waits().await {
            crate::logging::warn(&format!(
                "Parked waits stay for their next attach: {error:#}"
            ));
        }
    }

    pub(super) async fn finish_startup_after_bind(
        &self,
        main_listener: Listener,
        debug_listener: Listener,
        server_start_time: Instant,
    ) -> (
        ServerRuntime,
        tokio::task::JoinHandle<()>,
        tokio::task::JoinHandle<()>,
    ) {
        self.spawn_registry_prewarm();
        worker_revive::register_context(worker_revive::WorkerReviveContext {
            provider: Arc::clone(&self.provider),
            sessions: Arc::clone(&self.sessions),
            mcp_pool: Arc::clone(&self.mcp_pool),
            shutdown_signals: Arc::clone(&self.shutdown_signals),
            soft_interrupt_queues: Arc::clone(&self.soft_interrupt_queues),
        });
        lane_dispatch::register_context(lane_dispatch::LaneDispatchContext {
            provider: Arc::clone(&self.provider),
            sessions: Arc::clone(&self.sessions),
            global_session_id: Arc::clone(&self.session_id),
            swarm_state: self.swarm_state.clone(),
            channel_subscriptions: Arc::clone(&self.channel_subscriptions),
            channel_subscriptions_by_session: Arc::clone(&self.channel_subscriptions_by_session),
            event_history: Arc::clone(&self.event_history),
            event_counter: Arc::clone(&self.event_counter),
            swarm_event_tx: self.swarm_event_tx.clone(),
            mcp_pool: Arc::clone(&self.mcp_pool),
            soft_interrupt_queues: Arc::clone(&self.soft_interrupt_queues),
            swarm_mutation_runtime: self.swarm_mutation_runtime.clone(),
            client_connections: Arc::clone(&self.client_connections),
        });
        lane_dispatch::spawn_startup_scan(Duration::from_secs(5));
        let temporary_server = lifecycle::temporary_server_enabled();
        // Every resume History asks whether the session has persisted
        // background tasks. The first ask after a reload scans the whole task
        // directory (~250ms) while clients are reconnecting; build the index
        // now, off the async workers, so the storm only sees cache hits.
        if !temporary_server {
            std::thread::spawn(|| {
                let _ =
                    crate::background::global().persisted_detached_running_tasks_for_session("");
            });
        }
        let registry_info = self.build_registry_info();

        let runtime = self.runtime();
        let main_handle = runtime.spawn_main_accept_loop(main_listener);
        let debug_handle = runtime.spawn_debug_accept_loop(debug_listener, server_start_time);

        crate::logging::info("Accept loop tasks spawned");

        // Signal readiness to the spawning client only after the accept loops
        // are live, so a "ready" server can immediately handle requests.
        //
        // A custom-socket server publishes its own reload normally; the policy
        // only stops it from clearing a marker another process owns.
        publish_reload_socket_ready(reload_marker_policy(&self.socket_path));
        signal_ready_fd();

        // Older snapshots predate the resume index. Backfill off the first-frame
        // path. Lookups retain an authoritative fallback until it completes.
        if !temporary_server {
            crate::recent_session_index::backfill_resume_metadata_in_background();
        }

        // Persist auxiliary discovery metadata after the server is already live.
        self.spawn_registry_metadata_publisher(registry_info);

        // Spawn WebSocket gateway for iOS/web clients (if enabled)
        self.spawn_gateway(runtime.clone()).await;

        // Startup recovery can be expensive in multi-session reloads. Run it
        // only after the replacement daemon is already accepting reconnects.
        self.recover_headless_sessions_on_startup().await;

        (runtime, main_handle, debug_handle)
    }

    fn spawn_registry_metadata_publisher(&self, registry_info: crate::registry::ServerInfo) {
        let registry_identity = self.identity.display_name();
        tokio::spawn(async move {
            let hash_path = format!("{}.hash", registry_info.socket.display());
            if let Err(error) = std::fs::write(&hash_path, jcode_build_meta::git_hash()) {
                crate::logging::warn(&format!(
                    "Failed to publish server hash at {hash_path}: {error}"
                ));
            }

            match crate::registry::register_server(registry_info).await {
                Ok(()) => crate::logging::info(&format!(
                    "Registered as {} in server registry",
                    registry_identity,
                )),
                Err(error) => crate::logging::warn(&format!(
                    "Failed to register {}: {}",
                    registry_identity, error,
                )),
            }
        });
    }

    /// Spawn the WebSocket gateway if enabled in config.
    /// The runtime task scope owns both the listener and client accept loop so
    /// server shutdown can cancel and join them with the other connection work.
    async fn spawn_gateway(&self, runtime: ServerRuntime) {
        let config = if let Some(override_config) = &self.gateway_config_override {
            override_config.clone()
        } else {
            let gw_config = &crate::config::config().gateway;
            crate::gateway::GatewayConfig {
                port: gw_config.port,
                bind_addr: gw_config.bind_addr.clone(),
                enabled: gw_config.enabled,
            }
        };

        if !config.enabled {
            return;
        }

        let (client_tx, client_rx) =
            tokio::sync::mpsc::unbounded_channel::<crate::gateway::GatewayClient>();

        let listener_runtime = runtime.clone();
        let listener_spawned = runtime
            .spawn_background_task(async move {
                if let Err(e) = crate::gateway::run_gateway(config, client_tx).await {
                    crate::logging::error(&format!("Gateway error: {}", e));
                }
            })
            .await;
        if listener_spawned {
            let _ = listener_runtime.spawn_gateway_accept_loop(client_rx).await;
        }
    }
}
