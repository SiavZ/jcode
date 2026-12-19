//! Purpose: Define gateway handlers, wire constants, public types and shared HTTP responses.
//! Invariants: Header and capability names remain wire compatible. Dropping the gateway aborts its listener.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway/admin_reads.rs
//! ├── crates/jcode-serverless/src/gateway/cancellation.rs
//! ├── crates/jcode-serverless/src/gateway/client_identity.rs
//! ├── crates/jcode-serverless/src/gateway/disk.rs
//! ├── crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway/handoff.rs
//! ├── crates/jcode-serverless/src/gateway/hardware.rs
//! ├── crates/jcode-serverless/src/gateway/idle.rs
//! ├── crates/jcode-serverless/src/gateway/inventory.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/onboarding.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/gateway/request.rs
//! ├── crates/jcode-serverless/src/gateway/session_index.rs
//! ├── crates/jcode-serverless/src/gateway/session_usage.rs
//! ├── crates/jcode-serverless/src/gateway/sessions.rs
//! ├── crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/gateway/turn_log.rs
//! ├── crates/jcode-serverless/src/gateway/turn_stream.rs
//! ├── crates/jcode-serverless/src/gateway/turn_types.rs
//! ├── crates/jcode-serverless/src/gateway/turns.rs
//! ├── crates/jcode-serverless/src/gateway/usage.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-app-core/src/serverless_runtime.rs
//! ├── crates/jcode-serverless-tui/src/cost.rs
//! ├── crates/jcode-serverless-tui/src/dashboard_tests.rs
//! ├── crates/jcode-serverless-tui/src/demo.rs
//! ├── crates/jcode-serverless-tui/src/history.rs
//! ├── crates/jcode-serverless-tui/src/idle.rs
//! ├── crates/jcode-serverless-tui/src/main.rs
//! ├── crates/jcode-serverless-tui/src/onboarding.rs
//! ├── crates/jcode-serverless-tui/src/onboarding_dash.rs
//! ├── crates/jcode-serverless-tui/src/session_columns.rs
//! ├── crates/jcode-serverless-tui/src/session_columns_part_01.rs
//! ├── crates/jcode-serverless-tui/src/session_columns_part_02.rs
//! ├── crates/jcode-serverless-tui/src/sources.rs
//! ├── crates/jcode-serverless-tui/src/transcript.rs
//! ├── crates/jcode-serverless/src/bin/jcode-serverless-gateway.rs
//! ├── crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway/admin_reads.rs
//! ├── crates/jcode-serverless/src/gateway/cancellation.rs
//! ├── crates/jcode-serverless/src/gateway/cancellation/routes.rs
//! ├── crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway/hardware.rs
//! ├── crates/jcode-serverless/src/gateway/hardware_helpers_01.rs
//! ├── crates/jcode-serverless/src/gateway/idle.rs
//! ├── crates/jcode-serverless/src/gateway/inventory.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/metrics/host.rs
//! ├── crates/jcode-serverless/src/gateway/request.rs
//! ├── crates/jcode-serverless/src/gateway/session_index.rs
//! ├── crates/jcode-serverless/src/gateway/session_usage.rs
//! ├── crates/jcode-serverless/src/gateway/session_usage/backfill.rs
//! ├── crates/jcode-serverless/src/gateway/sessions.rs
//! ├── crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
//! ├── crates/jcode-serverless/src/gateway/turn_types.rs
//! ├── crates/jcode-serverless/src/gateway/turns.rs
//! ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
//! ├── crates/jcode-serverless/src/gateway/turns/errors.rs
//! ├── crates/jcode-serverless/src/gateway/turns_tests.rs
//! ├── crates/jcode-serverless/src/gateway/usage_snapshot.rs
//! └── crates/jcode-serverless/src/lib.rs
//! Authenticated multi-tenant HTTP gateway for Serverless Jcode.
//!
//! Session routes require a verified `X-Jcode-Tenant-Grant` and use a scoped
//! [`TenantContext`]. Health, account exchange and operator endpoints have
//! their own admission rules.

use crate::auth_proxy::{GRANT_HEADER, TenantGrantSigner};
use crate::{SecretString, TenantContext, TenantId};
use anyhow::Result;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

mod admin;
mod exchange;
mod request;
mod sessions;
mod startup;
use admin::admin_transcript_view;
pub use exchange::validate_byok_snapshot;
pub use startup::scan_inflight_checkpoints;

