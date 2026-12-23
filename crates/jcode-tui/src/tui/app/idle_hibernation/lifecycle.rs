// Purpose: Freeze a bounded frame when the client goes idle and release reconstructible caches.
// Invariants: Preserve drafts and restore history only if the previous transcript was dropped.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation/wake.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/idle_hibernation/lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// └── crates/jcode-tui/src/tui/app/idle_hibernation.rs
use super::*;

impl App {
    /// Rechecked at the point of eviction, not just when scheduling a frame.
    fn hibernation_has_work(&self) -> bool {
        self.is_processing()
            || self.justrust_status.row().is_some()
            || self.pending_turn
            || self.session_save_pending
            || !self.queued_messages.is_empty()
            || !self.queued_commands.is_empty()
            || !self.hidden_queued_system_messages.is_empty()
            || !self.streaming.streaming_text.is_empty()
            || !self.stream_buffer.is_empty()
            || !self.streaming_tool_calls.is_empty()
            || self.deferred_stream_done_id.is_some()
            || self.current_message_id.is_some()
            || self.remote_resume_activity.is_some()
            || self.pending_prompt_before_history.is_some()
            || self.pending_prompt_after_model_switch.is_some()
            || self.submit_input_on_startup
            || self.pending_provider_failover.is_some()
            || self.pending_fallback_resend.is_some()
            || self.rate_limit_pending_message.is_some()
            || self.rate_limit_reset.is_some()
            || self.interleave_message.is_some()
            || !self.pending_soft_interrupts.is_empty()
            || !self.pending_soft_interrupt_requests.is_empty()
            || self.pending_local_transfer.is_some()
            || self.pending_transfer_request
            || self.pending_split_request
            || self.pending_split_prompt.is_some()
            || self.pending_catchup_resume.is_some()
            || self.in_flight_catchup_resume.is_some()
            || self.remote_history_wait_started.is_some()
            || self.remote_model_switch_in_flight
            || self.pending_model_switch.is_some()
            || self.pending_route_selection.is_some()
            || self.pending_background_client_reload.is_some()
            || self.pending_server_reload
            || self.pending_migration.is_some()
            || self.voice_input.is_some()
            || self.external_voice.is_some()
            || self.dictation_in_flight
            || self.remote_login.is_some()
            || self.pending_login.is_some()
            || self.usage_reset.is_running()
            || self
                .background_task_rows
                .iter()
                .any(|task| task.status == crate::tui::BackgroundTaskRowStatus::Running)
            || (!self.is_remote
                && self
                    .registry
                    .compaction()
                    .try_read()
                    .map_or(true, |manager| manager.is_compacting()))
    }

    pub(in crate::tui::app) fn poll_idle_hibernation(&mut self) -> bool {
        let idle_secs = crate::config::config().session.hibernation_idle_secs;
        self.poll_idle_hibernation_at(Instant::now(), idle_secs)
    }

    pub(super) fn poll_idle_hibernation_at(&mut self, now: Instant, idle_secs: u64) -> bool {
        if idle_secs == 0 || self.hibernation_has_work() || self.is_replay {
            let was_hibernated = self.idle_hibernation.frame.is_some();
            self.wake_idle_hibernation_for("disabled_or_work_pending");
            self.idle_hibernation.last_busy = now;
            return was_hibernated;
        }
        if self.idle_hibernation.frame.is_some() {
            return std::mem::take(&mut self.idle_hibernation.notice_dirty);
        }
        if self.idle_hibernation.pending {
            return true;
        }
        let last_activity = [
            Some(self.idle_hibernation.last_busy),
            self.last_user_interaction,
            self.last_stream_activity,
            Some(self.app_started),
        ]
        .into_iter()
        .flatten()
        .max()
        .unwrap_or(now);
        self.idle_hibernation.pending =
            now.saturating_duration_since(last_activity) >= Duration::from_secs(idle_secs);
        if self.idle_hibernation.pending {
            // The animation-only fast path never enters draw_full, where the
            // completed frame is captured and caches can safely be released.
            self.force_full_repaint = true;
        }
        self.idle_hibernation.pending
    }

