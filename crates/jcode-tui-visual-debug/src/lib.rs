// Purpose: Manage visual debugging flags, retain recent distinct frames and export text or JSON snapshots.
// Invariants: Skip recording while disabled, retain anomalous frames even when state repeats and evict the oldest frame at capacity.
// Outbound module/file tree:
// crates/jcode-tui-visual-debug/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui-visual-debug/src/normalize.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-visual-debug/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// ├── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions/hidden_todo_updates.rs
// └── crates/jcode-tui/src/tui/visual_debug.rs
//! Visual Debug Infrastructure
//!
//! Captures TUI frame state for autonomous debugging by AI agents.
//! When enabled, writes detailed render information to a debug file
//! that can be read to understand visual bugs without seeing the terminal.
#![deny(unsafe_code)]

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

mod capture;
mod normalize;
pub use capture::*;
pub use normalize::{frames_equal_normalized, normalize_frame};

/// Global flag to enable visual debugging (set via /debug-visual command)
static VISUAL_DEBUG_ENABLED: AtomicBool = AtomicBool::new(false);
/// Global flag to enable overlay drawing
static VISUAL_DEBUG_OVERLAY: AtomicBool = AtomicBool::new(false);

/// Maximum number of frames to keep in the ring buffer
const MAX_FRAMES: usize = 100;

/// Global frame buffer
static FRAME_BUFFER: OnceLock<Mutex<FrameBuffer>> = OnceLock::new();

fn get_frame_buffer() -> &'static Mutex<FrameBuffer> {
    FRAME_BUFFER.get_or_init(|| Mutex::new(FrameBuffer::new()))
}

/// Ring buffer of recent frames
struct FrameBuffer {
    frames: VecDeque<FrameCapture>,
    next_frame_id: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct VisualDebugMemoryProfile {
    pub enabled: bool,
    pub overlay_enabled: bool,
    pub frames_in_buffer: usize,
    pub max_frames: usize,
    pub total_frames_captured: u64,
    pub anomalous_frames_in_buffer: usize,
    pub frame_json_estimate_bytes: usize,
}

impl FrameBuffer {
    fn new() -> Self {
        Self {
            frames: VecDeque::with_capacity(MAX_FRAMES),
            next_frame_id: 0,
        }
    }