mod admin_reads;
mod cancellation;
mod client_identity;
mod disk;
pub mod handoff;
mod hardware;
pub use hardware::TenantHardwareSnapshot;
mod idle;
mod inventory;
mod metrics;
mod onboarding;
pub mod oplog;
pub use onboarding::{OnboardingEvent, TenantOnboardingSnapshot};
pub mod session_index;
mod session_usage;
mod turn_log;
pub use session_usage::{SessionErrorSnapshot, SessionUsageSnapshot, TurnUsage};
pub use turn_log::TurnLogEntry;
mod turn_stream;
mod turns;
mod usage;
pub use cancellation::{
    InterleaveRequest, LiveTurnEvent, LiveTurnProgress, live_event_reporter, live_interleave_taker,
    live_text_reporter, live_usage_reporter, report_live_usage,
};
pub use disk::DiskProfile;
pub use metrics::{
    ClosedSessionSnapshot, ConnectedClientSnapshot, GatewayStatusSnapshot, HostResources,
    MemoryProfile, ReloadHandler, ReloadRequest, TurnCheckpoint, TurnSnapshot, VaultTenantSummary,
    WorkerSnapshot,
};
use metrics::{GatewayMetrics, now_unix_s};
use turns::handle_live_turn;
pub use usage::meter as meter_worker;
pub use usage::{TenantEntitlementSnapshot, set_verified_account, set_verified_allowance};

pub const WORKER_UPGRADE_PROTOCOL: &str = "jcode-exec-worker";
/// Lifetime of gateway-minted Auth Proxy grants used while executing a turn.
/// Long agentic turns must not outlive their credential lookups.
const INTERNAL_TURN_GRANT_TTL_SECS: u64 = 24 * 3600;
pub const WORKDIR_HEADER: &str = "x-jcode-workdir";
/// Name of the execution environment a worker provides (e.g. laptop hostname).
pub const ENV_NAME_HEADER: &str = "x-jcode-env";
pub const ADMIN_TOKEN_HEADER: &str = "x-jcode-admin-token";
// A tool image can be 20 MiB before base64 encoding. Allow that image plus
// structured conversation history, while keeping every request strictly bounded.
pub const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
const MAX_HEADER_LINES: usize = 64;
const REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TURNS_PER_MINUTE: usize = 60;

