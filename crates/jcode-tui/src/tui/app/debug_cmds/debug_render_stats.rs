// Purpose: Answer debug commands that dump visual frames, layout, widgets, render timing, draw stats, mermaid stats, memory and slow or flicker frame history.
// Invariants: Frame queries enable visual debug capture before reading it, and unmatched commands return None for the next handler.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile.rs
// ├── crates/jcode-tui/src/tui/app/redraw_schedule_debug.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// └── external: serde_json [runtime]
use super::*;

impl App {
    pub(super) fn debug_render_stats(&mut self, cmd: &str) -> Option<String> {
        Some(if cmd == "screen" {
            // Capture current visual state
            use crate::tui::visual_debug;
            visual_debug::enable(); // Ensure enabled
            // Force a frame dump to file and return path
            match visual_debug::dump_to_file() {
                Ok(path) => format!("screen: {}", path.display()),
                Err(e) => format!("screen error: {}", e),
            }
        } else if cmd == "screen-json" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            visual_debug::latest_frame_json()
                .unwrap_or_else(|| "screen-json: no frames captured".to_string())
        } else if cmd == "screen-json-normalized" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            visual_debug::latest_frame_json_normalized()
                .unwrap_or_else(|| "screen-json-normalized: no frames captured".to_string())
        } else if cmd == "layout" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&serde_json::json!({
                    "frame_id": frame.frame_id,
                    "terminal_size": frame.terminal_size,
                    "layout": frame.layout,
                }))
                .unwrap_or_else(|_| "{}".to_string()),
                None => "layout: no frames captured".to_string(),
            }
        } else if cmd == "margins" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&serde_json::json!({
                    "frame_id": frame.frame_id,
                    "margins": frame.layout.margins,
                }))
                .unwrap_or_else(|_| "{}".to_string()),
                None => "margins: no frames captured".to_string(),
            }
        } else if cmd == "widgets" || cmd == "info-widgets" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&serde_json::json!({
                    "frame_id": frame.frame_id,
                    "info_widgets": frame.info_widgets,
                }))
                .unwrap_or_else(|_| "{}".to_string()),
                None => "widgets: no frames captured".to_string(),
            }
        } else if cmd == "render-stats" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            let draw_calls = crate::tui::ui::debug_draw_call_history(16);
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&serde_json::json!({
                    "frame_id": frame.frame_id,
                    "render_timing": frame.render_timing,
                    "render_order": frame.render_order,
                    "draw_calls": draw_calls,
                }))
                .unwrap_or_else(|_| "{}".to_string()),
                None => serde_json::to_string_pretty(&serde_json::json!({
                    "frame_id": serde_json::Value::Null,
                    "render_timing": serde_json::Value::Null,
                    "render_order": serde_json::Value::Null,
                    "draw_calls": draw_calls,
                }))
                .unwrap_or_else(|_| "render-stats: no frames captured".to_string()),
            }
        } else if cmd == "draw-stats" {
            let mut payload = crate::tui::ui::debug_draw_call_history(32);
            attach_redraw_schedule_debug(&mut payload, self);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else if cmd.starts_with("draw-stats ") {
            let raw_limit = cmd.strip_prefix("draw-stats ").unwrap_or("32").trim();
            let limit = raw_limit.parse::<usize>().unwrap_or(32);
            let mut payload = crate::tui::ui::debug_draw_call_history(limit);
            attach_redraw_schedule_debug(&mut payload, self);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "render-order" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&frame.render_order)
                    .unwrap_or_else(|_| "[]".to_string()),
                None => "render-order: no frames captured".to_string(),
            }
        } else if cmd == "anomalies" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&frame.anomalies)
                    .unwrap_or_else(|_| "[]".to_string()),
                None => "anomalies: no frames captured".to_string(),
            }
        } else if cmd == "theme" {
            use crate::tui::visual_debug;
            visual_debug::enable();
            match visual_debug::latest_frame() {
                Some(frame) => serde_json::to_string_pretty(&frame.theme)
                    .unwrap_or_else(|_| "null".to_string()),
                None => "theme: no frames captured".to_string(),
            }
        } else if cmd == "mermaid:stats" {
            let stats = crate::tui::mermaid::debug_stats();
            serde_json::to_string_pretty(&stats).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "mermaid:memory" {
            let profile = crate::tui::mermaid::debug_memory_profile();
            serde_json::to_string_pretty(&profile).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "resume-latency" {
            self.session_picker_overlay
                .as_ref()
                .map(|picker| picker.borrow().debug_resume_latency())
                .unwrap_or_else(|| {
                    serde_json::json!({
                        "open": false,
                        "note": "Open /resume to collect live picker latency"
                    })
                })
                .to_string()
        } else if cmd == "memory" {
            serde_json::to_string_pretty(&self.debug_memory_profile())
                .unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "memory-history" {
            let payload = crate::process_memory::history(128);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "[]".to_string())
        } else if cmd == "allocator" {
            serde_json::to_string_pretty(&crate::process_memory::allocator_info())
                .unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "allocator:purge" {
            let before = crate::process_memory::snapshot();
            crate::process_memory::release_retained_heap("client_debug_allocator_purge");
            let after = crate::process_memory::snapshot();
            let rss_recovered_bytes = before
                .rss_bytes
                .unwrap_or(0)
                .saturating_sub(after.rss_bytes.unwrap_or(0));
            serde_json::to_string_pretty(&serde_json::json!({
                "before": before,
                "after": after,
                "rss_recovered_bytes": rss_recovered_bytes,
            }))
            .unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "slow-frames" {
            let payload = crate::tui::ui::debug_slow_frame_history(32);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else if cmd.starts_with("slow-frames ") {
            let raw_limit = cmd.strip_prefix("slow-frames ").unwrap_or("32").trim();
            let limit = raw_limit.parse::<usize>().unwrap_or(32);
            let payload = crate::tui::ui::debug_slow_frame_history(limit);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "flicker-frames" {
            let payload = crate::tui::ui::debug_flicker_frame_history(32);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else if cmd.starts_with("flicker-frames ") {
            let raw_limit = cmd.strip_prefix("flicker-frames ").unwrap_or("32").trim();
            let limit = raw_limit.parse::<usize>().unwrap_or(32);
            let payload = crate::tui::ui::debug_flicker_frame_history(limit);
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        } else {
            return None;
        })
    }
}
