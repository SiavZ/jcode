// Purpose: Define sync progress, wire records, retry tracking, persistence notifications and bounded transcript text.
// Invariants: Bound dirty hints, reject unsafe session IDs and preserve Unicode truncation and stable prefix fingerprints.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_http_tests.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync/background.rs
// ├── crates/jcode-base/src/mobile_sync/commits.rs
// ├── crates/jcode-base/src/mobile_sync/host.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync/journal.rs
// ├── crates/jcode-base/src/mobile_sync/locks.rs
// ├── crates/jcode-base/src/mobile_sync/niri.rs
// ├── crates/jcode-base/src/mobile_sync/scheduler.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail.rs
// ├── crates/jcode-base/src/mobile_sync/todo_payload.rs
// ├── crates/jcode-base/src/mobile_sync/tools.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_byte_count_tests.rs
// ├── crates/jcode-base/src/mobile_sync_diagnostics_tests.rs
// ├── crates/jcode-base/src/mobile_sync_direct_count_tests.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_http_tests.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache.rs
// ├── crates/jcode-base/src/mobile_sync_progress.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/mobile_sync_thumbnail_cache.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync/background.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail_pipeline_tests.rs
// ├── crates/jcode-base/src/mobile_sync/tools.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload_tests.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_byte_count_tests.rs
// ├── crates/jcode-base/src/mobile_sync_diagnostics_tests.rs
// ├── crates/jcode-base/src/mobile_sync_direct_count_tests.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache_tests.rs
// ├── crates/jcode-base/src/mobile_sync_progress.rs
// ├── crates/jcode-base/src/mobile_sync_progress_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/bounded_wire_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// ├── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
// ├── crates/jcode-base/src/mobile_sync_thumbnail_cache.rs
// ├── crates/jcode-base/src/mobile_sync_thumbnail_cache_clone_tests.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/todo/persistence.rs
// └── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
//! Mobile transcript sync.
//!
//! When the user turns mobile sync on (`jcode mobile enable`), jcode uploads
//! session transcripts to the Jcode account API so the iOS app can show them.
//! Local sessions and sessions running on Jcode Cloud machines both upload with
//! the account API key. Uploads are incremental: per-session high-water marks
//! (message count + transcript and todo revisions) live in `~/.jcode/mobile_sync.json`.
//! Successful session persistence wakes a debounced incremental pass. A 20s
//! reconciliation by one daemon per home catches external saves and retries.
//!
//! Only user-visible text is uploaded: user/assistant text, tool calls as a
//! one-line summary, and tool results truncated. Assistant markdown images in
//! the generated-image store and visible image attachments become bounded
//! thumbnails. Hidden reasoning, arbitrary local files and provider-native
//! blobs are never sent.

use crate::session::Session;
use crate::storage;
use crate::subscription_api;
use anyhow::{Context, Result};
use jcode_message_types::{ContentBlock, Role};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Only compile-time labels enter timing records. Never include session IDs,
// endpoints, credentials, payloads, or error strings here. Drop also covers
// early returns, propagated errors and cancellation without changing budgets.
struct SyncTiming {
    stage: &'static str,
    outcome: &'static str,
    started: Instant,
}

impl SyncTiming {
    fn new(stage: &'static str) -> Self {
        Self {
            stage,
            outcome: "incomplete",
            started: Instant::now(),
        }
    }

    fn record(&self) -> String {
        format!(
            "mobile_sync stage={} outcome={} duration_ms={}",
            self.stage,
            self.outcome,
            self.started.elapsed().as_millis()
        )
    }
}

impl Drop for SyncTiming {
    fn drop(&mut self) {
        crate::logging::info(&self.record());
    }
}

