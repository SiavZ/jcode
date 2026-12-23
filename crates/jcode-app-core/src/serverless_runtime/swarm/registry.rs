// Purpose: Build a tool registry for hosted agents with host-only tools removed.
// Invariants: Remove feedback identity and privileged tools before registering the tenant environment tool.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/registry.rs
// ├── crates/jcode-app-core/src/tool/env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_runtime/swarm/registry.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// └── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
use crate::{provider::Provider, tool::Registry};
use std::sync::Arc;

/// Host-privileged tools that must never be exposed to multi-tenant serverless sessions.
pub const SERVERLESS_BLOCKED_TOOLS: &[&str] = &["selfdev", "desktop_selfdev", "debug_socket"];

/// Build a `Registry` safe for multi-tenant serverless execution (strips host-privileged
/// tools such as `selfdev`, `desktop_selfdev`, and `debug_socket`).
pub async fn serverless_registry(provider: Arc<dyn Provider>) -> Registry {
    let registry = Registry::new(provider).await;
    // Never use the gateway process's own feedback identity for tenant sessions.
    registry.unregister("maintainer_feedback").await;
    for tool in SERVERLESS_BLOCKED_TOOLS {
        registry.unregister(tool).await;
    }
    registry
        .register(
            "env".to_string(),
            Arc::new(crate::tool::env::EnvTool::new()),
        )
        .await;
    registry
}
