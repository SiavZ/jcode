// Purpose: Expose resume targets, rendered history, stored messages, usage snapshots and session status to session clients.
// Invariants: Preserve optional fields for older records and keep display provenance separate from the conversation role.
// Outbound module/file tree:
// crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-message-types/src/shared_content.rs
// ├── crates/jcode-session-types/src/prelowercased_tokenization_tests.rs
// ├── crates/jcode-session-types/src/rewind.rs
// ├── crates/jcode-session-types/src/search.rs
// ├── crates/jcode-session-types/src/search_results.rs
// ├── crates/jcode-session-types/src/session_search_tests.rs
// ├── crates/jcode-session-types/src/title.rs
// ├── crates/jcode-session-types/src/transcript.rs
// ├── crates/jcode-session-types/src/transcription.rs
// ├── crates/jcode-session-types/src/usage.rs
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-session-types/src/lib.rs
// ├── ./crates/jcode-app-core/examples/{search_projection_probe.rs, tool_projection_probe.rs}
// ├── ./crates/jcode-app-core/src/agent/{conversation_reset.rs, tools.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{checkpoint_input.rs, rewind.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/rewind/{recovery.rs} ./crates/jcode-app-core/src/server/comm_await/{status.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{await_explicit_stop.rs}
// ├── ./crates/jcode-app-core/src/server/{comm_report_durability_tests.rs, comm_session.rs, swarm_cascade_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{swarm_completion_tests.rs, swarm_turn_cancel.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session/{spawn.rs}
// ├── ./crates/jcode-app-core/src/server/swarm_completion_tests/{publication.rs, quiet.rs, resume.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{external.rs, local.rs, results.rs, searchable_text.rs}
// ├── ./crates/jcode-app-core/src/tool/session_search/{searchable_text_fixtures.rs, searchable_text_legacy.rs}
// ├── ./crates/jcode-base/src/{file_history.rs, file_history_assistant_tests.rs, file_history_conversation.rs}
// ├── ./crates/jcode-base/src/{file_history_listing_tests.rs, file_history_tests.rs, import.rs, import_tests.rs}
// ├── ./crates/jcode-base/src/{mobile_sync_backoff_tests.rs, mobile_sync_tests.rs, mobile_sync_tests_additional_tests.rs}
// ├── ./crates/jcode-base/src/{session.rs, session_telemetry.rs} ./crates/jcode-base/src/file_history/{rewind.rs}
// ├── ./crates/jcode-base/src/file_history/{transactions.rs} ./crates/jcode-base/src/file_history_tests/{recovery.rs}
// ├── ./crates/jcode-base/src/file_history_tests/{transcript.rs} ./crates/jcode-base/src/import/{claude.rs, claude_tests.rs}
// ├── ./crates/jcode-base/src/import/{sqlite_resume_tests.rs, takeover_tests.rs, transcript_tests.rs}
// ├── ./crates/jcode-base/src/message/{images.rs, tests.rs} ./crates/jcode-base/src/session/{journal.rs, memory_profile.rs}
// ├── ./crates/jcode-base/src/session/{message_helpers.rs, messages.rs, parallel_messages.rs, record.rs}
// ├── ./crates/jcode-base/src/session/{remote_startup_snapshot.rs, render.rs, stored_message_metadata.rs}
// ├── ./crates/jcode-base/src/session/{stored_message_metadata_tests.rs}
// ├── ./crates/jcode-base/src/session/render/{final_text_original.rs, history.rs, image_context_original.rs}
// ├── ./crates/jcode-base/src/session/render/{response_stats.rs, tools.rs}
// ├── ./crates/jcode-harness-api-server/src/translate/{recent_index.rs} ./crates/jcode-harness-api/src/{events.rs, lib.rs}
// ├── ./crates/jcode-harness-api/src/{requests.rs} ./crates/jcode-harness-api/src/harness_api_tests/{schema_snapshot.rs}
// ├── ./crates/jcode-harness-api/src/harness_api_tests/{session_frames.rs} ./crates/jcode-protocol/src/{history.rs, lib.rs}
// ├── ./crates/jcode-protocol/src/protocol_tests/{rewind_and_stream.rs}
// ├── ./crates/jcode-protocol/src/wire/events/{session_events.rs, stream_events.rs}
// ├── ./crates/jcode-protocol/src/wire/{session_requests.rs} ./crates/jcode-session-types/tests/{search_traversals.rs}
// ├── ./crates/jcode-tui-messages/src/message/{rendered.rs, tests.rs} ./crates/jcode-tui-session-picker/src/{lib.rs}
// ├── ./crates/jcode-tui/src/tui/app/{conversation_state.rs, helpers_tests.rs, jarvis_listen.rs, local.rs}
// ├── ./crates/jcode-tui/src/tui/app/{queued_picker_submission_tests.rs, state_ui_display_stats.rs, state_ui_messages.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_compacted_history.rs, state_ui_reminder_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_history.rs, tui_lifecycle_initial_state.rs, tui_lifecycle_runtime.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_dev.rs, tui_state.rs, tui_state_presentation.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_system_reminder.rs} ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/helpers/{launch.rs} ./crates/jcode-tui/src/tui/app/local/{background.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{history_dedup_tests.rs, history_fingerprint.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{resume_selection_intent.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/serverless_local_resume/{rejections.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker.rs, session_picker_presence.rs, session_picker_scope_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_search_tests.rs, session_picker_selection_intent_tests.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker_tests.rs, session_picker_tests_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{access.rs, benchmark_io.rs, canvas.rs, list.rs, list_layout_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{loading.rs, loading_opencode.rs, loading_scope_tests.rs, loading_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{loading_tests_additional_tests.rs, memory.rs, performance_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_chrome_tests.rs, preview_composer_tests.rs, preview_load.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_refresh_tests.rs, preview_telemetry_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{queued_submission_tests.rs, relevance_tests.rs, render.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{search_speed_tests.rs, selection.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{transcript_search_tests.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{claude_codex.rs, cursor.rs, inventory.rs, messages.rs, native.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/{opencode_db.rs, pi_sessions.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/tests/{benchmarks.rs, disk_cache.rs, external.rs, native.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/loading/tests/{opencode.rs, search.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/transcript_search/{entry.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{actions.rs, benchmarks.rs, highlights.rs, identity_search.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{inventory.rs, live_presence.rs, loading_and_benchmarks.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{onboarding.rs, ranking.rs, refresh_keys.rs, resume_canvas.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{scrolling.rs, search_keys.rs, search_refresh.rs, visibility.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image/{anchored_items.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image_tests/{anchors.rs} ./crates/jcode-tui/src/tui/ui_tests/basic/{body_cache.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{image_regions.rs} ./crates/jcode-tui/src/tui/ui_tests/{mod.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/{preview_redraw_schedule.rs, resume_parity.rs, test_state.rs}
#![cfg_attr(not(test), deny(unsafe_code))]
use chrono::{DateTime, Utc};
use jcode_message_types::{ContentBlock, Message, Role, SharedContent, ToolCall};
use serde::{Deserialize, Serialize};

