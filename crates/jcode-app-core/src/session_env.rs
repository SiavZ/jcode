// Purpose: Hold tool environment overrides, terminal context, MCP configuration and bounded T3 host settings.
// Invariants: Validate before replacing stored values and exclude host identity from child inheritance.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/session_http.rs
// ├── crates/jcode-base/src/hooks.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/agent/handoff_deadline_cleanup_tests.rs
// ├── crates/jcode-app-core/src/agent/prompting.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/background_task_event_tests.rs
// ├── crates/jcode-app-core/src/server/background_tasks.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
// ├── crates/jcode-app-core/src/server/client_response_capability.rs
// ├── crates/jcode-app-core/src/server/client_session/attachment.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/clear.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/resume/session_mcp.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_live_turn_tests.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/live_turn/execution.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot_clone_tests.rs
// ├── crates/jcode-app-core/src/server/swarm/inline.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/t3_delivery_tests.rs
// ├── crates/jcode-app-core/src/server/t3_thread_post.rs
// ├── crates/jcode-app-core/src/server/tests.rs
// ├── crates/jcode-app-core/src/tool/ambient/schedule_tests.rs
// ├── crates/jcode-app-core/src/tool/bash/execution.rs
// ├── crates/jcode-app-core/src/tool/bash/foreground.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/client_identity.rs
// ├── crates/jcode-app-core/src/tool/bash_tests/session_environment.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/session_http/selection.rs
// ├── crates/jcode-app-core/src/tool/session_http_tests.rs
// ├── crates/jcode-app-core/src/tool/tests_part_05.rs
// ├── crates/jcode-app-core/src/tool/websearch/custom/tests.rs
// └── src/cli/cloud_session_ops.rs
//! Ephemeral per-session overrides for tool subprocesses.
//!
//! These values may be credentials. Never log or persist this registry. Each
//! launch takes an owned snapshot, so updates cannot change accepted jobs.
//! Overrides are lost on daemon restart and must be reapplied before resuming.

use anyhow::{Result, bail};
use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, RwLock};

static SESSION_ENV: LazyLock<RwLock<HashMap<String, HashMap<String, String>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

type SessionMcpServers = BTreeMap<String, crate::mcp::McpServerConfig>;

/// MCP servers a client supplied for one session (ACP `mcpServers`). Same
/// rules as the env registry: may hold credentials, never log or persist.
static SESSION_MCP: LazyLock<RwLock<HashMap<String, SessionMcpServers>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Terminal and lane identity (`AM_ME`, `YARAN_*`) of the client that last
/// drove each session. Kept after that client leaves, so a turn the server
/// starts by itself (a peer message, a wake) still runs as the session's lane.
type ClientTerminalEnv = Vec<(String, String)>;
static SESSION_CLIENT_TERMINAL_ENV: LazyLock<RwLock<HashMap<String, ClientTerminalEnv>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub(crate) const T3_THREAD_KEY: &str = "T3CODE_THREAD_ID";

/// The T3 part of the env an ACP client set on a session (`T3CODE_*` and the
/// T3 binary path), kept only when it names a T3 thread, so a completion that
/// finds no client attached can still reach that thread. It outlives
/// `remove_session_env`: T3 closing a session removes the live session before
/// its background tasks finish. A client replacing the env replaces it; the
/// oldest record goes past `T3_HOST_ENV_CAP`. Not inherited by child
/// sessions: a swarm worker must not post to its parent's thread.
static SESSION_T3_HOST_ENV: LazyLock<RwLock<T3HostEnvs>> =
    LazyLock::new(|| RwLock::new(T3HostEnvs::default()));
const T3_HOST_ENV_CAP: usize = 256;

#[derive(Default)]
struct T3HostEnvs {
    next: u64,
    entries: HashMap<String, (u64, HashMap<String, String>)>,
}

fn is_t3_host_key(key: &str) -> bool {
    key.starts_with("T3CODE_") || key == "T3_ACP_MCP_NODE" || key == "T3_ACP_MCP_ENTRYPOINT"
}

/// A client replaced the session env: record its T3 thread, or forget it.
pub(crate) fn record_t3_host_env(session_id: &str, env: &HashMap<String, String>) {
    let t3: HashMap<String, String> = env
        .iter()
        .filter(|(key, _)| is_t3_host_key(key))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut records = SESSION_T3_HOST_ENV
        .write()
        .unwrap_or_else(|e| e.into_inner());
    if t3.get(T3_THREAD_KEY).is_some_and(|id| !id.is_empty()) {
        records.insert(session_id, t3);
    } else {
        records.entries.remove(session_id);
    }
}

