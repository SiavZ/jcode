// Purpose: Define client and server memory samples, forward process events and derive memory diagnostics.
// Invariants: Keep unavailable counters optional and bound derived differences and retained resident estimates.
// Outbound module/file tree:
// crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/runtime_memory_log_tests.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-app-core/src/agent/compaction/image_recovery.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/history_state.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_compaction.rs
// ├── crates/jcode-app-core/src/server/client_disconnect_cleanup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_session/clear.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_turn_execution.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/memory_monitor.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_memory_sampling.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/embedding_stub.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/runtime_memory_log/journal.rs
// ├── crates/jcode-base/src/runtime_memory_log/sampling.rs
// ├── crates/jcode-base/src/runtime_memory_log_tests.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile/summary.rs
// ├── crates/jcode-tui/src/tui/app/prelude.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory.rs
// ├── crates/jcode-tui/src/tui/app/runtime_memory/totals.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
use anyhow::Result;
use chrono::Utc;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

mod journal;
mod sampling;
pub use journal::*;
pub use sampling::RuntimeMemoryLogController;

static EVENT_SINK: OnceLock<Mutex<Option<mpsc::UnboundedSender<RuntimeMemoryLogEvent>>>> =
    OnceLock::new();

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemorySample {
    pub schema_version: u32,
    pub kind: String,
    pub timestamp: String,
    pub timestamp_ms: i64,
    pub source: String,
    pub trigger: RuntimeMemoryLogTrigger,
    pub sampling: RuntimeMemoryLogSampling,
    pub server: ServerRuntimeMemoryServer,
    pub process: crate::process_memory::ProcessMemorySnapshot,
    pub process_diagnostics: ServerRuntimeMemoryProcessDiagnostics,
    pub clients: ServerRuntimeMemoryClients,
    pub background: ServerRuntimeMemoryBackground,
    pub embeddings: ServerRuntimeMemoryEmbeddings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sessions: Option<ServerRuntimeMemorySessions>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientRuntimeMemorySample {
    pub schema_version: u32,
    pub kind: String,
    pub timestamp: String,
    pub timestamp_ms: i64,
    pub source: String,
    pub trigger: RuntimeMemoryLogTrigger,
    pub sampling: RuntimeMemoryLogSampling,
    pub client: ClientRuntimeMemoryClient,
    pub process: crate::process_memory::ProcessMemorySnapshot,
    pub process_diagnostics: ServerRuntimeMemoryProcessDiagnostics,
    pub totals: ClientRuntimeMemoryTotals,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_render: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side_panel_render: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mermaid: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visual_debug: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientRuntimeMemoryClient {
    pub client_instance_id: String,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_session_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub is_remote: bool,
    pub is_processing: bool,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ClientRuntimeMemoryTotals {
    pub session_json_bytes: u64,
    pub canonical_transcript_json_bytes: u64,
    pub provider_cache_json_bytes: u64,
    pub provider_messages_json_bytes: u64,
    pub provider_view_json_bytes: u64,
    pub transient_provider_materialization_json_bytes: u64,
    pub display_messages_estimate_bytes: u64,
    pub display_content_bytes: u64,
    pub display_tool_metadata_json_bytes: u64,
    pub display_large_tool_output_bytes: u64,
    pub side_panel_estimate_bytes: u64,
    pub side_panel_content_bytes: u64,
    pub remote_side_pane_images_bytes: u64,
    pub input_text_bytes: u64,
    pub streaming_text_bytes: u64,
    pub thinking_buffer_bytes: u64,
    pub stream_buffered_text_bytes: u64,
    pub streaming_tool_calls_json_bytes: u64,
    pub pasted_contents_bytes: u64,
    pub pending_images_bytes: u64,
    pub remote_state_bytes: u64,
    pub mcp_estimate_bytes: u64,
    pub markdown_cache_estimate_bytes: u64,
    pub ui_render_total_estimate_bytes: u64,
    pub ui_body_cache_estimate_bytes: u64,
    pub ui_full_prep_cache_estimate_bytes: u64,
    pub ui_visible_copy_targets_estimate_bytes: u64,
    pub side_panel_render_total_estimate_bytes: u64,
    pub side_panel_pinned_cache_estimate_bytes: u64,
    pub side_panel_markdown_cache_estimate_bytes: u64,
    pub side_panel_render_cache_estimate_bytes: u64,
    pub mermaid_working_set_estimate_bytes: u64,
    pub mermaid_cache_metadata_estimate_bytes: u64,
    pub visual_debug_frame_estimate_bytes: u64,
    pub total_attributed_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeMemoryLogTrigger {
    pub category: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct RuntimeMemoryLogSampling {
    pub forced: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threshold_reasons: Vec<String>,
    pub pending_event_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_categories: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ServerRuntimeMemoryProcessDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocator_active_minus_allocated_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocator_resident_minus_active_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocator_retained_bytes: Option<u64>,
    /// Allocator retention capped to what can actually be resident: freed
    /// heap the allocator still holds, bounded by anonymous PSS minus live
    /// allocations. This is the "freed-but-held" share of process memory
    /// that attribution estimators can never see.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allocator_retained_resident_estimate_bytes: Option<u64>,
    /// Main thread stack plus a fixed per-thread resident estimate for
    /// auxiliary thread stacks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_stack_estimate_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rss_minus_allocator_resident_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_minus_allocator_allocated_bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pss_anon_minus_allocator_allocated_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemoryServer {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub git_hash: String,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemoryClients {
    pub connected_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemoryBackground {
    pub task_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemoryEmbeddings {
    pub model_available: bool,
    #[serde(flatten)]
    pub stats: EmbedderStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct EmbedderStats {
    pub loaded: bool,
    pub model_artifact_bytes: u64,
    pub tokenizer_artifact_bytes: u64,
    pub total_artifact_bytes: u64,
    pub load_count: u64,
    pub unload_count: u64,
    pub embed_calls: u64,
    pub embed_failures: u64,
    pub total_embed_ms: u64,
    pub avg_embed_ms: Option<f64>,
    pub idle_secs: Option<u64>,
    pub loaded_secs: Option<u64>,
    pub cache_hits: u64,
    pub cache_size: usize,
    pub cache_bytes_estimate: u64,
    pub embedding_dim: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ServerRuntimeMemorySessions {
    pub live_count: usize,
    pub sampled_count: usize,
    pub contended_count: usize,
    pub memory_enabled_session_count: usize,
    pub total_message_count: u64,
    pub total_provider_cache_message_count: u64,
    pub total_json_bytes: u64,
    pub total_payload_text_bytes: u64,
    pub total_provider_cache_json_bytes: u64,
    pub total_tool_result_bytes: u64,
    pub total_provider_cache_tool_result_bytes: u64,
    pub total_large_blob_bytes: u64,
    pub total_provider_cache_large_blob_bytes: u64,
    pub top_by_json_bytes: Vec<ServerRuntimeMemoryTopSession>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServerRuntimeMemoryTopSession {
    pub session_id: String,
    pub provider: String,
    pub model: String,
    pub memory_enabled: bool,
    pub message_count: u64,
    pub provider_cache_message_count: u64,
    pub json_bytes: u64,
    pub payload_text_bytes: u64,
    pub provider_cache_json_bytes: u64,
    pub tool_result_bytes: u64,
    pub provider_cache_tool_result_bytes: u64,
    pub large_blob_bytes: u64,
    pub provider_cache_large_blob_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct RuntimeMemoryLogConfig {
    pub process_interval: Duration,
    pub attribution_interval: Duration,
    pub attribution_min_spacing: Duration,
    pub event_process_min_spacing: Duration,
    pub pss_delta_threshold_bytes: u64,
    pub attribution_json_delta_threshold_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct RuntimeMemoryLogEvent {
    pub category: String,
    pub reason: String,
    pub session_id: Option<String>,
    pub detail: Option<String>,
    pub force_attribution: bool,
}

impl RuntimeMemoryLogEvent {
    pub fn new(category: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            category: category.into(),
            reason: reason.into(),
            session_id: None,
            detail: None,
            force_attribution: false,
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = Some(session_id.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn force_attribution(mut self) -> Self {
        self.force_attribution = true;
        self
    }
}

pub fn install_event_sink(sender: mpsc::UnboundedSender<RuntimeMemoryLogEvent>) {
    if let Ok(mut guard) = event_sink().lock() {
        *guard = Some(sender);
    }
}

pub fn emit_event(event: RuntimeMemoryLogEvent) {
    if let Ok(guard) = event_sink().lock()
        && let Some(sender) = guard.as_ref()
    {
        let _ = sender.send(event);
    }
}

pub fn build_process_diagnostics(
    process: &crate::process_memory::ProcessMemorySnapshot,
) -> ServerRuntimeMemoryProcessDiagnostics {
    let allocator_stats = process.allocator.stats.as_ref();
    let rss_bytes = process.rss_bytes;
    let pss_bytes = process.os.as_ref().and_then(|os| os.pss_bytes);
    let allocated_bytes = allocator_stats.and_then(|stats| stats.allocated_bytes);
    let active_bytes = allocator_stats.and_then(|stats| stats.active_bytes);
    let resident_bytes = allocator_stats.and_then(|stats| stats.resident_bytes);
    let retained_bytes = allocator_stats.and_then(|stats| stats.retained_bytes);
    let pss_anon_bytes = process
        .os
        .as_ref()
        .and_then(|os| os.pss_anon_bytes.or(os.rss_anon_bytes));

    ServerRuntimeMemoryProcessDiagnostics {
        allocator_active_minus_allocated_bytes: delta_i64(active_bytes, allocated_bytes),
        allocator_resident_minus_active_bytes: delta_i64(resident_bytes, active_bytes),
        allocator_retained_bytes: retained_bytes,
        allocator_retained_resident_estimate_bytes: allocator_retained_resident_estimate(
            retained_bytes,
            allocated_bytes,
            pss_anon_bytes,
        ),
        thread_stack_estimate_bytes: thread_stack_estimate(
            process.thread_count,
            process.main_stack_bytes,
        ),
        rss_minus_allocator_resident_bytes: delta_i64(rss_bytes, resident_bytes),
        pss_minus_allocator_allocated_bytes: delta_i64(pss_bytes, allocated_bytes),
        pss_anon_minus_allocator_allocated_bytes: delta_i64(pss_anon_bytes, allocated_bytes),
    }
}

/// Estimate the resident share of allocator retention (freed-but-held heap).
///
/// mallinfo2's `fordblks` (retained) counts free chunks whether or not their
/// pages are resident, so cap it by anonymous PSS minus live allocations,
/// which is the most anon memory that could be freed-but-held.
pub fn allocator_retained_resident_estimate(
    retained_bytes: Option<u64>,
    allocated_bytes: Option<u64>,
    pss_anon_bytes: Option<u64>,
) -> Option<u64> {
    let retained = retained_bytes?;
    match (pss_anon_bytes, allocated_bytes) {
        (Some(pss_anon), Some(allocated)) => Some(retained.min(pss_anon.saturating_sub(allocated))),
        _ => Some(retained),
    }
}

/// Resident bytes assumed per auxiliary thread stack. Aux stacks reserve
/// megabytes of virtual space but typically touch only a few pages (~0.6MB
/// resident across 9 threads was measured on a live client).
const AUX_THREAD_STACK_RESIDENT_ESTIMATE_BYTES: u64 = 64 * 1024;

pub fn thread_stack_estimate(
    thread_count: Option<u64>,
    main_stack_bytes: Option<u64>,
) -> Option<u64> {
    let main_stack = main_stack_bytes?;
    let aux_threads = thread_count.unwrap_or(1).saturating_sub(1);
    Some(main_stack.saturating_add(aux_threads * AUX_THREAD_STACK_RESIDENT_ESTIMATE_BYTES))
}

fn event_sink() -> &'static Mutex<Option<mpsc::UnboundedSender<RuntimeMemoryLogEvent>>> {
    EVENT_SINK.get_or_init(|| Mutex::new(None))
}

fn delta_i64(left: Option<u64>, right: Option<u64>) -> Option<i64> {
    let left = left? as i128;
    let right = right? as i128;
    let delta = left - right;
    Some(delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
}

#[cfg(test)]
#[path = "runtime_memory_log_tests.rs"]
mod runtime_memory_log_tests;
