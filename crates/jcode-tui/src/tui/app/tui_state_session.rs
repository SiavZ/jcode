// Purpose: Expose session names, provider labels, processing clocks and connection details.
// Invariants: Use recorded replay facts and prefer server-reported versions before registry fallback.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-base/src/registry.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/redraw_schedule.rs
use super::*;

impl App {
    pub(super) fn view_remote_machine(&self) -> Option<String> {
        if self.is_replay {
            // A replay shows where the recorded session ran, never this viewer.
            return self.replay_facts().and_then(|f| f.machine.clone());
        }
        crate::tui::ssh_remote_host().or_else(crate::tui::serverless_runtime_label)
    }

    pub(super) fn view_provider_name(&self) -> String {
        if self.is_remote {
            self.remote_header_provider_name().unwrap_or_default()
        } else {
            self.remote_provider_name
                .clone()
                .unwrap_or_else(|| self.provider.display_name())
        }
    }

    pub(super) fn view_provider_model(&self) -> String {
        if self.is_remote {
            self.remote_header_provider_model()
                .unwrap_or_else(|| "connecting to server…".to_string())
        } else {
            self.remote_provider_model
                .clone()
                .unwrap_or_else(|| self.provider.model().to_string())
        }
    }

    pub(super) fn view_available_skills(&self) -> Vec<String> {
        if crate::tui::is_ssh_remote() {
            return self.remote_skills.clone();
        }
        if self.is_remote && !self.remote_skills.is_empty() {
            self.remote_skills.clone()
        } else {
            self.current_skills_snapshot()
                .list()
                .iter()
                .map(|s| s.name.clone())
                .collect()
        }
    }

    pub(super) fn view_streaming_tokens(&self) -> (u64, u64) {
        (
            self.streaming.streaming_input_tokens,
            self.streaming.streaming_output_tokens,
        )
    }

    pub(super) fn view_streaming_cache_tokens(&self) -> (Option<u64>, Option<u64>) {
        (
            self.streaming.streaming_cache_read_tokens,
            self.streaming.streaming_cache_creation_tokens,
        )
    }

    pub(super) fn view_output_tps(&self) -> Option<f32> {
        if !self.is_processing || !matches!(self.status, ProcessingStatus::Streaming) {
            return None;
        }
        self.compute_streaming_tps()
    }

    pub(super) fn view_elapsed(&self) -> Option<std::time::Duration> {
        if let Some(d) = self.replay_elapsed_override {
            return Some(d);
        }
        if self.is_processing() {
            let elapsed = self
                .visible_turn_started
                .or(self.processing_started)
                .map(|t| t.elapsed());
            if elapsed.is_some() {
                return elapsed;
            }
        }
        self.split_launch_in_flight()
            .then(|| self.pending_split_started_at.map(|t| t.elapsed()))
            .flatten()
    }

    pub(super) fn view_status(&self) -> ProcessingStatus {
        if self.pending_queued_dispatch || self.split_launch_in_flight() {
            ProcessingStatus::Sending
        } else {
            self.status.clone()
        }
    }

    pub(super) fn view_connection_phase_elapsed(&self) -> Option<std::time::Duration> {
        // Fall back to the whole-turn elapsed only if we somehow entered a
        // connecting status without recording a phase start.
        self.connection_phase_started
            .map(|t| t.elapsed())
            .or_else(|| self.elapsed())
    }

    pub(super) fn view_time_since_activity(&self) -> Option<std::time::Duration> {
        if let Some(last_activity) = self.last_stream_activity {
            return Some(last_activity.elapsed());
        }

        // Restored/resumed clients often have a full transcript but no stream event in this
        // process yet. Treat those as already idle so reopening many historical sessions does not
        // spend the first warm-up window rerendering large static transcripts at idle FPS.
        if !self.display_messages.is_empty() && !self.is_processing {
            return Some(crate::tui::REDRAW_DEEP_IDLE_AFTER + std::time::Duration::from_secs(1));
        }

        Some(self.app_started.elapsed())
    }

    pub(super) fn view_session_compaction_count(&self) -> usize {
        if self.is_remote || !self.provider.uses_jcode_compaction() {
            return 0;
        }
        self.registry
            .compaction()
            .try_read()
            .ok()
            .map(|manager| manager.compacted_count())
            .unwrap_or(0)
    }

    pub(super) fn view_is_canary(&self) -> bool {
        if self.is_remote {
            self.remote_is_canary.unwrap_or(self.session.is_canary)
        } else {
            self.session.is_canary
        }
    }

    pub(super) fn view_current_session_id(&self) -> Option<String> {
        if self.is_remote {
            self.remote_session_id.clone()
        } else {
            Some(self.session.id.clone())
        }
    }

    pub(super) fn view_session_display_name(&self) -> Option<String> {
        if self.is_remote {
            self.remote_session_id
                .as_ref()
                .or(self.resume_session_id.as_ref())
                .as_ref()
                .and_then(|id| crate::id::extract_session_name(id))
                .map(|s| s.to_string())
        } else {
            Some(self.session.display_name().to_string())
        }
    }

    pub(super) fn view_server_display_name(&self) -> Option<String> {
        if let Some(host) = crate::tui::ssh_remote_host() {
            return Some(format!("SSH {host}"));
        }
        self.remote_server_short_name.clone().or_else(|| {
            if !self.is_remote {
                return None;
            }
            crate::registry::find_server_by_socket_sync(&crate::server::socket_path())
                .map(|info| info.name)
        })
    }

    pub(super) fn view_server_display_icon(&self) -> Option<String> {
        self.remote_server_icon.clone().or_else(|| {
            if !self.is_remote {
                return None;
            }
            crate::registry::find_server_by_socket_sync(&crate::server::socket_path())
                .map(|info| info.icon)
        })
    }

    pub(super) fn view_server_display_version(&self) -> Option<String> {
        if !self.is_remote {
            return None;
        }
        // Prefer the live version reported by the connected server (history
        // sync); fall back to the registry record so a version is available
        // even before the first history event arrives.
        self.remote_server_version.clone().or_else(|| {
            crate::registry::find_server_by_socket_sync(&crate::server::socket_path())
                .map(|info| info.version)
                .filter(|version| !version.trim().is_empty())
        })
    }

    pub(super) fn view_animation_elapsed(&self) -> f32 {
        self.app_started.elapsed().as_secs_f32()
    }
}
