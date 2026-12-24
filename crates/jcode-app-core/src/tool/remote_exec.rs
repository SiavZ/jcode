// Purpose: Manage command and reverse worker registrations, swarm slot ownership and submitting-client selection.
// Invariants: Keep swarm children bound to one parent slot and reject ambiguous submitting workers instead of selecting the active workspace.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/registry_handles.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/delivery_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/environments.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/inference.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/policy.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/protocol.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/receipt_images.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/routing.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/sandbox.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/speech.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/swarm_binding_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/transport.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/video.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_callbacks.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_tests.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/agent/handoff_deadline_cleanup_tests.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/tool_handoff.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_handoff_tests/dispatch.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/interactive.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/worker_rpcs.rs
// ├── crates/jcode-app-core/src/serverless_reverse_worker_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
// ├── crates/jcode-app-core/src/serverless_runtime/rolling_handoff_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime/turn_handoff.rs
// ├── crates/jcode-app-core/src/serverless_runtime/worker_inference.rs
// ├── crates/jcode-app-core/src/tool/env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/connection.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/delivery_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/delivery_tests/callbacks.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/dispatch.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/environments.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/inference.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/routing.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/swarm_binding_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker/local.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/remote_exec_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_recovery_tests/tool_receipts.rs
// └── src/cli/dispatch/server_commands.rs
//! Remote execution seam: run workspace tools in a separate execution
//! environment while the agent runtime (model loop, session state, hooks,
//! telemetry, context guard) stays where it is.
//!
//! The runtime sets `JCODE_EXEC_WORKER` to a shell command whose stdin/stdout
//! speak the newline-delimited JSON protocol below. The command is the whole
//! transport contract, so the same runtime can target a local process
//! (`jcode server exec-worker`), a container (`docker exec -i box jcode server
//! exec-worker`), an SSH host, or a serverless sandbox behind a relay.
//!
//! Only tools that touch the workspace are routed. Everything else (todo,
//! swarm, memory, web search, MCP, batch fanout) keeps running in the runtime,
//! and `batch` subcalls are routed individually because they dispatch through
//! the registry.
//!
//! Prototype limits, see `docs/SERVERLESS.md`: no interactive stdin
//! forwarding and one worker per runtime process rather than per session.
use super::{Registry, Tool, ToolContext, ToolExecutionMode, ToolImage, ToolOutput};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

mod receipt_images;
pub(crate) use receipt_images::ReceiptImages;

/// Shell command that starts the execution worker.
pub const WORKER_ENV: &str = "JCODE_EXEC_WORKER";
/// Working directory inside the execution environment. Replaces the runtime's
/// own working directory, which usually does not exist there.
pub const WORKDIR_ENV: &str = "JCODE_EXEC_WORKDIR";
/// Name a reverse-connected worker announces for its execution environment.
/// Defaults to the machine hostname.
pub const ENV_NAME_ENV: &str = "JCODE_EXEC_ENV_NAME";

/// Per-session worker binding (used by multi-session / multi-tenant runtimes
/// to attach each session to its own sandbox without relying on process-wide env).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWorkerConfig {
    pub command: String,
    pub working_dir: Option<PathBuf>,
}

mod protocol;
use protocol::{Frame, WireImage};
pub use protocol::{RemoteHookOutcome, WorkerEnvInfo};

/// Tools whose effects belong to the workspace.
///
/// `bg` is deliberately absent. Background tasks are owned by the runtime:
/// a slow remote call is an ordinary future there, so the runtime's manager
/// adopts it, and `bg` must look in that manager, not in the worker's.
const ROUTED: &[&str] = &["bash", "read", "write", "edit", "apply_patch", "agentgrep"];

/// Longest foreground command the worker runs before `bash` promotes it into
/// the worker's own background manager, where the runtime cannot follow.
const BACKGROUND_COMMAND_TIMEOUT_MS: u64 = 600_000;
/// Include delivery time in both the caller's deadline and the reverse worker's
/// grace period for returning already accepted calls on a retiring connection.
const TOOL_REPLY_TIMEOUT: std::time::Duration =
    std::time::Duration::from_millis(BACKGROUND_COMMAND_TIMEOUT_MS + 30_000);

/// Set in the worker process so it executes locally instead of re-routing.
static WORKER_MODE: AtomicBool = AtomicBool::new(false);

/// Sessions whose workspace lives on a client device. Their routed tools must
/// never fall back to running on the runtime host, even while the device's
/// worker is disconnected (for example right after a runtime restart, when the
/// in-memory worker registry is empty).
static REQUIRED_WORKERS: std::sync::LazyLock<StdMutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(|| StdMutex::new(std::collections::HashSet::new()));

/// How long a routed call waits for a required worker to reconnect before
/// failing with guidance instead of running on the wrong machine.
const REQUIRED_WORKER_RECONNECT_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

/// Mark `session_id` as backed by a client-side execution worker.
pub fn require_session_worker(session_id: impl Into<String>) {
    REQUIRED_WORKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(session_id.into());
}

fn worker_required(session_id: &str) -> bool {
    REQUIRED_WORKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(session_id)
}