    fn push(&mut self, mut frame: FrameCapture) {
        frame.frame_id = self.next_frame_id;
        self.next_frame_id += 1;

        if self.frames.len() >= MAX_FRAMES {
            self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    fn recent(&self, count: usize) -> Vec<&FrameCapture> {
        self.frames.iter().rev().take(count).collect()
    }

    fn frames_with_anomalies(&self) -> Vec<&FrameCapture> {
        self.frames
            .iter()
            .filter(|f| !f.anomalies.is_empty())
            .collect()
    }
}

/// Enable visual debugging
pub fn enable() {
    VISUAL_DEBUG_ENABLED.store(true, Ordering::SeqCst);
    jcode_logging::info("Visual debugging enabled");
}

/// Disable visual debugging
pub fn disable() {
    VISUAL_DEBUG_ENABLED.store(false, Ordering::SeqCst);
}

/// Enable or disable overlay drawing
pub fn set_overlay(enabled: bool) {
    VISUAL_DEBUG_OVERLAY.store(enabled, Ordering::SeqCst);
}

/// Check if overlay drawing is enabled
pub fn overlay_enabled() -> bool {
    VISUAL_DEBUG_OVERLAY.load(Ordering::SeqCst)
}

/// Check if visual debugging is enabled
pub fn is_enabled() -> bool {
    VISUAL_DEBUG_ENABLED.load(Ordering::SeqCst)
}

/// Record a frame capture (skips if identical to previous frame)
pub fn record_frame(frame: FrameCapture) {
    if !is_enabled() {
        return;
    }

    let mut buffer = get_frame_buffer()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Skip duplicate frames - only capture when something changes
    // Always capture frames with anomalies
    if let Some(last) = buffer.frames.back() {
        let dominated = frame.state == last.state
            && frame.rendered_text == last.rendered_text
            && frame.layout == last.layout
            && frame.info_widgets == last.info_widgets
            && frame.side_panel == last.side_panel
            && frame.anomalies.is_empty();
        if dominated {
            return;
        }
    }

    buffer.push(frame);
}

/// Get the debug output path
fn debug_path() -> PathBuf {
    jcode_env::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("jcode")
        .join("visual-debug.txt")
}

/// Dump recent frames to the debug file
pub fn dump_to_file() -> std::io::Result<PathBuf> {
    let path = debug_path();

    // Ensure parent directory exists
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let buffer = get_frame_buffer()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = File::create(&path)?;

    writeln!(file, "=== JCODE VISUAL DEBUG DUMP ===")?;
    writeln!(file, "Generated: {:?}", std::time::SystemTime::now())?;
    writeln!(file, "Total frames captured: {}", buffer.next_frame_id)?;
    writeln!(file, "Frames in buffer: {}", buffer.frames.len())?;
    writeln!(file)?;

    // First, show frames with anomalies
    let anomaly_frames = buffer.frames_with_anomalies();
    if !anomaly_frames.is_empty() {
        writeln!(
            file,
            "=== FRAMES WITH ANOMALIES ({}) ===",
            anomaly_frames.len()
        )?;
        for frame in anomaly_frames {
            write_frame(&mut file, frame)?;
        }
        writeln!(file)?;
    }

    // Then show recent frames
    writeln!(file, "=== RECENT FRAMES (last 20) ===")?;
    for frame in buffer.recent(20) {
        write_frame(&mut file, frame)?;
    }

    Ok(path)
}

/// Return the most recent frame capture.
pub fn latest_frame() -> Option<FrameCapture> {
    let buffer = get_frame_buffer().lock().ok()?;
    buffer.frames.back().cloned()
}

/// Return the most recent frame as a JSON string.
pub fn latest_frame_json() -> Option<String> {
    let frame = latest_frame()?;
    serde_json::to_string_pretty(&frame).ok()
}

/// Return the most recent frame as a normalized JSON string (for stable diffs).
/// Strips timestamps, UUIDs, session IDs, and other non-deterministic values.
pub fn latest_frame_json_normalized() -> Option<String> {
    let frame = latest_frame()?;
    let normalized = normalize_frame(&frame);
    serde_json::to_string_pretty(&normalized).ok()
}

fn estimate_json_bytes<T: Serialize>(value: &T) -> usize {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .unwrap_or(0)
}

pub fn debug_memory_profile() -> VisualDebugMemoryProfile {
    let Ok(buffer) = get_frame_buffer().lock() else {
        return VisualDebugMemoryProfile {
            enabled: is_enabled(),
            overlay_enabled: overlay_enabled(),
            max_frames: MAX_FRAMES,
            ..VisualDebugMemoryProfile::default()
        };
    };

    VisualDebugMemoryProfile {
        enabled: is_enabled(),
        overlay_enabled: overlay_enabled(),
        frames_in_buffer: buffer.frames.len(),
        max_frames: MAX_FRAMES,
        total_frames_captured: buffer.next_frame_id,
        anomalous_frames_in_buffer: buffer
            .frames
            .iter()
            .filter(|f| !f.anomalies.is_empty())
            .count(),
        frame_json_estimate_bytes: buffer.frames.iter().map(estimate_json_bytes).sum(),
    }
}

fn write_frame(file: &mut File, frame: &FrameCapture) -> std::io::Result<()> {
    writeln!(file, "--- Frame {} ---", frame.frame_id)?;
    writeln!(file, "Time: {:?}", frame.timestamp)?;
    writeln!(
        file,
        "Terminal: {}x{}",
        frame.terminal_size.0, frame.terminal_size.1
    )?;

    // State
    writeln!(file, "State:")?;
    writeln!(file, "  is_processing: {}", frame.state.is_processing)?;
    writeln!(file, "  input_len: {}", frame.state.input_len)?;
    writeln!(file, "  input_preview: {:?}", frame.state.input_preview)?;
    writeln!(file, "  cursor_pos: {}", frame.state.cursor_pos)?;
    writeln!(file, "  scroll_offset: {}", frame.state.scroll_offset)?;
    writeln!(file, "  queued_count: {}", frame.state.queued_count)?;
    writeln!(file, "  message_count: {}", frame.state.message_count)?;
    writeln!(
        file,
        "  streaming_text_len: {}",
        frame.state.streaming_text_len
    )?;
    writeln!(file, "  has_suggestions: {}", frame.state.has_suggestions)?;
    writeln!(file, "  status: {}", frame.state.status)?;

    // Layout
    writeln!(file, "Layout:")?;
    writeln!(file, "  use_packed: {}", frame.layout.use_packed)?;
    writeln!(
        file,
        "  estimated_content_height: {}",
        frame.layout.estimated_content_height
    )?;
    if let Some(r) = frame.layout.messages_area {
        writeln!(
            file,
            "  messages_area: ({}, {}) {}x{}",
            r.x, r.y, r.width, r.height
        )?;
    }
    if let Some(r) = frame.layout.status_area {
        writeln!(
            file,
            "  status_area: ({}, {}) {}x{}",
            r.x, r.y, r.width, r.height
        )?;
    }
    if let Some(r) = frame.layout.queued_area {
        writeln!(
            file,
            "  queued_area: ({}, {}) {}x{}",
            r.x, r.y, r.width, r.height
        )?;
    }
    if let Some(r) = frame.layout.input_area {
        writeln!(
            file,
            "  input_area: ({}, {}) {}x{}",
            r.x, r.y, r.width, r.height
        )?;
    }
    writeln!(
        file,
        "  input_lines: {} raw, {} wrapped",
        frame.layout.input_lines_raw, frame.layout.input_lines_wrapped
    )?;
    if let Some(margins) = &frame.layout.margins {
        writeln!(
            file,
            "  margins: centered={} left_rows={} right_rows={}",
            margins.centered,
            margins.left_widths.len(),
            margins.right_widths.len()
        )?;
    }
    if !frame.layout.widget_placements.is_empty() {
        writeln!(file, "  widget_placements:")?;
        for placement in &frame.layout.widget_placements {
            let r = placement.rect;
            writeln!(
                file,
                "    {} ({}) at ({}, {}) {}x{}",
                placement.kind, placement.side, r.x, r.y, r.width, r.height
            )?;
        }
    }

    // Rendered text
    writeln!(file, "Rendered:")?;
    writeln!(file, "  status_line: {:?}", frame.rendered_text.status_line)?;
    if let Some(hint) = &frame.rendered_text.input_hint {
        writeln!(file, "  input_hint: {:?}", hint)?;
    }
    writeln!(file, "  input_area: {:?}", frame.rendered_text.input_area)?;
    if !frame.rendered_text.queued_messages.is_empty() {
        writeln!(file, "  queued_messages:")?;
        for (i, msg) in frame.rendered_text.queued_messages.iter().enumerate() {
            writeln!(file, "    [{}]: {:?}", i, msg)?;
        }
    }
    if !frame.rendered_text.recent_messages.is_empty() {
        writeln!(file, "  recent_messages:")?;
        for msg in &frame.rendered_text.recent_messages {
            writeln!(
                file,
                "    [{}] ({} chars): {:?}",
                msg.role, msg.content_len, msg.content_preview
            )?;
        }
    }
    if !frame.rendered_text.streaming_text_preview.is_empty() {
        writeln!(
            file,
            "  streaming_text: {:?}",
            frame.rendered_text.streaming_text_preview
        )?;
    }
    if !frame.image_regions.is_empty() {
        writeln!(file, "  image_regions:")?;
        for region in &frame.image_regions {
            writeln!(
                file,
                "    {} @{} (h={})",
                region.hash, region.abs_line_idx, region.height
            )?;
        }
    }

    // Render timing
    if let Some(timing) = &frame.render_timing {
        writeln!(
            file,
            "Timing: prepare={:.2}ms draw={:.2}ms total={:.2}ms messages={:?} widgets={:?}",
            timing.prepare_ms,
            timing.draw_ms,
            timing.total_ms,
            timing.messages_ms,
            timing.widgets_ms
        )?;
    }

    // Info widget summary
    if let Some(info) = &frame.info_widgets {
        writeln!(file, "InfoWidgets:")?;
        writeln!(
            file,
            "  context_chars: {:?}, model: {:?}",
            info.summary.context_total_chars, info.summary.model
        )?;
        writeln!(
            file,
            "  session_count: {:?}, client_count: {:?}, swarm_members: {:?}",
            info.summary.session_count, info.summary.client_count, info.summary.swarm_member_count
        )?;
    }

    if !frame.render_order.is_empty() {
        writeln!(file, "Render order:")?;
        for step in &frame.render_order {
            writeln!(file, "  - {}", step)?;
        }
    }

    if let Some(mermaid) = &frame.mermaid {
        writeln!(file, "Mermaid: {}", mermaid)?;
    }
    if let Some(side_panel) = &frame.side_panel {
        writeln!(file, "Side panel: {}", side_panel)?;
    }
    if let Some(markdown) = &frame.markdown {
        writeln!(file, "Markdown: {}", markdown)?;
    }
    if let Some(theme) = &frame.theme {
        writeln!(file, "Theme: {}", theme)?;
    }

    // Anomalies
    if !frame.anomalies.is_empty() {
        writeln!(file, "ANOMALIES:")?;
        for anomaly in &frame.anomalies {
            writeln!(file, "  ⚠ {}", anomaly)?;
        }
    }

    writeln!(file)?;
    Ok(())
}