/// Resolves `<tenant>/<session>` to a saved gateway session file, rejecting traversal.
fn admin_session_path(storage_root: &std::path::Path, rest: &str) -> Option<std::path::PathBuf> {
    let (tenant, session) = rest.split_once('/')?;
    let ok = |v: &str| {
        !v.is_empty()
            && v.len() <= 128
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    (ok(tenant) && ok(session)).then(|| {
        storage_root
            .join("tenants")
            .join(tenant)
            .join("sessions")
            .join(format!("{session}.json"))
    })
}
pub const CAPABILITIES_HEADER: &str = "x-jcode-capabilities";
/// Untrusted display metadata, never used to authorize or route a turn.
pub const CLIENT_VERSION_HEADER: &str = "x-jcode-client-version";
/// Optional worker handshake identity for locality telemetry, not authentication.
pub const CLIENT_ENV_HEADER: &str = "x-jcode-client-env";
use client_identity::{CLIENT_OS_HEADER, client_env, client_os, client_version};
pub const TURN_ID_HEADER: &str = "x-jcode-turn-id";
/// Set by a client that has no turn of its own in flight for the session, so
/// any turn the gateway still runs for it is orphaned (e.g. the client's local
/// server reloaded mid-turn) and may be cancelled in favor of this one.
pub const SUPERSEDE_STALE_TURN_HEADER: &str = "x-jcode-supersede-stale-turn";
/// Client opt-in for a `text/event-stream` turn response: live text and token
/// events, then one terminal `done` or `error` event. Older gateways ignore it
/// and reply with plain JSON, which clients detect by content type.
pub const STREAM_TURN_HEADER: &str = "x-jcode-stream-turn";

pub const CAP_TURNS_V1: &str = "turns.v1";
pub const CAP_WORKER_INFERENCE_V1: &str = "worker_inference.v1";
pub const CAP_ACCOUNT_ROUTING_V1: &str = "account_routing.v1";
/// Exact model and saved-account pins are honored rather than silently dropped.
pub const CAP_EXACT_ROUTE_V1: &str = "exact_route.v1";
pub const CAP_TURN_CONTEXT_V1: &str = "turn_context.v1";
pub const CAP_TURN_CONTROLS_V1: &str = "turn_controls.v1";
pub const CAP_TURN_CANCEL_V1: &str = "turns.cancel.v1";
pub const CAP_IDLE_CLOSE_V1: &str = "worker.idle_close.v1";
pub const CAP_EXEC_WORKER_V1: &str = "exec_worker.v1";
pub const CAP_OUTPUT_CHUNK_V1: &str = "output_chunk.v1";
pub const CAP_PROBE_ENV_V1: &str = "probe_env.v1";
pub const CAP_RUN_HOOK_V1: &str = "run_hook.v1";
pub const CAP_TURN_PROGRESS_V1: &str = "turns.progress.v1";
pub const CAP_TURN_STREAM_V1: &str = "turns.stream.v1";

pub const SERVER_SUPPORTED_CAPABILITIES: &[&str] = &[
    CAP_TURNS_V1,
    "handoff.v1",
    CAP_TURN_CONTEXT_V1,
    CAP_TURN_CONTROLS_V1,
    CAP_ACCOUNT_ROUTING_V1,
    CAP_WORKER_INFERENCE_V1,
    CAP_EXACT_ROUTE_V1,
    CAP_TURN_CANCEL_V1,
    CAP_EXEC_WORKER_V1,
    CAP_OUTPUT_CHUNK_V1,
    CAP_PROBE_ENV_V1,
    CAP_RUN_HOOK_V1,
    CAP_TURN_PROGRESS_V1,
    CAP_TURN_STREAM_V1,
];

mod turn_types;
pub use turn_types::{TurnContext, TurnRequest, TurnResult, TurnRoute};

pub type TurnExecutor = Arc<
    dyn Fn(
            TenantContext,
            String,
            TurnRequest,
        ) -> Pin<Box<dyn Future<Output = Result<TurnResult>> + Send>>
        + Send
        + Sync,
>;

pub type WorkerAttachHandler = Arc<
    dyn Fn(
            TenantContext,
            String,
            TcpStream,
            Option<String>,
            Option<String>,
            Option<String>,
        ) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

pub type AccountVerifier =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<TenantId>> + Send>> + Send + Sync>;

#[derive(Debug, Clone, serde::Deserialize)]
pub struct AuthExchangeRequest {
    pub account_token: String,
    #[serde(default = "default_provider")]
    pub provider: String,
    /// Optional BYOK provider credentials imported from the user's local/cloud auth
    /// into the out-of-process AuthProxy vault. Never persisted in the gateway.
    #[serde(default)]
    pub credentials: HashMap<String, String>,
    /// Exact-slot OAuth refresh metadata, forwarded only to the isolated proxy.
    /// Never persisted in the gateway or included in client-facing diagnostics.
    #[serde(default)]
    pub oauth_credentials: HashMap<String, serde_json::Value>,
    #[serde(default)]
    pub routing: Option<jcode_provider_core::VaultRoutingManifest>,
    /// Account email, used to label this tenant in the operator dashboard.
    /// Never used for auth; purely cosmetic metadata stored in account.json.
    #[serde(default)]
    pub account_email: Option<String>,
}

#[derive(Clone, Default)]
pub struct GatewayHandlers {
    pub turn_executor: Option<TurnExecutor>,
    pub worker_attach: Option<WorkerAttachHandler>,
    /// Verifies a Jcode account token and returns the canonical `TenantId` for `POST /v1/auth/exchange`.
    pub account_verifier: Option<AccountVerifier>,
    /// Triggered by authenticated `POST /v1/admin/reload` (e.g. from a GitHub Release webhook).
    pub reload_handler: Option<ReloadHandler>,
    /// When set, `GET /v1/admin/status` and `POST /v1/admin/reload` require `X-Jcode-Admin-Token` matching this secret.
    pub admin_token: Option<SecretString>,
    /// Optional override for per-tenant turns/minute rate limit (defaults to 60).
    pub max_turns_per_minute: Option<usize>,
}

pub struct ServerlessGateway {
    addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl ServerlessGateway {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for ServerlessGateway {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn default_provider() -> String {
    "anthropic".to_string()
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify that a client advertising `X-Jcode-Capabilities` supports all
/// `required` capabilities. Clients that do not send the header are treated as
/// unspecified (legacy/curl) so basic tooling keeps working.
pub fn check_capabilities(
    header: Option<&str>,
    required: &[&str],
) -> std::result::Result<(), Vec<String>> {
    let Some(raw) = header else {
        return Ok(());
    };
    let offered: HashSet<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|req| !offered.contains(**req))
        .map(|s| (*s).to_string())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}

async fn respond(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}

/// Session identifiers accepted by the gateway and safe as local store keys.
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests;