/// The configured worker command, unless this process is itself a worker.
fn worker_command() -> Option<String> {
    if WORKER_MODE.load(Ordering::Relaxed) {
        return None;
    }
    match jcode_env::var(WORKER_ENV) {
        Ok(command) => (!command.trim().is_empty()).then_some(command),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => {
            crate::logging::warn(&format!("Invalid execution worker command: {error}"));
            None
        }
    }
}

/// Per-session worker registry. Sessions with an explicit registration get
/// their own isolated worker process and working directory; all others fall
/// back to `JCODE_EXEC_WORKER` (or run locally in-process when unset).
static SESSION_WORKERS: std::sync::LazyLock<StdMutex<HashMap<String, SessionWorkerConfig>>> =
    std::sync::LazyLock::new(|| StdMutex::new(HashMap::new()));

/// Bind `session_id` to a dedicated execution worker command and optional working dir.
pub fn register_session_worker(
    session_id: impl Into<String>,
    command: impl Into<String>,
    working_dir: Option<PathBuf>,
) {
    let mut map = SESSION_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    map.insert(
        session_id.into(),
        SessionWorkerConfig {
            command: command.into(),
            working_dir,
        },
    );
}

mod connection;
mod dispatch;
#[path = "remote_exec/worker_part_01.rs"]
mod gateway;
#[path = "remote_exec_helpers_01.rs"]
mod hooks;

#[cfg(test)]
use connection::client_for_once;
pub use connection::{attach_named_session_worker_stream, attach_session_worker_stream};
use connection::{client_for, env_hint};
pub use dispatch::probe_env;
pub(crate) use dispatch::{execute, merge_worker_usage, selected_worker_usage};
pub use gateway::{connect_worker_to_gateway, connect_worker_to_gateway_ready};
use hooks::execute_worker_hook;
pub use hooks::run_hook;

/// Name used for a worker that did not announce one.
pub const DEFAULT_ENV_NAME: &str = "worker";
/// Name of the in-runtime environment for sessions with no remote worker.
pub const LOCAL_ENV_NAME: &str = "local";

fn sanitize_env_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(64)
        .collect()
}

struct EnvSlot {
    config: SessionWorkerConfig,
    client: Option<Arc<Client>>,
    connected_at: Option<std::time::SystemTime>,
}

impl EnvSlot {
    fn online(&self) -> bool {
        self.client
            .as_ref()
            .is_some_and(|c| c.alive.load(Ordering::Relaxed) && !c.frames.is_closed())
    }
}

#[derive(Default)]
struct SessionEnvs {
    envs: std::collections::BTreeMap<String, EnvSlot>,
    active: Option<String>,
}

/// Named execution environments per session.
static SESSION_ENVS: std::sync::LazyLock<StdMutex<HashMap<String, SessionEnvs>>> =
    std::sync::LazyLock::new(|| StdMutex::new(HashMap::new()));

const SWARM_CHILD_PREFIX: &str = "gateway-swarm:::";

// Pin the attached slot, not its current stream or the parent's mutable selection.
struct SwarmTarget {
    parent: String,
    name: String,
}

static SWARM_TARGETS: std::sync::LazyLock<StdMutex<HashMap<String, Arc<SwarmTarget>>>> =
    std::sync::LazyLock::new(|| StdMutex::new(HashMap::new()));

struct SwarmBinding(String);

impl Drop for SwarmBinding {
    fn drop(&mut self) {
        SWARM_TARGETS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
        ENV_CHANGED.notify_waiters();
    }
}

/// Keep this guard for the child's lifetime. Only a live reverse-connected
/// worker can be inherited, never a command, another alias or the global pool.
pub(crate) fn bind_swarm_child(
    parent: &str,
    child: &str,
) -> anyhow::Result<impl Send + Sync + use<>> {
    anyhow::ensure!(
        child
            .strip_prefix(SWARM_CHILD_PREFIX)
            .is_some_and(|id| { id.len() == 36 && uuid::Uuid::parse_str(id).is_ok() }),
        "expected gateway-swarm:::<uuid> child id"
    );
    anyhow::ensure!(
        !parent.is_empty() && parent != GLOBAL_POOL_KEY && !parent.starts_with(SWARM_CHILD_PREFIX),
        "invalid swarm parent"
    );
    let envs = SESSION_ENVS.lock().unwrap_or_else(|e| e.into_inner());
    let name = envs
        .get(parent)
        .and_then(|entry| {
            let name = entry.active.as_ref()?;
            entry.envs.get(name)?.online().then_some(name)
        })
        .context(if sandbox::managed(parent) {
            sandbox::NO_ENV
        } else {
            "swarm parent has no live attached worker"
        })?;
    let workers = SESSION_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    anyhow::ensure!(
        sandbox::managed(parent)
            || workers
                .get(parent)
                .is_some_and(|cfg| cfg.command.is_empty()),
        "swarm parent is not using an attached worker"
    );
    let mut targets = SWARM_TARGETS.lock().unwrap_or_else(|e| e.into_inner());
    anyhow::ensure!(!targets.contains_key(child), "swarm child already bound");
    targets.insert(
        child.to_owned(),
        Arc::new(SwarmTarget {
            parent: parent.to_owned(),
            name: name.clone(),
        }),
    );
    Ok(SwarmBinding(child.to_owned()))
}

