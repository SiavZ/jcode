// Purpose: Own per-connection translation state, request IDs and the persisted metadata type.
// Invariants: IDs are unique across connections.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/creation_policy.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/metadata.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/preview.rs
// ├── crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate/session_files.rs
// ├── crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate/session_records.rs
// ├── crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity_tests.rs
// ├── crates/jcode-harness-api-server/src/translate/usage.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/rewind_tests.rs
// ├── crates/jcode-harness-api-server/src/user_response_capability_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/allocator.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/public_acceptance_tests.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/attachment.rs
// ├── crates/jcode-harness-api-server/src/translate/creation_policy.rs
// ├── crates/jcode-harness-api-server/src/translate/credentials.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/messages.rs
// ├── crates/jcode-harness-api-server/src/translate/metadata.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/recent_index.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate/session_controls.rs
// ├── crates/jcode-harness-api-server/src/translate/session_files.rs
// ├── crates/jcode-harness-api-server/src/translate/session_list.rs
// ├── crates/jcode-harness-api-server/src/translate/session_records.rs
// ├── crates/jcode-harness-api-server/src/translate/subscription.rs
// ├── crates/jcode-harness-api-server/src/translate/terminals.rs
// ├── crates/jcode-harness-api-server/src/translate/text_frames.rs
// ├── crates/jcode-harness-api-server/src/translate/tool_events.rs
// ├── crates/jcode-harness-api-server/src/translate/turn_identity_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-harness-api-server/src/translate_tests/rewind_tests.rs
// └── crates/jcode-harness-api-server/src/user_response_capability_tests.rs

//! Pure JSON-to-JSON translation between the harness API and the legacy
//! internal protocol. Kept side-effect free so it is trivially unit-testable.

mod archive;
mod attachment;
#[path = "translate_attachment_frames.rs"]
mod attachment_frames;
mod control_replies;
mod creation_policy;
mod credentials;
mod events;
mod history;
mod messages;
mod metadata;
mod models;
mod preview;
mod recent_index;
mod requests;
mod rewind;
#[cfg(test)]
#[path = "translate_tests/rewind_tests.rs"]
mod rewind_tests;
mod session_controls;
mod session_files;
mod session_list;
mod session_records;
mod subscription;
mod terminals;
#[cfg(test)]
#[path = "translate_tests.rs"]
mod tests;
mod text_frames;
mod tool_events;
mod turn_identity;
#[cfg(test)]
mod turn_identity_tests;
mod usage;

#[cfg(test)]
#[path = "user_response_capability_tests.rs"]
mod user_response_capability_tests;