pub const SYNC_INTERVAL: Duration = Duration::from_secs(20);
const MAX_MESSAGES_PER_UPLOAD: usize = 200;
const MAX_UPLOAD_BYTES: usize = 4 * 1024 * 1024;
// The 3 MiB message budget leaves room for four JSON-escaped metadata
// fields (up to six bytes per input byte), todos, delimiters and counters.
const MAX_METADATA_FIELD_BYTES: usize = 16 * 1024;
const MAX_TOOL_RESULT_CHARS: usize = 4_000;
const MAX_TEXT_CHARS: usize = 100_000;
const MAX_STRUCTURED_TOOLS: usize = 32;
const MAX_TOOL_INPUT_BYTES: usize = 8 * 1024;
const MAX_TOOL_ID_BYTES: usize = 256;
const MAX_STRUCTURED_BYTES: usize = 240 * 1024;
// Bump when existing cloud rows need replaying, even if snapshot bytes and
// visible-message fingerprints are unchanged. Missing versions deserialize as 0.
const WIRE_VERSION: u32 = 2;
// The two high bits in the stored snapshot length mark image and tool schema upgrades.
const SNAPSHOT_EPOCH: u64 = 3_u64 << 62;
/// Only sessions touched within this window are synced on enable.
const BACKFILL_WINDOW: Duration = Duration::from_secs(14 * 24 * 3600);
const SYNC_DEBOUNCE: Duration = Duration::from_millis(150);
// Also bounded when no background worker runs or mobile sync is disabled.
// Evicted hints are recovered by the periodic snapshot/journal reconciliation.
const MAX_DIRTY_SESSIONS: usize = 1024;
static PERSISTED: tokio::sync::Notify = tokio::sync::Notify::const_new();
static PRIORITY_WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
// One buffered hint covers all new rows, including uploads during a claim.
pub(crate) static LOCAL_PHONE_SESSION_UPLOADED: tokio::sync::Notify =
    tokio::sync::Notify::const_new();
static DIRTY_SESSIONS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static SYNC_PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static SYNC_MEMORY: Mutex<Option<SyncMemory>> = Mutex::new(None);

// Process-local only: restarting, changing account/endpoint/home, or toggling
// sync starts fresh. Failed uploads never advance durable successful progress.
#[derive(Default)]
struct SyncMemory {
    scope: (PathBuf, u64, String, u64),
    failures: BTreeMap<String, FailedSession>,
    journals: journal::Cache,
    todos: todo_payload::Watch,
}

struct FailedSession {
    revision: SessionRevision,
    attempts: u32,
    retry_at: Instant,
    read_error: bool,
    accepted: Option<scheduler::Accepted>,
}

impl SyncMemory {
    fn deferred(&mut self, id: &str, revision: SessionRevision, fresh: bool, now: Instant) -> bool {
        if fresh
            || self
                .failures
                .get(id)
                .is_some_and(|failure| failure.revision != revision)
        {
            self.failures.remove(id);
        }
        self.failures
            .get(id)
            .is_some_and(|failure| now < failure.retry_at)
    }

    fn failed(
        &mut self,
        id: &str,
        revision: SessionRevision,
        now: Instant,
        read_error: bool,
    ) -> &mut FailedSession {
        let attempts = self
            .failures
            .get(id)
            .map_or(1, |f| f.attempts.saturating_add(1));
        if self.failures.len() >= MAX_DIRTY_SESSIONS && !self.failures.contains_key(id) {
            self.failures.pop_first();
        }
        let seconds = 20u64
            .saturating_mul(1u64 << attempts.saturating_sub(1).min(4))
            .min(300);
        self.failures
            .entry(id.to_owned())
            .insert_entry(FailedSession {
                revision,
                attempts,
                retry_at: now + Duration::from_secs(seconds),
                read_error,
                accepted: None,
            })
            .into_mut()
    }
}

/// Called only after a durable session write, never after sync-state writes.
/// Notify retains a permit while an upload is running. The set also retains
/// same-millisecond writes which the reconciliation mtime cannot distinguish.
pub(crate) fn notify_session_persisted(id: &str) {
    mark_dirty(id);
    PERSISTED.notify_one();
    PRIORITY_WAKE.notify_one();
}