mod search;
mod search_results;
pub use search::*;
pub use search_results::*;

mod rewind;
pub use rewind::{RewindCheckpoint, RewindMode, RewindResult, RewindTargetKind};
mod title;
pub mod transcript;
mod transcription;
mod usage;
pub use title::prompt_title;
pub use transcription::{
    TRANSCRIPTION_CLOSE, TRANSCRIPTION_OPEN, strip_transcription, wrap_transcription,
};
pub use usage::StoredTokenUsage;

/// Identifies a session to resume, across the agent backends jcode can import
/// from. This is pure data (only ids/paths) with no UI dependency; it lives in
/// `jcode-session-types` so the foundation/import layer can match on it without
/// depending on any `jcode-tui-*` crate. The session-picker UI re-exports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResumeTarget {
    JcodeSession {
        session_id: String,
    },
    ClaudeCodeSession {
        session_id: String,
        session_path: String,
    },
    CodexSession {
        session_id: String,
        session_path: String,
    },
    PiSession {
        session_path: String,
    },
    OpenCodeSession {
        session_id: String,
        session_path: String,
    },
    CursorSession {
        session_id: String,
        session_path: String,
    },
}

impl ResumeTarget {
    pub fn stable_id(&self) -> &str {
        match self {
            Self::JcodeSession { session_id } => session_id,
            Self::ClaudeCodeSession { session_id, .. } => session_id,
            Self::CodexSession { session_id, .. } => session_id,
            Self::PiSession { session_path } => session_path,
            Self::OpenCodeSession { session_id, .. } => session_id,
            Self::CursorSession { session_id, .. } => session_id,
        }
    }
}