fn swarm_target(child: &str) -> Result<Arc<SwarmTarget>> {
    SWARM_TARGETS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(child)
        .cloned()
        .context("swarm child has no attached worker binding")
}

fn swarm_worker(target: &SwarmTarget) -> Option<(Arc<Client>, Option<PathBuf>)> {
    let envs = SESSION_ENVS.lock().unwrap_or_else(|e| e.into_inner());
    let slot = envs.get(&target.parent)?.envs.get(&target.name)?;
    if !slot.online() {
        return None;
    }
    Some((slot.client.clone()?, slot.config.working_dir.clone()))
}

async fn swarm_client(child: &str) -> Result<(Arc<Client>, Option<PathBuf>)> {
    let target = swarm_target(child)?;
    let deadline = tokio::time::Instant::now() + REQUIRED_WORKER_RECONNECT_WAIT;
    loop {
        let notified = ENV_CHANGED.notified();
        let worker = swarm_worker(&target);
        // A waiting call must not follow a later binding of the same id.
        anyhow::ensure!(
            Arc::ptr_eq(&target, &swarm_target(child)?),
            "swarm child binding changed"
        );
        if let Some(worker) = worker {
            return Ok(worker);
        }
        anyhow::ensure!(
            !sandbox::managed(&target.parent),
            "Sandbox is offline. Ask the coordinator to use the env tool with action=start."
        );
        tokio::time::timeout_at(deadline, notified)
            .await
            .context("swarm parent's attached worker is offline")?;
    }
}

/// Fired whenever any execution environment connects, disconnects or the
/// active environment changes. `env wait` parks on this, so waiting for an
/// environment costs no model tokens.
static ENV_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

#[path = "remote_exec/environments.rs"]
mod environments;
pub use environments::{EnvStatus, EnvWaitOutcome, list_envs, switch_env, wait_for_env};

/// Remove a session's worker registration and tear down its live worker if any.
pub async fn unregister_session_worker(session_id: &str) {
    SESSION_ENVS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
    ENV_CHANGED.notify_waiters();
    {
        let mut map = SESSION_WORKERS.lock().unwrap_or_else(|e| e.into_inner());
        map.remove(session_id);
    }
    let mut pool = CLIENTS.lock().await;
    pool.remove(session_id);
}

mod policy;
pub(crate) mod sandbox;
pub(crate) use policy::scoped as reserved_worker_scope;

use dispatch::{Target, session_worker_config};

mod routing;
pub use routing::has_remote_worker;
pub(crate) use routing::routes;

mod transport;
use transport::{Client, spawn_client_io};
#[path = "remote_exec/inference.rs"]
mod inference;
pub(crate) use inference::{Callbacks, infer};
mod video;
pub(crate) use video::RemoteVideoReader;
mod speech;
pub(crate) use speech::register_speech;

/// Model context and attachments belong to the submitting reverse worker.
/// Never follow the active workspace, a swarm alias or a command worker.
fn submitting_worker(session_id: &str, client_env: &str) -> Result<Option<Arc<Client>>> {
    let envs = SESSION_ENVS.lock().unwrap_or_else(|e| e.into_inner());
    let mut matching = envs
        .get(session_id)
        .into_iter()
        .flat_map(|entry| entry.envs.values())
        .filter(|slot| slot.online() && slot.config.command.is_empty())
        .filter_map(|slot| slot.client.as_ref())
        .filter(|client| client.client_env.as_deref() == Some(client_env));
    let client = matching.next().cloned();
    anyhow::ensure!(matching.next().is_none(), "ambiguous submitting worker");
    Ok(client)
}

const GLOBAL_POOL_KEY: &str = "__default__";
static CLIENTS: std::sync::LazyLock<tokio::sync::Mutex<HashMap<String, Arc<Client>>>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(HashMap::new()));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

// Keep the original public path for runtime and TUI callers.
pub use jcode_tool_types::UnknownToolOutcome;

pub(crate) struct NoModel;
#[async_trait::async_trait]
impl crate::provider::Provider for NoModel {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[jcode_message_types::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        anyhow::bail!("the execution worker never calls a model")
    }
    fn name(&self) -> &str {
        "exec-worker"
    }
    fn fork(&self) -> Arc<dyn crate::provider::Provider> {
        Arc::new(NoModel)
    }
}

#[path = "remote_exec/worker.rs"]
mod worker;
mod worker_callbacks;
pub(crate) use gateway::connect_worker_to_gateway_controlled;
pub(crate) use worker::WorkerLifecycle;
#[cfg(test)]
use worker::*;
pub use worker::{run_worker, run_worker_stdio};

#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod swarm_binding_tests;
#[cfg(test)]
#[path = "remote_exec_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "remote_exec/tests.rs"]
mod upstream_worker_tests;
