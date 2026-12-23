// Purpose: Attempt provider prewarming and check whether a subscribed member can become ready.
// Invariants: Poll once without waiting for a busy agent and never overwrite running status with ready.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/subscription_readiness.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── external: futures [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/subscription_readiness.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session/subscribe.rs
// ├── crates/jcode-app-core/src/server/client_session_tests.rs
// └── crates/jcode-app-core/src/server/client_session_tests/readiness.rs
use super::*;

pub(super) fn prewarm_idle_agent(agent: &Arc<Mutex<Agent>>) -> bool {
    // Poll local preparation once, without holding the agent across a yield.
    // If a registry/provider lock would wait, abandon this optional attempt.
    // Only the provider's network task can outlive this call.
    let Ok(guard) = agent.try_lock() else {
        return false;
    };
    guard.prewarm_provider().now_or_never().is_some()
}

pub(super) async fn subscribe_should_mark_ready(
    client_session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> bool {
    let members = swarm_members.read().await;
    members
        .get(client_session_id)
        .is_none_or(|member| member.status != "running")
}
