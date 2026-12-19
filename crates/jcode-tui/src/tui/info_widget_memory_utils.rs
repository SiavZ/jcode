// Purpose: Summarize memory states and turn trace events into icons, text and colors.
// Invariants: Filter transient embedding and sidecar updates before choosing a trace. Suppress empty event text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/info_widget_text.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_memory_utils.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// └── crates/jcode-tui/src/tui/info_widget_overview.rs
use super::text::clip;
use super::{MemoryActivity, MemoryEvent, MemoryEventKind, MemoryState};
use crate::tui::color_support::rgb;
use ratatui::style::Color;

pub(super) fn memory_active_summary(state: &MemoryState) -> Option<String> {
    match state {
        MemoryState::Idle => None,
        MemoryState::Embedding => Some("searching".to_string()),
        MemoryState::SidecarChecking { count } => Some(format!("Jev {count}")),
        MemoryState::FoundRelevant { count } => Some(format!("ready {count}")),
        MemoryState::Extracting { reason } => Some(if reason.trim().is_empty() {
            "extracting".to_string()
        } else {
            format!("extract {}", reason)
        }),
        MemoryState::Maintaining { phase } => Some(if phase.trim().is_empty() {
            "maintaining".to_string()
        } else {
            format!("maintain {}", phase)
        }),
        MemoryState::ToolAction { action, detail } => Some(if detail.trim().is_empty() {
            action.clone()
        } else {
            format!("{} {}", action, detail)
        }),
    }
}

pub(crate) fn is_traceworthy_memory_event(event: &MemoryEvent) -> bool {
    !matches!(
        event.kind,
        MemoryEventKind::EmbeddingStarted
            | MemoryEventKind::SidecarStarted
            | MemoryEventKind::SidecarNotRelevant
            | MemoryEventKind::SidecarComplete { .. }
    )
}

pub(super) fn memory_last_trace_summary(activity: &MemoryActivity) -> Option<String> {
    let event = activity
        .recent_events
        .iter()
        .find(|event| is_traceworthy_memory_event(event))?;
    let (_, text, _) = format_event_for_expanded(event, 120);
    if text.is_empty() { None } else { Some(text) }
}

pub(super) fn memory_state_detail(state: &MemoryState) -> Option<String> {
    match state {
        MemoryState::Idle => None,
        MemoryState::Embedding => Some("embedding search".to_string()),
        MemoryState::SidecarChecking { count } => {
            Some(format!("Jev relevance: {} candidate(s)", count))
        }
        MemoryState::FoundRelevant { count } => Some(format!("found {} relevant", count)),
        MemoryState::Extracting { reason } => Some(if reason.trim().is_empty() {
            "extracting".to_string()
        } else {
            format!("extracting {}", reason)
        }),
        MemoryState::Maintaining { phase } => Some(if phase.trim().is_empty() {
            "maintaining graph".to_string()
        } else {
            format!("maintaining {}", phase)
        }),
        MemoryState::ToolAction { action, detail } => Some(if detail.trim().is_empty() {
            action.clone()
        } else {
            format!("{} {}", action, detail)
        }),
    }
}

pub(super) fn format_event_for_expanded(
    event: &MemoryEvent,
    max_width: usize,
) -> (&'static str, String, Color) {
    match &event.kind {
        MemoryEventKind::EmbeddingComplete { latency_ms, hits } => (
            "→",
            clip(&format!("{} hits ({}ms)", hits, latency_ms), max_width),
            rgb(140, 180, 255),
        ),
        MemoryEventKind::SidecarRelevant { memory_preview } => {
            ("✓", clip(memory_preview, max_width), rgb(100, 200, 100))
        }
        MemoryEventKind::MemorySurfaced { memory_preview } => {
            ("★", clip(memory_preview, max_width), rgb(255, 220, 100))
        }
        MemoryEventKind::MemoryInjected {
            count,
            prompt_chars,
            items,
            ..
        } => {
            let plural = if *count == 1 { "memory" } else { "memories" };
            let detail = items
                .first()
                .map(|item| format!(" [{}]", item.section))
                .unwrap_or_default();
            (
                "↳",
                clip(
                    &format!("{} {} ({}c){}", count, plural, prompt_chars, detail),
                    max_width,
                ),
                rgb(140, 210, 255),
            )
        }
        MemoryEventKind::MaintenanceComplete { latency_ms } => (
            "🌿",
            clip(&format!("maintained ({}ms)", latency_ms), max_width),
            rgb(120, 220, 180),
        ),
        MemoryEventKind::ExtractionStarted { reason } => (
            "🧠",
            clip(&format!("extracting: {}", reason), max_width),
            rgb(200, 150, 255),
        ),
        MemoryEventKind::ExtractionComplete { count } => (
            "✓",
            clip(&format!("saved {} memories", count), max_width),
            rgb(100, 200, 100),
        ),
        MemoryEventKind::Error { message } => ("!", clip(message, max_width), rgb(255, 100, 100)),
        MemoryEventKind::ToolRemembered {
            content, category, ..
        } => (
            "💾",
            clip(&format!("[{}] {}", category, content), max_width),
            rgb(100, 200, 100),
        ),
        MemoryEventKind::ToolRecalled { query, count } => (
            "🔍",
            clip(&format!("{} found for '{}'", count, query), max_width),
            rgb(140, 180, 255),
        ),
        MemoryEventKind::ToolForgot { id } => {
            ("🗑\u{fe0f}", clip(id, max_width), rgb(255, 170, 100))
        }
        MemoryEventKind::ToolTagged { id, tags } => (
            "🏷\u{fe0f}",
            clip(&format!("{} +{}", id, tags), max_width),
            rgb(140, 200, 255),
        ),
        MemoryEventKind::ToolLinked { from, to } => (
            "🔗",
            clip(&format!("{} → {}", from, to), max_width),
            rgb(200, 180, 255),
        ),
        MemoryEventKind::ToolListed { count } => {
            ("📋", format!("{} memories", count), rgb(140, 140, 150))
        }
        _ => ("·", String::new(), rgb(100, 100, 110)),
    }
}
