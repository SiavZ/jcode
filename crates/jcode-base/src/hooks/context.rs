//! Purpose: Share hook terminal identity and bounded event environment serialization.
//! Invariants: Terminal identity is task scoped and environment payloads respect UTF-8 byte limits.
//! Outbound module/file tree:
//! crates/jcode-base/src/hooks/context.rs
//! ├── crates/jcode-base/src/hooks/types.rs
//! ├── crates/jcode-base/src/terminal_launch.rs
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/hooks/context.rs
//! ├── crates/jcode-base/src/hooks.rs
//! ├── crates/jcode-base/src/hooks/dispatch.rs
//! ├── crates/jcode-base/src/hooks/feedback.rs
//! ├── crates/jcode-base/src/hooks/gate_verdict.rs
//! ├── crates/jcode-base/src/hooks/observer_dispatch_tests.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/observer_tests.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/observers.rs
//! ├── crates/jcode-base/src/hooks/plugin_hooks/qualification_tests.rs
//! ├── crates/jcode-base/src/hooks/swarm_identity_gate_tests.rs
//! ├── crates/jcode-base/src/hooks_json_prefix_tests.rs
//! ├── crates/jcode-base/src/hooks_tests.rs
//! ├── crates/jcode-base/src/mcp/manager/connect.rs
//! └── crates/jcode-base/src/mcp/manager_channel_tests.rs
use super::types::HookEvent;

pub(super) const BLOCK_REASON_LIMIT: usize = 2000;
const PAYLOAD_ENV_LIMIT: usize = 16 * 1024;
tokio::task_local! {
    pub(super) static CLIENT_TERMINAL_ENV: Vec<(String, String)>;
}
pub async fn with_client_terminal_env<F: std::future::Future>(
    env: Vec<(String, String)>,
    future: F,
) -> F::Output {
    CLIENT_TERMINAL_ENV.scope(env, future).await
}
pub fn inherit_client_terminal_env<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let env = CLIENT_TERMINAL_ENV.try_with(Clone::clone);
    async move {
        match env {
            Ok(env) => CLIENT_TERMINAL_ENV.scope(env, future).await,
            Err(_) => future.await,
        }
    }
}
#[allow(clippy::manual_unwrap_or_default)] // Explicit for the swallowed-error ratchet.
pub fn current_client_terminal_var(key: &str) -> Option<String> {
    match CLIENT_TERMINAL_ENV
        .try_with(|env| env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()))
    {
        Ok(value) => value,
        Err(_) => None, // This task has no client terminal context.
    }
}
pub fn apply_current_client_terminal_env(cmd: &mut std::process::Command) {
    if let Ok(env) = CLIENT_TERMINAL_ENV.try_with(Clone::clone) {
        crate::terminal_launch::apply_client_terminal_env(cmd, &env);
    }
}
pub(super) fn hooks_suppressed() -> bool {
    jcode_env::var_os("JCODE_HOOKS_DISABLED").is_some()
}
pub(super) fn truncate_bytes(value: &str, limit: usize) -> &str {
    if value.len() <= limit {
        return value;
    }
    let mut end = limit;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}
pub(super) fn effective_fields(event: &HookEvent) -> Vec<(&'static str, String)> {
    let mut fields = event.fields.clone();
    if !event.swarm_identity_captured
        && let Some(session_id) = &event.session_id
        && let Some(identity) = super::swarm_identity(session_id)
    {
        for (key, value) in identity.env_pairs(session_id) {
            if !fields.iter().any(|(existing, _)| *existing == key) {
                fields.push((key, value));
            }
        }
    }
    fields
}

pub(super) fn capture_event_context(event: &mut HookEvent) {
    if !event.swarm_identity_captured {
        event.fields = effective_fields(event);
        // Absence is a snapshot too: later registration cannot change this event.
        event.swarm_identity_captured = true;
    }
}

pub(super) fn payload_json(event: &HookEvent) -> String {
    let mut map = serde_json::Map::new();
    map.insert(
        "event".into(),
        serde_json::Value::String(event.event.into()),
    );
    if let Some(id) = &event.session_id {
        map.insert("session_id".into(), serde_json::Value::String(id.clone()));
    }
    if let Some(cwd) = &event.cwd {
        map.insert("cwd".into(), serde_json::Value::String(cwd.clone()));
    }
    for (key, value) in &effective_fields(event) {
        map.insert(
            key.to_ascii_lowercase(),
            serde_json::Value::String(value.clone()),
        );
    }
    truncate_bytes(
        &serde_json::Value::Object(map).to_string(),
        PAYLOAD_ENV_LIMIT,
    )
    .to_string()
}
pub(super) fn apply_event_env(cmd: &mut std::process::Command, event: &HookEvent) {
    for key in [
        "SESSION_ID",
        "CWD",
        "SWARM_ID",
        "COORDINATOR_SESSION_ID",
        "PARENT_SESSION_ID",
        "AGENT_ID",
        "AGENT_TYPE",
        "SWARM_LABEL",
    ] {
        cmd.env_remove(format!("JCODE_HOOK_{key}"));
    }
    cmd.env("JCODE_HOOKS_DISABLED", "1");
    cmd.env("JCODE_HOOK_EVENT", event.event);
    if let Some(id) = &event.session_id {
        cmd.env("JCODE_HOOK_SESSION_ID", id);
    }
    if let Some(cwd) = &event.cwd {
        cmd.env("JCODE_HOOK_CWD", cwd);
    }
    for (key, value) in &effective_fields(event) {
        cmd.env(format!("JCODE_HOOK_{key}"), value);
    }
    cmd.env("JCODE_HOOK_PAYLOAD", payload_json(event));
}