    /// Called by the normal renderer with its last *completed* terminal frame.
    /// Nothing is evicted if there is no safe, bounded frame to keep on screen.
    pub(in crate::tui::app) fn enter_idle_hibernation(&mut self, previous_frame: Option<&Buffer>) {
        if !self.idle_hibernation.pending || self.hibernation_has_work() {
            return;
        }
        self.idle_hibernation.pending = false;
        let Some(frame) = previous_frame.filter(|frame| frame_can_be_frozen(frame)) else {
            // Do not retry an oversized frame on every deep-idle tick.
            self.idle_hibernation.last_busy = Instant::now();
            return;
        };
        let before = private_memory_bytes();
        let mode = crate::config::config().session.hibernation_mode;
        if mode == jcode_config_types::HibernationMode::Exit
            && self.is_remote
            && !crate::tui::is_ssh_remote()
            && let Some(session_id) = self.remote_session_id.clone()
        {
            // The daemon owns the session, so the client can exit and a tiny
            // waiter process resumes it on the next key press.
            crate::logging::info("TUI hibernation: exiting client process");
            self.save_input_for_reload(&session_id);
            self.hibernate_exit_requested = Some(session_id);
            self.should_quit = true;
            return;
        }
        if mode == jcode_config_types::HibernationMode::Transcript
            && self.is_remote
            && self.remote_session_id.is_some()
            && !self.display_messages.is_empty()
        {
            // Must run before the frame is frozen: clearing bumps the
            // display version, which is itself a wake signal.
            self.clear_display_messages();
            self.display_messages.shrink_to_fit();
            self.remote_side_pane_images = Vec::new();
            self.invalidate_side_pane_images_signature();
            self.idle_hibernation.transcript_dropped = true;
        }
        self.idle_hibernation.frame = Some(frame.clone());
        self.idle_hibernation.hibernation_count += 1;
        self.session.release_provider_messages_cache();
        self.streaming_md_renderer
            .replace(IncrementalMarkdownRenderer::new(None));
        self.agent_edited_cache.replace(None);
        self.command_suggestions_cache.replace(None);
        crate::tui::ui::release_idle_render_caches();
        crate::process_memory::release_retained_heap("tui_hibernation");
        let after = private_memory_bytes();
        self.idle_hibernation.rss_before = before;
        self.idle_hibernation.rss_after = after;
        self.idle_hibernation.notice = hibernation_notice(before, after);
        self.idle_hibernation.measure_after_frame = true;
    }

    /// Sampling after the first frozen frame includes ratatui's working buffers
    /// and the renderer's retained frame, not just the transient eviction point.
    pub(in crate::tui::app) fn finish_idle_hibernation_frame(&mut self) {
        if self.idle_hibernation.frame.is_some()
            && std::mem::take(&mut self.idle_hibernation.measure_after_frame)
        {
            let after = private_memory_bytes();
            self.idle_hibernation.rss_after = after;
            self.idle_hibernation.notice =
                hibernation_notice(self.idle_hibernation.rss_before, after);
            self.idle_hibernation.notice_dirty = true;
            crate::logging::info(&self.idle_hibernation.notice);
        }
    }

    /// Explicit test/debug trigger bypasses elapsed time, never the work guard.
    pub(in crate::tui::app) fn request_debug_hibernation(&mut self) -> String {
        if self.hibernation_has_work() || self.is_replay {
            return "ERR: cannot hibernate while work is active or queued".to_string();
        }
        if crate::config::config().session.hibernation_idle_secs == 0 {
            return "ERR: session hibernation is disabled".to_string();
        }
        if self.idle_hibernation.frame.is_none() {
            self.idle_hibernation.pending = true;
            self.force_full_repaint = true;
        }
        self.debug_hibernation_state()
    }

    pub(in crate::tui::app) fn debug_hibernation_state(&self) -> String {
        serde_json::json!({
            "state": if self.idle_hibernation.frame.is_some() { "hibernated" }
                else if self.idle_hibernation.pending { "pending" } else { "awake" },
            "scope": match crate::config::config().session.hibernation_mode {
                jcode_config_types::HibernationMode::Caches => "tui_derived_caches",
                jcode_config_types::HibernationMode::Transcript => "tui_transcript",
                jcode_config_types::HibernationMode::Exit => "tui_process",
            },
            "source_transcripts_retained": !self.idle_hibernation.transcript_dropped,
            "memory_metric": "pss_anon",
            "busy": self.hibernation_has_work(),
            "wake_count": self.idle_hibernation.wake_count,
            "hibernation_count": self.idle_hibernation.hibernation_count,
            "last_wake_reason": self.idle_hibernation.last_wake_reason,
            "rss_before_bytes": self.idle_hibernation.rss_before,
            "rss_after_bytes": self.idle_hibernation.rss_after,
            "rss_released_bytes": self.idle_hibernation.rss_before.zip(self.idle_hibernation.rss_after)
                .map(|(before, after)| before.saturating_sub(after)),
            "rss_change_bytes": self.idle_hibernation.rss_before.zip(self.idle_hibernation.rss_after)
                .map(|(before, after)| i128::from(after) - i128::from(before)),
            "measurement_phase": if self.idle_hibernation.measure_after_frame { "eviction" } else { "after_frame" },
            "frozen_cells": self.idle_hibernation.frame.as_ref().map(|frame| frame.content.len()),
            "notice": self.idle_hibernation.notice,
        }).to_string()
    }
}