use control_replies::SimpleKind;
use jcode_harness_api::{
    ApiEvent, ErrorCode, HistoryMessage, ModelRouteInfo, ServerFrame, SessionInfo, TextMatch,
    TurnStopReason,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::sync::{
    Mutex, MutexGuard, OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::{SystemTime, UNIX_EPOCH};

fn context_tokens(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

#[cfg(test)]
pub(crate) fn jcode_home_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where a translated client request should go.
#[derive(Debug)]
// Short-lived per-request value; boxing ServerFrame would touch every reply site.
#[allow(clippy::large_enum_variant)]
pub enum Outbound {
    /// Forward to the legacy daemon connection.
    Legacy(Value),
    /// Answer the API client directly (no daemon round trip needed).
    Reply(ServerFrame),
}

// Broadcast daemon replies require globally unique ids across bridge connections.
static NEXT_LEGACY_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_TEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Per-connection translation state.
#[derive(Debug, Default)]
pub struct BridgeState {
    turn_fence: turn_identity::TurnFence,
    turn_usage: usage::TurnUsage,
    /// Cleared before every redirect so EOF can never target a borrowed session.
    owns_attachment: bool,
    /// Refreshed from an authoritative source-daemon Ping before each list.
    pub user_connected_sessions: std::collections::HashSet<String>,
    pub user_connected_session_dirs: std::collections::BTreeMap<String, String>,
    pub runtime_commands_supported: bool,
    /// Set only after a safe legacy ping capability probe succeeds.
    pub session_tools_supported: bool,
    pub session_tool_policy_supported: bool,
    /// The daemon accepts soft interrupt ids and per-id cancellation, and
    /// replies to `background_tool` with a result.
    pub soft_interrupt_ids_supported: bool,
    /// Leftover queue size reported just before the current turn's `done`.
    pending_soft_interrupts_at_done: Option<u32>,
    /// Whether an unannounced transport loss should crash the attached session.
    pub crash_on_disconnect: bool,
    /// The embedded handoff must not restore a disconnected target from disk.
    pub(super) require_live: bool,
    /// Client-side inline response renderer, negotiated in Hello.
    pub supports_user_response: bool,
    pub supports_tool_output_delta: bool,
    /// Client name from Hello, forwarded on subscribe (e.g. `jcode-ios/0.3.0`).
    pub client_name: Option<String>,
    /// Session id assigned by the daemon for this connection.
    pub session_id: Option<String>,
    /// In-flight legacy `message` id, correlating `done` with `turn_done`.
    pending_message_id: Option<u64>,
    /// Current attempt's text; completed messages stay retractable until commit.
    text_message_id: Option<String>,
    // Tuple fields: correlation id, text, whether TextDone was emitted.
    text_attempt: Vec<(String, String, bool)>,
    text_response_ended: bool,
    /// A turn can belong to another attachment or a server-initiated wake.
    observed_turn_active: bool,
    /// Deduplicate specific limit/cancel notices from the subsequent failure.
    turn_stop_reason: Option<TurnStopReason>,
    activity_version: u64,
    pending_activity_snapshots: std::collections::HashMap<u64, u64>,
    /// Control requests also emit done, sometimes after their richer reply.
    /// Retain those ids until done so they never terminate an observed turn.
    pending_control_done_ids: std::collections::HashSet<u64>,
    /// Soft interrupts normally join an active turn, but the daemon promotes
    /// one received while idle into a new turn. Retain their ids so a matching
    /// `done` can become `turn_done` without confusing queued interrupts with
    /// the active ordinary message.
    pending_soft_interrupt_ids: Vec<u64>,
    /// Legacy id of an in-flight `create/attach` subscribe.
    pending_attach_id: Option<(u64, u64, Option<String>)>,
    /// Live discovery can finish before the attach-state reply, notably for empty configs.
    pending_mcp_ready: BTreeMap<String, ServerFrame>,
    /// Subscribe errors can arrive before the correlated state response.
    pending_attach_subscribe_id: Option<u64>,
    /// Subscribe history may arrive before or after the correlated state reply.
    /// Keep its correlation independently, and consume even non-recovery history
    /// so duplicates cannot later inject a continuation into a completed turn.
    pending_recovery_history: Option<(u64, Option<String>)>,
    /// Legacy and API ids for an in-flight session fork.
    pending_fork_id: Option<(u64, u64)>,
    /// Legacy id of the unsolicited model-catalog probe sent after attach. Its
    /// reply becomes a `model_info` event rather than a request reply, so it is
    /// tracked apart from `pending_simple`.
    pending_model_probe: Option<u64>,
    /// Legacy id -> API id for simple acked requests (ping, clear, ...).
    pending_simple: Vec<(u64, u64, SimpleKind)>,
    /// Every session the daemon has told us about, newest snapshot wins.
    ///
    /// The legacy protocol has no session-list request, but it volunteers the
    /// full set on every `state` event, so the bridge remembers it rather than
    /// answering `list_sessions` with only the one session this connection
    /// happens to be attached to.
    known_sessions: Vec<String>,
    /// Working directory per session, as far as it is known.
    session_dirs: std::collections::BTreeMap<String, String>,
    /// Directory sent with an in-flight `create_session` subscribe. A fresh
    /// session has no persisted metadata until its first prompt, so the
    /// attach reply falls back to this instead of reporting no directory.
    pending_create_dir: Option<String>,
    /// Models the daemon last reported for this session.
    ///
    /// The daemon volunteers the catalog on attach and again whenever it
    /// changes, so `list_models` is answered from here rather than by asking
    /// again: a picker that opens instantly is the difference between a usable
    /// model switcher and a spinner.
    available_models: Vec<String>,
    /// An empty catalog is a valid snapshot, not an uninitialized cache.
    model_catalog_loaded: bool,
    /// Model currently serving the session, tracked alongside the catalog so
    /// a picker can mark the active entry.
    current_model: Option<String>,
    current_provider: Option<String>,
    /// Credential the daemon resolved for the session (`oauth`/`api_key`).
    current_credential: Option<String>,
    /// OAuth account label the daemon routed this session to.
    current_account: Option<String>,
    /// Reasoning effort last reported by the daemon, so identity events can
    /// carry it without a round trip.
    current_effort: Option<String>,
    available_routes: Vec<ModelRouteInfo>,
    /// Deltas can precede the first catalog or a delayed snapshot reply.
    model_usage_updates: BTreeMap<(String, String, String), jcode_harness_api::ModelUsage>,
}

impl BridgeState {
    pub fn with_crash_on_disconnect(crash_on_disconnect: bool) -> Self {
        Self {
            crash_on_disconnect,
            ..Self::default()
        }
    }
}

/// The small, canonical subset of a persisted `Session` needed by list and
/// attach responses. Serde skips the heavyweight transcript fields without
/// materializing them.
#[derive(Debug, Default, Deserialize)]
struct PersistedSessionMetadata {
    #[serde(default)]
    working_dir: Option<String>,
    /// Generated or imported title.
    #[serde(default)]
    title: Option<String>,
    /// User-provided rename, which is what `Session::display_title` prefers.
    #[serde(default)]
    custom_title: Option<String>,
    #[serde(default)]
    todo_title: Option<String>,
    #[serde(default)]
    saved: bool,
    #[serde(default)]
    save_label: Option<String>,
    #[serde(skip)]
    updated_at_ms: Option<i64>,
    #[serde(skip)]
    last_active_at_ms: Option<i64>,
}

/// Whether translating this daemon event may perform synchronous file I/O.
///
/// Keep in sync with the arms of [`BridgeState::legacy_event_to_api`] that
/// read persisted session records or side-panel files. Everything else is
/// pure in-memory translation and must not pay for `block_in_place`.
pub fn legacy_event_may_block(event: &Value) -> bool {
    if event["type"] == "turn_event" {
        return legacy_event_may_block(&event["event"]);
    }
    matches!(
        event["type"].as_str(),
        Some("state" | "side_panel_state" | "split_response" | "history")
    )
}

impl BridgeState {
    pub(super) fn eof_cleanup(&mut self) -> Option<(String, Option<Value>)> {
        if !self.owns_attachment || self.pending_attach_id.is_some() {
            return None;
        }
        let session = self.session_id.clone()?;
        let cancel = (self.observed_turn_active
            || self.pending_message_id.is_some()
            || !self.pending_soft_interrupt_ids.is_empty())
        .then(|| json!({"type": "cancel", "id": self.legacy_id()}));
        Some((session, cancel))
    }

    fn legacy_id(&mut self) -> u64 {
        NEXT_LEGACY_ID.fetch_add(1, Ordering::Relaxed)
    }

    fn session(&self) -> String {
        self.session_id.clone().unwrap_or_default()
    }

    fn images(event: &Value) -> Vec<jcode_harness_api::RenderedImage> {
        serde_json::from_value(event["images"].clone()).unwrap_or_default()
    }

    fn token_count(value: &Value) -> Option<usize> {
        value.as_u64().and_then(|n| usize::try_from(n).ok())
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn jcode_home() -> Option<std::path::PathBuf> {
        match jcode_storage::jcode_dir() {
            Ok(dir) => Some(dir),
            Err(error) => {
                eprintln!("harness API bridge: cannot resolve jcode home: {error}");
                None
            }
        }
    }

    fn state_write_guard() -> MutexGuard<'static, ()> {
        static STATE_WRITES: OnceLock<Mutex<()>> = OnceLock::new();
        STATE_WRITES
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn error_reply(api_id: u64, code: ErrorCode, message: &str) -> Vec<Outbound> {
        vec![Outbound::Reply(ServerFrame::reply(
            api_id,
            ApiEvent::Error {
                code,
                message: message.to_string(),
            },
        ))]
    }

    fn take_simple(&mut self, legacy_id: u64, kind: SimpleKind) -> Option<u64> {
        let index = self
            .pending_simple
            .iter()
            .position(|(id, _, k)| *id == legacy_id && *k == kind)?;
        Some(self.pending_simple.remove(index).1)
    }
}