/// Durable usage for one user turn, summed across its assistant/tool rounds.
/// Input is the raw provider-reported count, not normalized across providers.
/// Cache reads may be included in input (OpenAI) or separate (Anthropic).
/// Missing telemetry is unknown, not zero. Counts are absent if any assistant
/// round lacks that metric. This is not a session total or a bill.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ResponseStats {
    /// Whole-turn wall-clock seconds, including tools. Currently not persisted,
    /// so restored history leaves this absent. Never inferred from tool timings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Sum of request-local full prompts, already including cache reads and writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Sum of recorded API-equivalent estimates in billionths of a US dollar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metered_cost_nanos: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderedMessage {
    /// Execution duration for a completed tool row, when recorded by the runner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_duration_ms: Option<u64>,
    /// Present only on the final visible assistant row of a completed stored
    /// user turn. Tool-only intermediate rounds contribute to these totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_stats: Option<ResponseStats>,
    pub role: String,
    pub content: String,
    pub tool_calls: Vec<String>,
    pub tool_data: Option<ToolCall>,
    /// Index of the stored session message this rendered message came from.
    /// `None` for synthetic UI-only messages (e.g. the compacted-history
    /// notice). Used to map user-facing rewind targets back to the stored
    /// transcript (issue #432).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stored_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedCompactedHistoryInfo {
    /// Number of compacted historical messages that can render visibly in the UI.
    /// Hidden internal reminders are excluded from this count.
    pub total_messages: usize,
    /// Number of renderable compacted historical messages included in this payload.
    pub visible_messages: usize,
    /// Number of older renderable compacted historical messages still hidden.
    pub remaining_messages: usize,
    /// Number of user prompts (turns) that are hidden before the first rendered
    /// message. Used to keep prompt numbering correct when older history is
    /// truncated (e.g. the first visible prompt is really the 5th, not the 1st).
    #[serde(default)]
    pub hidden_user_prompts: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenderedImageSource {
    UserInput,
    ToolResult { tool_name: String },
    Other { role: String },
}

