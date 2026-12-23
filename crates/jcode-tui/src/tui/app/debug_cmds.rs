// Purpose: Process file requests, control capture, inject input and dispatch debug probes.
// Invariants: Wake hibernating input paths before mutation and remove consumed file requests before dispatch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/automation.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/cells.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_render_stats.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_swarm.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/migration.rs
// ├── crates/jcode-tui/src/tui/app/debug_dm_fixture.rs
// ├── crates/jcode-tui/src/tui/app/debug_picker_state.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/app/debug_script/assertions.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/diagnostics.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_options.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/redraw_schedule_debug.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: crossterm [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/debug/presentation.rs
// ├── crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_debug_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/client_diagnostics.rs
// └── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
#[path = "debug_dm_fixture.rs"]
mod dm_fixture;
#[path = "debug_picker_state.rs"]
mod picker_state;
use super::*;
#[path = "debug_cmds/automation.rs"]
mod automation;
#[path = "debug_cmds/cells.rs"]
mod cells;
#[path = "debug_cmds/debug_fixtures.rs"]
mod debug_fixtures;
#[path = "debug_cmds/debug_render_stats.rs"]
mod debug_render_stats;
#[path = "debug_cmds/debug_swarm.rs"]
mod debug_swarm;
#[path = "debug_cmds/migration.rs"]
mod migration;
impl App {
    pub(in crate::tui::app) fn handle_debug_command(&mut self, cmd: &str) -> String {
        let cmd = cmd.trim();
        if cmd == "hibernate" {
            return self.request_debug_hibernation();
        }
        if cmd == "hibernation" {
            return self.debug_hibernation_state();
        }
        if cmd.starts_with("message:")
            || cmd.starts_with("scroll:")
            || cmd.starts_with("set_input:")
        {
            self.note_client_interaction();
        }
        if cmd == "frame" {
            return self.handle_debug_command("screen-json");
        }
        if cmd == "frame-normalized" {
            return self.handle_debug_command("screen-json-normalized");
        }
        if cmd == "enable" || cmd == "debug-enable" {
            crate::tui::visual_debug::enable();
            return "Visual debugging enabled.".to_string();
        }
        if cmd == "disable" || cmd == "debug-disable" {
            crate::tui::visual_debug::disable();
            return "Visual debugging disabled.".to_string();
        }
        if cmd == "status" {
            let enabled = crate::tui::visual_debug::is_enabled();
            let overlay = crate::tui::visual_debug::overlay_enabled();
            return serde_json::json!({
                "visual_debug_enabled": enabled,
                "visual_debug_overlay": overlay
            })
            .to_string();
        }
        if cmd == "stream-jitter" {
            // Arrival-vs-reveal smoothness report for the paced stream buffer.
            // `reveals.bucket_100ms_cv` well below `arrivals.bucket_100ms_cv`
            // means pacing is smoothing provider bursts (text and reasoning).
            return serde_json::to_string_pretty(&self.stream_buffer.jitter_profile())
                .unwrap_or_else(|_| "{}".to_string());
        }
        if cmd == "stream-jitter:reset" {
            self.stream_buffer.reset_jitter();
            return "OK: stream jitter stats reset".to_string();
        }
        if cmd == "smoothness" {
            // Anchor-stability report: jarring transcript motion (repositions,
            // insertions above, big pops, blinks, mass reflows) per rendered
            // frame, with expected motion (scroll/resize/tail-follow) excluded.
            return crate::tui::ui::smoothness_report_json();
        }
        if cmd == "smoothness:reset" {
            crate::tui::ui::smoothness_reset();
            return "OK: smoothness stats reset".to_string();
        }
        if cmd == "overlay" || cmd == "overlay:status" {
            let overlay = crate::tui::visual_debug::overlay_enabled();
            return serde_json::json!({
                "visual_debug_overlay": overlay
            })
            .to_string();
        }
        if cmd == "overlay:on" || cmd == "overlay:enable" {
            crate::tui::visual_debug::set_overlay(true);
            return "Visual debug overlay enabled.".to_string();
        }
        if cmd == "overlay:off" || cmd == "overlay:disable" {
            crate::tui::visual_debug::set_overlay(false);
            return "Visual debug overlay disabled.".to_string();
        }
        if cmd.starts_with("message:") {
            let msg = cmd.strip_prefix("message:").unwrap_or("");
            // Inject the message respecting queue mode (like keyboard Enter)
            self.input = msg.to_string();
            match self.send_action(false) {
                SendAction::Submit => {
                    self.submit_input();
                    self.debug_trace
                        .record("message", format!("submitted:{}", msg));
                    format!("OK: submitted message '{}'", msg)
                }
                SendAction::Queue => {
                    self.queue_message();
                    self.debug_trace
                        .record("message", format!("queued:{}", msg));
                    format!(
                        "OK: queued message '{}' (will send after current turn)",
                        msg
                    )
                }
                SendAction::Interleave => {
                    let prepared = input::take_prepared_input(self);
                    input::stage_local_interleave(self, prepared.expanded, prepared.images);
                    self.debug_trace
                        .record("message", format!("interleave:{}", msg));
                    format!("OK: interleave message '{}' (injecting now)", msg)
                }
            }
        } else if cmd == "reload" {
            // Trigger reload
            self.input = "/reload".to_string();
            self.submit_input();
            self.debug_trace.record("reload", "triggered".to_string());
            "OK: reload triggered".to_string()
        } else if cmd == "state" {
            serde_json::json!({
                "processing": self.is_processing,
                "processing_status": format!("{:?}", self.status),
                "current_message_id": self.current_message_id,
                "pending_soft_interrupts": self.pending_soft_interrupts.len(),
                "pending_soft_interrupt_requests": self.pending_soft_interrupt_requests.len(),
                "pending_queued_dispatch": self.pending_queued_dispatch,
                "remote_session_id": self.remote_session_id,
                "terminal_title": self.terminal_title.borrow().last_sent,
                "session_edit_lines": self.display_edit_line_counts,
                "messages": self.messages.len(),
                "display_messages": self.display_messages.len(),
                "input": self.input,
                "cursor_pos": self.cursor_pos,
                "scroll_offset": self.scroll_offset,
                "queued_messages": self.queued_messages.len(),
                "provider_session_id": self.provider_session_id,
                "model": self.provider.name(),
                "diagram_mode": format!("{:?}", self.diagram_mode),
                "diagram_focus": self.diagram_focus,
                "diagram_index": self.diagram_index,
                "diagram_scroll": [self.diagram_scroll_x, self.diagram_scroll_y],
                "diagram_pane_ratio": self.diagram_pane_ratio_target,
                "diagram_pane_enabled": self.diagram_pane_enabled,
                "diagram_pane_position": format!("{:?}", self.diagram_pane_position),
                "diagram_zoom": self.diagram_zoom,
                "diagram_count": crate::tui::mermaid::get_active_diagrams().len(),
                "version": jcode_build_meta::version(),
            })
            .to_string()
        } else if cmd.starts_with("mouse:") {
            // Inject a raw mouse event: mouse:<kind>:<col>,<row>
            // kind: down|up|drag|click (click = down then up at same cell)
            let raw = cmd.strip_prefix("mouse:").unwrap_or("");
            let (kind, coords) = match raw.split_once(':') {
                Some(pair) => pair,
                None => return "mouse error: expected mouse:<kind>:<col>,<row>".to_string(),
            };
            let (col, row) = match coords.split_once(',').and_then(|(c, r)| {
                Some((c.trim().parse::<u16>().ok()?, r.trim().parse::<u16>().ok()?))
            }) {
                Some(pair) => pair,
                None => return "mouse error: bad coords (expected <col>,<row>)".to_string(),
            };
            use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
            let mut inject = |kind: MouseEventKind| {
                self.handle_mouse_event(MouseEvent {
                    kind,
                    column: col,
                    row,
                    modifiers: crossterm::event::KeyModifiers::empty(),
                })
            };
            match kind {
                "down" => {
                    inject(MouseEventKind::Down(MouseButton::Left));
                }
                "up" => {
                    inject(MouseEventKind::Up(MouseButton::Left));
                }
                "drag" => {
                    inject(MouseEventKind::Drag(MouseButton::Left));
                }
                "click" => {
                    inject(MouseEventKind::Down(MouseButton::Left));
                    inject(MouseEventKind::Up(MouseButton::Left));
                }
                // A real kitty click with sub-cell hand jitter: kitty reports
                // motion at pixel granularity, so Down, Drag (same cell), Up.
                "jitter-click" => {
                    inject(MouseEventKind::Down(MouseButton::Left));
                    inject(MouseEventKind::Drag(MouseButton::Left));
                    inject(MouseEventKind::Up(MouseButton::Left));
                }
                other => return format!("mouse error: unknown kind '{other}'"),
            }
            self.debug_trace
                .record("mouse", format!("{kind} at {col},{row}"));
            format!(
                "OK: mouse {kind} at {col},{row} (status: {:?})",
                self.status_notice.as_ref().map(|(text, _)| text.as_str())
            )
        } else if cmd == "quota-limit-fixture" {
            self.is_remote = true;
            self.remote_provider_name = Some("OpenAI".into());
            self.remote_provider_model = Some("gpt-5.4".into());
            self.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
            self.remote_provider_oauth_email = None;
            self.remote_provider_oauth_account_label = None;
            self.refresh_openai_usage_after_quota_error("usage_limit_reached");
            serde_json::json!({"ok": true, "fixture": "quota-limit"}).to_string()
        } else if cmd.starts_with("image-click-target:") {
            // Probe the inline-image expand badge hit-test at screen coords.
            let raw = cmd.strip_prefix("image-click-target:").unwrap_or("");
            let (col, row) = match raw.split_once(',').and_then(|(c, r)| {
                Some((c.trim().parse::<u16>().ok()?, r.trim().parse::<u16>().ok()?))
            }) {
                Some(pair) => pair,
                None => return "image-click-target error: expected <col>,<row>".to_string(),
            };
            let image_id = crate::tui::ui::inline_image_expand_target_from_screen(col, row);
            let body_id =
                crate::tui::ui::inline_image_body_target_from_screen(col, row, self.centered);
            let link = crate::tui::ui::link_target_from_screen_with_state(col, row, self);
            serde_json::json!({
                "col": col,
                "row": row,
                "image_expand_target": image_id,
                "image_body_target": body_id,
                "link_target": link,
            })
            .to_string()
        } else if cmd == "image-regions" {
            // Dump the current chat snapshot's inline-image regions and label
            // lines so a driver can compute real badge click coordinates.
            crate::tui::ui::debug_chat_image_regions_json()
        } else if let Some(response) = self.debug_fixtures(cmd) {
            response
        } else if cmd == "picker" || cmd == "picker:state" {
            self.debug_picker_state_json(None)
        } else if cmd == "model-options" {
            self.debug_model_options_json()
        } else if cmd == "model-picker" || cmd == "model-picker:live" {
            self.debug_model_picker_live_json(None)
        } else if let Some(raw) = cmd.strip_prefix("model-picker:") {
            let raw = raw.trim();
            if raw == "live" || raw == "state" {
                self.debug_model_picker_live_json(None)
            } else if let Some(limit_raw) = raw.strip_prefix("live:") {
                self.debug_model_picker_live_json(limit_raw.trim().parse::<usize>().ok())
            } else {
                self.debug_model_picker_live_json(raw.parse::<usize>().ok())
            }
        } else if let Some(raw) = cmd.strip_prefix("picker:") {
            let raw = raw.trim();
            let limit = raw.parse::<usize>().ok();
            self.debug_picker_state_json(limit)
        } else if let Some(response) = self.debug_swarm(cmd) {
            response
        } else if cmd == "snapshot" {
            let snapshot = self.build_debug_snapshot();
            serde_json::to_string_pretty(&snapshot).unwrap_or_else(|_| "{}".to_string())
        } else if cmd.starts_with("wait:") {
            let raw = cmd.strip_prefix("wait:").unwrap_or("0");
            if let Ok(ms) = raw.parse::<u64>() {
                return self.apply_wait_ms(ms);
            }
            format!("ERR: invalid wait '{}'", raw)
        } else if cmd == "wait" {
            if self.is_processing {
                "wait: processing".to_string()
            } else {
                "wait: idle".to_string()
            }
        } else if cmd == "last_response" {
            self.display_messages
                .iter()
                .rev()
                .find(|m| m.role == "assistant" || m.role == "error")
                .map(|m| format!("last_response: [{}] {}", m.role, m.content))
                .unwrap_or_else(|| "last_response: none".to_string())
        } else if cmd == "history" {
            let msgs: Vec<serde_json::Value> = self
                .display_messages
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "role": m.role,
                        "content": m.content,
                        "tool_calls": m.tool_calls,
                    })
                })
                .collect();
            serde_json::to_string_pretty(&msgs).unwrap_or_else(|_| "[]".to_string())
        } else if cmd == "cells" || cmd.starts_with("cells:") {
            self.debug_cells(cmd)
        } else if let Some(response) = self.debug_render_stats(cmd) {
            response
        } else if cmd == "mermaid:memory-bench" {
            let result = crate::tui::mermaid::debug_memory_benchmark(40);
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "mermaid:flicker-bench" {
            let result = crate::tui::mermaid::debug_flicker_benchmark(24);
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "image-scroll-bench" || cmd.starts_with("image-scroll-bench ") {
            // Headless inline-image scroll benchmark. Usage:
            //   image-scroll-bench [images] [frames] [visible_per_frame]
            // Defaults model a screenshot-heavy transcript scrolled slowly.
            let raw = cmd.strip_prefix("image-scroll-bench").unwrap_or("").trim();
            let mut parts = raw.split_whitespace();
            let images = parts.next().and_then(|v| v.parse().ok()).unwrap_or(60usize);
            let frames = parts
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(600usize);
            let visible = parts.next().and_then(|v| v.parse().ok()).unwrap_or(3usize);
            let result = crate::tui::mermaid::debug_image_scroll_benchmark(images, frames, visible);
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        } else if cmd.starts_with("mermaid:flicker-bench ") {
            let raw_steps = cmd
                .strip_prefix("mermaid:flicker-bench ")
                .unwrap_or("")
                .trim();
            let steps = match raw_steps.parse::<usize>() {
                Ok(v) => v,
                Err(_) => return "Invalid steps (expected integer)".to_string(),
            };
            let result = crate::tui::mermaid::debug_flicker_benchmark(steps);
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "mermaid:ui-bench" || cmd.starts_with("mermaid:ui-bench:") {
            let raw = cmd.strip_prefix("mermaid:ui-bench:");
            self.run_mermaid_ui_bench(raw)
        } else if cmd.starts_with("mermaid:memory-bench ") {
            let raw_iterations = cmd
                .strip_prefix("mermaid:memory-bench ")
                .unwrap_or("")
                .trim();
            let iterations = match raw_iterations.parse::<usize>() {
                Ok(v) => v,
                Err(_) => return "Invalid iterations (expected integer)".to_string(),
            };
            let result = crate::tui::mermaid::debug_memory_benchmark(iterations);
            serde_json::to_string_pretty(&result).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "mermaid:cache" {
            let entries = crate::tui::mermaid::debug_cache();
            serde_json::to_string_pretty(&entries).unwrap_or_else(|_| "[]".to_string())
        } else if cmd == "mermaid:evict" || cmd == "mermaid:clear-cache" {
            match crate::tui::mermaid::clear_cache() {
                Ok(_) => "mermaid: cache cleared".to_string(),
                Err(e) => format!("mermaid: cache clear failed: {}", e),
            }
        } else if cmd == "markdown:stats" {
            let stats = crate::tui::markdown::debug_stats();
            serde_json::to_string_pretty(&stats).unwrap_or_else(|_| "{}".to_string())
        } else if cmd == "side-panel:stats" || cmd == "side-panel:debug" {
            crate::tui::side_panel_debug_json()
                .and_then(|value| serde_json::to_string_pretty(&value).ok())
                .unwrap_or_else(|| "null".to_string())
        } else if cmd == "diagram-pane:stats"
            || cmd == "diagram-pane:debug"
            || cmd == "pinned-diagram:stats"
        {
            crate::tui::pinned_diagram_debug_json()
                .and_then(|value| serde_json::to_string_pretty(&value).ok())
                .unwrap_or_else(|| "null".to_string())
        } else if cmd == "markdown:memory" {
            let profile = crate::tui::markdown::debug_memory_profile();
            serde_json::to_string_pretty(&profile).unwrap_or_else(|_| "{}".to_string())
        } else {
            self.debug_automation(cmd)
        }
    }

    pub(in crate::tui::app) fn check_debug_command(&mut self) -> Option<String> {
        let cmd_path = debug_cmd_path();
        if let Ok(cmd) = std::fs::read_to_string(&cmd_path) {
            // Remove command file immediately
            let _ = std::fs::remove_file(&cmd_path);
            let cmd = cmd.trim();

            self.debug_trace.record("cmd", cmd.to_string());

            let response = self.handle_debug_command(cmd);

            // Write response
            let _ = std::fs::write(debug_response_path(), &response);
            return Some(response);
        }
        None
    }
}

#[path = "redraw_schedule_debug.rs"]
mod redraw_schedule_debug;
use redraw_schedule_debug::attach_redraw_schedule_debug;