impl T3HostEnvs {
    fn insert(&mut self, session_id: &str, env: HashMap<String, String>) {
        self.next += 1;
        self.entries.insert(session_id.to_owned(), (self.next, env));
        if self.entries.len() > T3_HOST_ENV_CAP {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (seq, _))| *seq)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
    }
}

pub(crate) fn t3_host_env(session_id: &str) -> Option<HashMap<String, String>> {
    SESSION_T3_HOST_ENV
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .entries
        .get(session_id)
        .map(|(_, env)| env.clone())
}

/// Record the env of the client now driving `session_id`. An empty snapshot
/// keeps the previous one: a client that names no terminal is not a new lane.
pub fn set_session_client_terminal_env(session_id: &str, env: Vec<(String, String)>) {
    if !env.is_empty() {
        SESSION_CLIENT_TERMINAL_ENV
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.to_owned(), env);
    }
}

/// Run `future` as the client that last drove `session_id`, for turns no
/// client request started. Without a recorded client it runs unscoped.
pub fn with_session_client_terminal_env<F: std::future::Future>(
    session_id: &str,
    future: F,
) -> impl std::future::Future<Output = F::Output> + use<F> {
    let env = SESSION_CLIENT_TERMINAL_ENV
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned();
    // Boxed: a turn future is large, and moving it into the scope copies it
    // onto the stack, which overflows a debug build's test thread.
    let future = Box::pin(future);
    async move {
        match env {
            Some(env) => crate::hooks::with_client_terminal_env(env, future).await,
            None => future.await,
        }
    }
}

/// Replace a session's client-supplied MCP servers (Subscribe `mcp_servers`,
/// Claude Code `mcpServers` entries). Entries that do not describe a runnable
/// stdio or HTTP server are skipped with a warning naming only the server.
/// Every server runs owned by this session, never in the shared pool.
pub fn set_session_mcp_servers(
    session_id: &str,
    raw: BTreeMap<String, serde_json::Value>,
) -> SessionMcpServers {
    let mut servers = SessionMcpServers::new();
    for (name, value) in raw {
        match serde_json::from_value::<crate::mcp::McpServerConfig>(value) {
            Ok(mut config)
                if !name.trim().is_empty()
                    && config.is_runnable()
                    && config.remote_transport()
                        != Some(crate::mcp::RemoteTransport::LegacySse) =>
            {
                config.shared = false;
                config.enabled = None;
                config.disabled = None;
                servers.insert(name, config);
            }
            Ok(_) | Err(_) => crate::logging::warn(&format!(
                "Ignoring session MCP server '{name}': not a runnable stdio or HTTP server"
            )),
        }
    }
    let mut entries = SESSION_MCP.write().unwrap_or_else(|e| e.into_inner());
    if servers.is_empty() {
        entries.remove(session_id);
    } else {
        entries.insert(session_id.to_owned(), servers.clone());
    }
    servers
}

/// What a provider that runs its own tools (Claude Code) needs for this
/// session: the tool env overlay and the client MCP servers, the latter as
/// clean Claude Code `mcpServers` entries.
pub fn session_launch_context(session_id: &str) -> jcode_provider_core::SessionLaunchContext {
    let mcp_servers = session_mcp_servers(session_id)
        .into_iter()
        .map(|(name, config)| {
            let entry = if config.is_remote() {
                serde_json::json!({"type": "http", "url": config.url, "headers": config.headers})
            } else {
                serde_json::json!({
                    "type": "stdio",
                    "command": config.command,
                    "args": config.args,
                    "env": config.env,
                })
            };
            (name, entry)
        })
        .collect();
    jcode_provider_core::SessionLaunchContext {
        env: session_env(session_id).into_iter().collect(),
        mcp_servers,
        retained_messages: 0,
    }
}

/// Match stored rows after compaction and reminder injection. Message IDs
/// stay in storage; their timestamps survive the conversion to provider input.
pub(crate) fn turn_launch_context(
    session: &crate::session::Session,
    messages: &[crate::message::Message],
) -> jcode_provider_core::SessionLaunchContext {
    let mut context = session_launch_context(&session.id);
    if let Some(id) = &session.retained_through
        && let Some(end) = session.messages.iter().position(|m| &m.id == id)
    {
        let retained: std::collections::HashSet<_> = session.messages[..=end]
            .iter()
            .filter_map(|m| m.timestamp)
            .collect();
        context.retained_messages = messages
            .iter()
            .rposition(|m| m.timestamp.is_some_and(|t| retained.contains(&t)))
            .map_or(0, |i| i + 1);
    }
    context
}

