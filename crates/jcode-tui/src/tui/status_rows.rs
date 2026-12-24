// Purpose: Model background rows, context freshness and cache lifetime and format compact status hints.
// Invariants: Treat estimated retention as uncertain and only show scheduled task text when a wake time exists.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/catalog_activity.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_snapshot_policy.rs
// ├── crates/jcode-tui/src/tui/cache_diagnostics.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_background_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/tests.rs
// ├── crates/jcode-tui/src/tui/ui_debug_capture.rs
// ├── crates/jcode-tui/src/tui/ui_header/persistent.rs
// ├── crates/jcode-tui/src/tui/ui_input/notification_spans.rs
// ├── crates/jcode-tui/src/tui/ui_tests/agent_footer.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/deep_idle_redraw.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/notification_row.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
use super::*;

#[derive(Clone)]
pub struct ContextSnapshot {
    pub info: Option<crate::prompt::ContextInfo>,
    pub revision: u64,
    pub fresh: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundTaskRowStatus {
    Running,
    Completed,
    Failed,
}

/// Compact presentation state for one retained background task.
#[derive(Clone, Debug, PartialEq)]
pub struct BackgroundTaskRow {
    pub task_id: String,
    pub label: String,
    pub percent: Option<f32>,
    pub status: BackgroundTaskRowStatus,
    /// When a successful task stopped being actionable, retained until session closure.
    pub completed_at: Option<std::time::Instant>,
}

pub(crate) fn scheduled_notification_text(
    info: Option<&info_widget::AmbientWidgetData>,
) -> Option<String> {
    let info = info?;
    if info.reminder_count == 0 {
        return None;
    }
    let next = info.next_reminder_wake.as_deref()?;
    let suffix = if info.reminder_count > 1 {
        format!(" · {} queued", info.reminder_count)
    } else {
        String::new()
    };
    Some(format!("⏰ next scheduled task {}{}", next, suffix))
}

pub(crate) fn connection_type_icon(connection_type: Option<&str>) -> Option<&'static str> {
    let normalized = connection_type?.trim().to_ascii_lowercase();
    if normalized.contains("websocket") || normalized == "ws" || normalized == "wss" {
        // 🔌 is a single emoji-default codepoint. The previous 🕸️ (U+1F578 +
        // VS16) is text-default and rendered as a monochrome outline/tofu in
        // macOS window titles (Ghostty/Terminal ignore the VS16 selector there).
        Some("🔌")
    } else if normalized.contains("http") {
        Some("🌐")
    } else {
        None
    }
}

/// Cache TTL information for the current provider
#[derive(Debug, Clone)]
pub struct CacheTtlInfo {
    /// Provider retention varies, so this countdown cannot establish a hit or expiry.
    pub is_estimate: bool,
    /// Seconds until the retention window ends (estimated for some providers)
    pub remaining_secs: u64,
    /// Total TTL for this provider in seconds
    pub ttl_secs: u64,
    /// Whether the retention window elapsed, not proof of eviction for estimates
    pub is_cold: bool,
    /// How long ago the retention window ended, in seconds (0 before it ends)
    pub cold_for_secs: u64,
    /// Estimated cached tokens (from last response's input tokens)
    pub cached_tokens: Option<u64>,
}

/// Compact human age like `30s`, `5m`, `1h 1m`, `2d 3h` for "went cold N ago"
/// annotations. Keeps at most two units so it stays glanceable.
pub(crate) fn format_compact_age(secs: u64) -> String {
    if secs < 60 {
        return format!("{}s", secs);
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{}m", mins);
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    if hours < 24 {
        return if rem_mins == 0 {
            format!("{}h", hours)
        } else {
            format!("{}h {}m", hours, rem_mins)
        };
    }
    let days = hours / 24;
    let rem_hours = hours % 24;
    if rem_hours == 0 {
        format!("{}d", days)
    } else {
        format!("{}d {}h", days, rem_hours)
    }
}

impl CacheTtlInfo {
    /// How long before expiry the `⏳ cache ...` countdown should appear.
    ///
    /// A fixed 60s window is fine for a 5-minute TTL but far too easy to miss
    /// on a 1-hour (or 24-hour) TTL where stepping away is exactly the failure
    /// mode. Scale with the TTL (10%) but keep it within 60s..10min so short
    /// TTLs keep their old behavior and long TTLs don't nag for hours.
    pub fn warn_window_secs(&self) -> u64 {
        (self.ttl_secs / 10).clamp(60, 600)
    }

    /// Whether the cache is warm but close enough to expiry that the
    /// countdown should be shown (and idle redraws kept alive).
    pub fn expiring_soon(&self) -> bool {
        !self.is_estimate && !self.is_cold && self.remaining_secs <= self.warn_window_secs()
    }

    /// Only known TTLs may drive proactive expiry UI. An estimate or minimum
    /// lifetime says nothing about when the provider will actually evict cache.
    pub fn expiry_notification_active(&self) -> bool {
        !self.is_estimate && (self.is_cold || self.expiring_soon())
    }
}

/// Prompt cache TTL helpers now live in `crate::provider` (provider
/// cache-retention policy); re-exported here for existing tui call sites.
pub use crate::provider::{cache_ttl_for_provider, cache_ttl_for_provider_model};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KvCacheProblemKind {
    /// The provider explicitly reported new cache creation on a turn where we expected
    /// an already-warm cache to be read instead.
    UnexpectedCacheCreation,
    /// The provider explicitly reported zero cached input tokens on a turn where this
    /// provider family should report cached tokens for a warm, cacheable conversation.
    ExpectedCacheReadMissing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KvCacheProblem {
    pub kind: KvCacheProblemKind,
    pub affected_tokens: Option<u64>,
}

impl KvCacheProblem {
    pub(crate) fn log_reason(self) -> &'static str {
        match self.kind {
            KvCacheProblemKind::UnexpectedCacheCreation => "unexpected_cache_creation",
            KvCacheProblemKind::ExpectedCacheReadMissing => "expected_cache_read_missing",
        }
    }
}