/// Where an image belongs in the transcript flow. Used by UIs to render the
/// image inline at the message that produced it instead of appending it at the
/// bottom of the transcript.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenderedImageAnchor {
    /// The image came from the tool result for this tool call id.
    ToolCall { id: String },
    /// The image was attached to the nth (0-based) user prompt in the rendered
    /// transcript.
    UserPrompt { ordinal: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenderedImage {
    pub media_type: String,
    pub data: String,
    pub label: Option<String>,
    pub source: RenderedImageSource,
    /// Transcript anchor identifying the message this image belongs to, so the
    /// UI can render it inline at that spot. `None` when the producer cannot
    /// anchor it (e.g. older servers); unanchored images fall back to the
    /// bottom of the transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<RenderedImageAnchor>,
    /// Insert before this zero-based entry in the accompanying History.messages
    /// array (including hidden/system/tool rows). Its length means append.
    /// Set for restored tool images, whose tool-call row may not be exposed by
    /// a client. Absent on live events and older servers. Preserve vector order
    /// for multiple images at the same boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_message_index: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub enum SessionStatus {
    #[default]
    Active,
    Closed,
    Crashed {
        message: Option<String>,
    },
    Reloaded,
    Compacted,
    RateLimited,
    Error {
        message: String,
    },
}

impl SessionStatus {
    pub fn display(&self) -> &'static str {
        match self {
            SessionStatus::Active => "active",
            SessionStatus::Closed => "closed",
            SessionStatus::Crashed { .. } => "crashed",
            SessionStatus::Reloaded => "reloaded",
            SessionStatus::Compacted => "compacted",
            SessionStatus::RateLimited => "rate limited",
            SessionStatus::Error { .. } => "error",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            SessionStatus::Active => "▶",
            SessionStatus::Closed => "✓",
            SessionStatus::Crashed { .. } => "💥",
            SessionStatus::Reloaded => "🔄",
            SessionStatus::Compacted => "📦",
            SessionStatus::RateLimited => "⏳",
            SessionStatus::Error { .. } => "❌",
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            SessionStatus::Crashed { message } => message.as_deref(),
            SessionStatus::Error { message } => Some(message.as_str()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum SessionImproveMode {
    #[serde(rename = "improve_run", alias = "run")]
    ImproveRun,
    #[serde(rename = "improve_plan", alias = "plan")]
    ImprovePlan,
    #[serde(rename = "refactor_run")]
    RefactorRun,
    #[serde(rename = "refactor_plan")]
    RefactorPlan,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GitState {
    pub root: String,
    pub head: Option<String>,
    pub branch: Option<String>,
    pub dirty: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvSnapshot {
    pub captured_at: chrono::DateTime<chrono::Utc>,
    pub reason: String,
    pub session_id: String,
    pub working_dir: Option<String>,
    pub provider: String,
    pub model: String,
    pub jcode_version: String,
    pub jcode_git_hash: Option<String>,
    pub jcode_git_dirty: Option<bool>,
    pub os: String,
    pub arch: String,
    pub pid: u32,
    pub is_selfdev: bool,
    pub is_debug: bool,
    pub is_canary: bool,
    pub testing_build: Option<String>,
    pub working_git: Option<GitState>,
}

/// A memory injection event, stored for replay visualization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMemoryInjection {
    /// Human-readable summary (e.g., "🧠 auto-recalled 3 memories")
    pub summary: String,
    /// The recalled memory content that was injected
    pub content: String,
    /// Number of memories recalled
    pub count: u32,
    /// Stable memory IDs included in this injection, used to avoid re-injecting
    /// the same memories after session resume/reload.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_ids: Vec<String>,
    /// Age of memories in milliseconds
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
    /// Message index this injection occurred before (for replay timing)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_message: Option<usize>,
    /// Timestamp when injection occurred
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: String,
    pub role: Role,
    pub content: SharedContent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_role: Option<StoredDisplayRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_usage: Option<StoredTokenUsage>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredDisplayRole {
    JarvisUser,
    System,
    BackgroundTask,
    FileActivity,
}

impl StoredMessage {
    /// Explicit notification roles exclude a message from user-turn accounting.
    /// Jarvis provenance affects presentation only, never the conversation role.
    pub fn has_context_display_role(&self) -> bool {
        matches!(
            self.display_role,
            Some(
                StoredDisplayRole::System
                    | StoredDisplayRole::BackgroundTask
                    | StoredDisplayRole::FileActivity
            )
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredCompactionState {
    pub summary_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Shared with manager summaries and copy-on-write session snapshots.
    pub openai_encrypted_content: Option<std::sync::Arc<str>>,
    pub covers_up_to_turn: usize,
    pub original_turn_count: usize,
    pub compacted_count: usize,
}

impl StoredMessage {
    pub fn to_message(&self) -> Message {
        Message {
            role: self.role.clone(),
            content: self.content.clone(),
            timestamp: self.timestamp,
            tool_duration_ms: self.tool_duration_ms,
        }
    }

    /// Get a text preview of the message content
    pub fn content_preview(&self) -> String {
        for block in &self.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    // Return first non-empty text block
                    let text = text.trim();
                    if !text.is_empty() {
                        return text.replace('\n', " ");
                    }
                }
                ContentBlock::ToolUse { name, .. } => {
                    return format!("[tool: {}]", name);
                }
                ContentBlock::ToolResult { content, .. } => {
                    let preview = content.trim().replace('\n', " ");
                    if !preview.is_empty() {
                        return format!("[result: {}]", preview);
                    }
                }
                _ => {}
            }
        }
        "(empty)".to_string()
    }
}

#[cfg(test)]
mod prelowercased_tokenization_tests;

#[cfg(test)]
mod session_search_tests;

/// Why a turn stopped abnormally. Natural completion has no stop reason.
/// Unknown future reasons remain decodable by older clients.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TurnStopReason {
    Interrupted,
    Failure,
    /// A caught runtime panic, not an inference from a lost connection.
    Crash,
    ProviderGuardrail,
    LimitReached,
    #[serde(other)]
    Unknown,
}