/// Owned snapshot of a session's client-supplied MCP servers.
pub fn session_mcp_servers(session_id: &str) -> SessionMcpServers {
    match SESSION_MCP
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
    {
        Some(servers) => servers.clone(),
        None => SessionMcpServers::new(),
    }
}

/// Replace all overrides atomically. An empty map clears the entry.
/// Invalid updates leave the previous values untouched. Errors never include
/// keys or values, since either could contain confidential caller input.
pub fn set_session_env(session_id: &str, env: HashMap<String, String>) -> Result<()> {
    for (key, value) in &env {
        if key.is_empty() || key.contains(['=', '\0']) || value.contains('\0') {
            bail!(
                "Invalid session environment: keys must be nonempty and contain neither '=' nor NUL, and values must not contain NUL"
            );
        }
        if key.to_ascii_uppercase().starts_with("JCODE_") {
            bail!("Session environment cannot override reserved JCODE_* variables");
        }
    }
    let mut entries = SESSION_ENV.write().unwrap_or_else(|e| e.into_inner());
    if env.is_empty() {
        entries.remove(session_id);
    } else {
        entries.insert(session_id.to_owned(), env);
    }
    crate::tool::session_http::prune(&entries);
    Ok(())
}

/// Hold the registry read lock through client selection so cleanup cannot race it.
pub(crate) fn with_session_env<T>(
    session: &str,
    f: impl FnOnce(&HashMap<String, String>) -> T,
) -> T {
    let entries = SESSION_ENV.read().unwrap_or_else(|e| e.into_inner());
    let empty = HashMap::new();
    f(entries.get(session).unwrap_or(&empty))
}

/// Return an owned launch-time snapshot. Do not serialize it into diagnostics.
pub fn session_env(session_id: &str) -> HashMap<String, String> {
    SESSION_ENV
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .map_or_else(HashMap::new, Clone::clone)
}

/// Give a child an independent copy of its parent's current overrides.
pub fn inherit_session_env(parent: &str, child: &str) {
    let mut entries = SESSION_ENV.write().unwrap_or_else(|e| e.into_inner());
    if let Some(env) = entries.get(parent).cloned() {
        entries.insert(child.to_owned(), env);
    } else {
        entries.remove(child);
    }
    crate::tool::session_http::prune(&entries);
}

/// Forget a destroyed session. Already-launched jobs retain their snapshots.
pub fn remove_session_env(session_id: &str) {
    crate::hooks::forget_swarm_identity(session_id);
    remove_session_env_keeping_hook_identity(session_id);
}