fn mark_dirty(id: &str) {
    if !valid_session_id(id) {
        return;
    }
    let mut dirty = DIRTY_SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    if dirty.len() == MAX_DIRTY_SESSIONS && !dirty.contains(id) {
        dirty.pop_first();
    }
    dirty.insert(id.to_owned());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SessionRevision {
    transcript: [u64; 4],
    todos: Option<[u64; 4]>,
}

impl SessionRevision {
    fn mtime_ms(self) -> u64 {
        let [snapshot, _, journal, _] = self.transcript;
        let [todos, _, plan, _] = self.todos.unwrap_or([0; 4]);
        snapshot.max(journal).max(todos).max(plan) / 1_000_000
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct MobileSyncState {
    #[serde(default)]
    pub enabled: bool,
    /// Fences uploads started before a disable/re-enable cycle.
    #[serde(default)]
    pub generation: u64,
    /// The user turned off messages from the phone to sessions running here
    /// (`jcode mobile messages off`). Transcript sync is unaffected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub phone_messages_off: bool,
    /// The user explicitly ran `jcode mobile disable`. The daemon never
    /// re-enables sync automatically after this.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opted_out: bool,
    /// Digest of the endpoint and account credential, never the credential itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// session id -> progress
    #[serde(default)]
    pub sessions: BTreeMap<String, SessionProgress>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionProgress {
    /// Wire schema successfully uploaded for this snapshot. Independent of file
    /// revisions so representation upgrades cannot take the unchanged fast path.
    #[serde(default)]
    pub wire_version: u32,
    /// Number of transcript entries already uploaded.
    pub uploaded: usize,
    /// Latest transcript or todo mtime (unix ms) at the last successful pass.
    pub mtime_ms: u64,
    /// Snapshot and journal (nanosecond mtime, byte length). Older state files
    /// omit this and receive one full reconciliation on upgrade.
    #[serde(default)]
    pub revision: Option<[u64; 4]>,
    /// Todo list and plan (nanosecond mtime, byte length), when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo_revision: Option<[u64; 4]>,
    /// Hash of previously uploaded visible entries. Rewrites below the count
    /// high-water mark must be replayed, not mistaken for metadata-only saves.
    #[serde(default)]
    pub fingerprint: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Hash)]
pub struct WireMessage {
    pub seq: usize,
    pub role: &'static str,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<WireToolCall>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_results: Vec<WireToolResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<WireImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Hash)]
pub struct WireToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, PartialEq, Hash)]
pub struct WireToolResult {
    pub tool_use_id: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Hash)]
pub struct WireImage {
    pub media_type: String,
    pub data: String,
}

fn truncate(text: &str, max: usize) -> String {
    let mut out = BoundedText::new(max);
    out.push(text);
    out.text
}

fn bounded_metadata(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_METADATA_FIELD_BYTES.min(text.len()))]
}

/// Assemble the exact prefix of joined blocks without visiting or copying their
/// discarded tails. Keep checking block kinds separately for role selection.
struct BoundedText {
    text: String,
    remaining: usize,
    truncated: bool,
}

impl BoundedText {
    fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            remaining: max,
            truncated: false,
        }
    }

    fn push(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        // Byte length is an inexpensive upper bound on the scalar count. Most
        // small blocks fit immediately, without a scalar-by-scalar walk.
        if text.len() <= self.remaining {
            self.remaining -= text.chars().count();
            self.text.push_str(text);
            return;
        }
        // Count a bounded byte prefix with str's optimized scalar counter,
        // then inspect only the few additional scalars needed for Unicode.
        let mut prefix_end = self.remaining;
        while !text.is_char_boundary(prefix_end) {
            prefix_end -= 1;
        }
        let prefix_chars = text[..prefix_end].chars().count();
        let mut chars = text[prefix_end..].char_indices();
        if let Some((end, _)) = chars.nth(self.remaining - prefix_chars) {
            self.text.push_str(&text[..prefix_end + end]);
            self.text.push_str("\n… (truncated)");
            self.remaining = 0;
            self.truncated = true;
        } else {
            self.remaining -= text.chars().count();
            self.text.push_str(text);
        }
    }
}

