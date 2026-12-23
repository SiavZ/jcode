// Purpose: Start the configured Jade session and device listeners with shared server handles.
// Invariants: Spawn each listener only when its own configuration resolves.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay/startup.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay/listener.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-config-types/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/jade_relay/startup.rs
// └── crates/jcode-app-core/src/server/jade_relay.rs
use super::*;

pub(in crate::server) fn spawn_if_configured(
    safety: &SafetyConfig,
    sessions: SessionAgents,
    soft_interrupt_queues: SessionInterruptQueues,
    shutdown_signals: SessionCancelSignals,
    swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
) {
    if let Some(config) = RelayListenerConfig::from_safety(safety) {
        crate::logging::info(&format!(
            "Starting Jade relay listener session={} user_id={}",
            config.session_id,
            config.api.user_id.as_deref().unwrap_or("<token-default>")
        ));
        let session_sessions = Arc::clone(&sessions);
        let session_interrupts = Arc::clone(&soft_interrupt_queues);
        let session_shutdown_signals = Arc::clone(&shutdown_signals);
        let session_swarm = Arc::clone(&swarm_members);
        tokio::spawn(async move {
            let client = RelayClient::new(config);
            client
                .run(
                    session_sessions,
                    session_interrupts,
                    session_shutdown_signals,
                    session_swarm,
                )
                .await;
        });
    }

    if let Some(config) = RelayLaunchConfig::from_safety(safety) {
        crate::logging::info(&format!(
            "Starting Jade relay launch listener device={} user_id={}",
            config.api.device_id,
            config.api.user_id.as_deref().unwrap_or("<token-default>")
        ));
        tokio::spawn(async move {
            let client = RelayLauncherClient::new(config);
            client
                .run(
                    sessions,
                    soft_interrupt_queues,
                    shutdown_signals,
                    swarm_members,
                )
                .await;
        });
    }
}