/// Clear runtime state while closing hooks still need the worker identity.
/// The caller forgets that identity after dispatching its closing hooks.
pub fn remove_session_env_keeping_hook_identity(session_id: &str) {
    SESSION_MCP
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    SESSION_CLIENT_TERMINAL_ENV
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    let mut entries = SESSION_ENV.write().unwrap_or_else(|e| e.into_inner());
    entries.remove(session_id);
    crate::tool::session_http::prune(&entries);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(value: &str) -> HashMap<String, String> {
        HashMap::from([("HTTPS_PROXY".into(), value.into())])
    }

    #[test]
    fn invalid_updates_are_atomic_and_do_not_disclose_input() {
        let sid = "env-invalid-update";
        set_session_env(sid, vars("original")).unwrap();
        for (key, value) in [
            ("", "secret"),
            ("secret=key", "secret"),
            ("secret\0key", "secret"),
            ("KEY", "secret\0value"),
            ("JCODE_SESSION_ID", "secret"),
            ("jcode_internal", "secret"),
        ] {
            let err =
                set_session_env(sid, HashMap::from([(key.into(), value.into())])).unwrap_err();
            assert!(!err.to_string().contains("secret"));
            assert_eq!(session_env(sid), vars("original"));
        }
        remove_session_env(sid);
    }

    #[test]
    fn snapshots_and_children_are_independent_and_cleanup_removes_entries() {
        let parent = "env-parent";
        let child = "env-child";
        let other = "env-other";
        set_session_env(parent, vars("parent")).unwrap();
        set_session_env(other, vars("other")).unwrap();
        let snapshot = session_env(parent);
        inherit_session_env(parent, child);
        set_session_env(parent, vars("replacement")).unwrap();
        assert_eq!(snapshot, vars("parent"));
        assert_eq!(session_env(child), vars("parent"));
        assert_eq!(session_env(other), vars("other"));
        set_session_env(parent, HashMap::new()).unwrap();
        assert!(!SESSION_ENV.read().unwrap().contains_key(parent));
        remove_session_env(child);
        assert!(!SESSION_ENV.read().unwrap().contains_key(child));
        assert_eq!(snapshot, vars("parent"));
        remove_session_env(other);
    }

    #[test]
    fn t3_host_env_keeps_only_cli_keys_outlives_removal_and_is_not_inherited() {
        let (sid, child) = ("t3-host-env-parent", "t3-host-env-child");
        let env = HashMap::from([
            ("T3CODE_THREAD_ID".into(), "thread-1".into()),
            ("T3_ACP_MCP_NODE".into(), "/bin/t3".into()),
            ("T3_ACP_MCP_AUTHORIZATION".into(), "Bearer secret".into()),
            ("HTTPS_PROXY".into(), "proxy".into()),
        ]);
        set_session_env(sid, env.clone()).unwrap();
        record_t3_host_env(sid, &env);
        inherit_session_env(sid, child);
        assert_eq!(t3_host_env(child), None);
        remove_session_env(sid);
        let kept = t3_host_env(sid).expect("record must outlive the live session");
        assert_eq!(
            kept,
            HashMap::from([
                ("T3CODE_THREAD_ID".into(), "thread-1".into()),
                ("T3_ACP_MCP_NODE".into(), "/bin/t3".into()),
            ])
        );
        record_t3_host_env(sid, &HashMap::new());
        assert_eq!(t3_host_env(sid), None);
        remove_session_env(child);
    }

    #[test]
    fn t3_host_env_drops_the_oldest_record_past_the_cap() {
        let mut records = T3HostEnvs::default();
        for i in 0..=T3_HOST_ENV_CAP {
            records.insert(&format!("s{i}"), HashMap::new());
        }
        records.insert("s1", HashMap::new());
        records.insert("new", HashMap::new());
        assert_eq!(records.entries.len(), T3_HOST_ENV_CAP);
        assert!(!records.entries.contains_key("s0"));
        assert!(
            !records.entries.contains_key("s2"),
            "s1 was refreshed, s2 is oldest"
        );
        assert!(records.entries.contains_key("s1"));
    }

    #[test]
    fn session_mcp_servers_are_validated_owned_and_removed_with_the_session() {
        let sid = "mcp-session-registry";
        let raw = BTreeMap::from([
            (
                "t3-code".to_string(),
                serde_json::json!({"command": "node", "args": ["bridge.js"], "env": {"A": "1"}}),
            ),
            (
                "web".to_string(),
                serde_json::json!({"type": "http", "url": "http://127.0.0.1:9/mcp"}),
            ),
            ("no-command".to_string(), serde_json::json!({"args": ["x"]})),
            (
                "sse".to_string(),
                serde_json::json!({"type": "sse", "url": "http://127.0.0.1:9/sse"}),
            ),
            ("garbage".to_string(), serde_json::json!(42)),
        ]);
        let kept = set_session_mcp_servers(sid, raw);
        assert_eq!(kept.keys().collect::<Vec<_>>(), ["t3-code", "web"]);
        assert!(kept.values().all(|config| !config.shared));
        assert_eq!(session_mcp_servers(sid)["t3-code"].env["A"], "1");
        assert!(session_mcp_servers("another-session").is_empty());
        let context = session_launch_context(sid);
        assert_eq!(
            context.mcp_servers["t3-code"],
            serde_json::json!({"type": "stdio", "command": "node", "args": ["bridge.js"], "env": {"A": "1"}})
        );
        assert_eq!(
            context.mcp_servers["web"],
            serde_json::json!({"type": "http", "url": "http://127.0.0.1:9/mcp", "headers": {}})
        );
        remove_session_env(sid);
        assert!(session_mcp_servers(sid).is_empty());

        set_session_mcp_servers(
            sid,
            BTreeMap::from([("a".into(), serde_json::json!({"command": "x"}))]),
        );
        set_session_mcp_servers(sid, BTreeMap::new());
        assert!(!SESSION_MCP.read().unwrap().contains_key(sid));
    }
}