#[cfg(test)]
fn wire_fingerprint(messages: &[WireMessage], end: usize) -> u64 {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    for message in messages.iter().take_while(|message| message.seq < end) {
        message.hash(&mut hash);
    }
    hash.finish()
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    pub sessions_uploaded: usize,
    pub messages_uploaded: usize,
    pub errors: usize,
}

pub(crate) fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

#[path = "mobile_sync/auto_enable.rs"]
mod auto_enable;
mod background;
pub(crate) mod commits;
mod host;
mod http;
#[path = "mobile_sync_incremental_cache.rs"]
mod incremental_cache;
mod journal;
mod locks;
#[cfg(target_os = "linux")]
pub mod niri;
#[path = "mobile_sync_progress.rs"]
mod progress;
#[path = "mobile_sync_helpers_01.rs"]
mod reconciliation;
mod scheduler;
mod state;
mod thumbnail;
#[path = "mobile_sync_thumbnail_cache.rs"]
mod thumbnail_cache;
mod todo_payload;
mod tools;
#[path = "mobile_sync/wire_payload.rs"]
mod wire_payload;

pub(crate) use auto_enable::daemon_http_client;
pub use auto_enable::{auto_enable_if_entitled, user_opted_out};
#[cfg(test)]
use background::background_sync;
pub use background::spawn_background_sync;
pub use host::session_source;
pub(crate) use host::{host_name, machine_name};
#[cfg(test)]
use http::upload_bytes;
pub use http::{SyncedSession, discover_cloud_sessions, list_cloud_sessions, wipe_remote};
#[cfg(test)]
use http::{
    UPLOAD_RESPONSE_DRAIN_LIMIT, drain_upload_response, list_cloud_sessions_with_endpoint,
    upload_http_outcome,
};
use http::{UploadBody, upload};
use locks::state_lock;
#[cfg(test)]
use reconciliation::{candidate_sessions, incremental_messages};
use reconciliation::{local_edit_stats, session_revision, sync_pass};
pub use reconciliation::{sync_once, synced_session_title};
pub(crate) use state::phone_messages_enabled;
#[cfg(test)]
use state::{MAX_CACHED_STATE_BYTES, PARSED_STATE, merge_progress};
use state::{commit_progress, load_state_snapshot, state_path, sync_still_enabled};
pub use state::{is_enabled, load_state, save_state, set_phone_messages_off};
use thumbnail::image_thumbnail;
#[cfg(test)]
use tools::bounded_tool_input;
use tools::{append_tool_summary, serialized_byte_len, structured_tools};
use wire_payload::message_chunks;
pub use wire_payload::wire_messages;
#[cfg(test)]
use wire_payload::{attached_images, generated_images};

#[cfg(test)]
#[path = "mobile_sync_backoff_tests.rs"]
mod backoff_tests;
#[cfg(test)]
#[path = "mobile_sync_byte_count_tests.rs"]
mod byte_count_tests;
#[cfg(test)]
#[path = "mobile_sync_diagnostics_tests.rs"]
mod diagnostics_tests;
#[cfg(test)]
#[path = "mobile_sync_direct_count_tests.rs"]
mod direct_count_tests;
#[cfg(test)]
#[path = "mobile_sync_http_tests.rs"]
mod http_tests;
#[cfg(test)]
#[path = "mobile_http_tests.rs"]
mod mobile_http_tests;
#[cfg(test)]
#[path = "mobile_sync_tests.rs"]
mod tests;
