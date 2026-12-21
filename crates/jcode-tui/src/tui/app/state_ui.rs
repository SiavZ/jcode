// Purpose: Record focus and interaction, expose token totals and invalidate changed transcript state.
// Invariants: Debounce focus writes and avoid a full statistics scan when counters were already updated.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_details.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_cache_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_context_report.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_count_format.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_debug_socket.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_info_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_skills_report.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/todos_view.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/focus_carryover.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// └── crates/jcode-tui/src/tui/render_state.rs
#[path = "state_ui_display_stats.rs"]
mod display_stats;

#[path = "state_ui_count_format.rs"]
mod count_format;
use super::state_ui_storage::infer_spawned_session_startup_hints;
#[path = "state_ui_reload_input.rs"]
mod reload_input;

use super::*;
use crate::tui::ui::tools_ui;
use crate::tui::{TuiState, backend};
use count_format::*;

#[derive(Default)]
pub(super) struct RestoredReloadInput {
    pub last_submitted_draft: Option<input::PreparedInput>,
    pub input: String,
    pub cursor: usize,
    pub pending_images: Vec<(String, String)>,
    pub pasted_contents: Vec<String>,
    pub image_markers: super::input_images::InputImageMarkers,
    pub submit_on_restore: bool,
    pub queued_messages: Vec<String>,
    pub queued_message_images: Vec<(String, String)>,
    pub queued_commands: Vec<String>,
    pub queued_command_attachments: Vec<Vec<(String, String)>>,
    pub hidden_queued_system_messages: Vec<String>,
    pub startup_status_notice: Option<String>,
    pub startup_display_message: Option<(String, String)>,
    pub interleave_message: Option<String>,
    pub interleave_images: Vec<(String, String)>,
    pub pending_soft_interrupts: Vec<String>,
    pub pending_soft_interrupt_resend: Option<Vec<String>>,
    pub pending_soft_interrupt_resend_images: Vec<(String, String)>,
    pub rate_limit_pending_message: Option<super::PendingRemoteMessage>,
    pub rate_limit_reset: Option<Instant>,
    pub observe_mode_enabled: bool,
    pub observe_page_markdown: String,
    pub observe_page_updated_at_ms: u64,
    pub split_view_enabled: bool,
    pub todos_view_enabled: bool,
    pub todo_confidence_spike_challenged: bool,
    pub last_todo_ownership_fingerprint: Option<String>,
    pub final_response_todo_fingerprint: Option<String>,
    pub last_auto_poke_fingerprint: Option<String>,
    pub auto_poke_attempts: u8,
    pub peer_poke_fingerprint: Option<String>,
}

#[path = "state_ui_skills_report.rs"]
mod skills_report;
use skills_report::build_skills_report;
#[path = "state_ui_cache_details.rs"]
mod cache_details;
#[path = "state_ui_cache_stats.rs"]
mod cache_stats;
#[path = "state_ui_context_report.rs"]
mod context_report;
#[path = "state_ui_debug_socket.rs"]
mod debug_socket;
#[path = "state_ui_info.rs"]
mod info;
#[path = "state_ui_panels.rs"]
mod panels;
#[path = "state_ui_startup_input.rs"]
mod startup_input;
pub(super) use info::handle_info_command;
#[path = "state_ui_info_helpers.rs"]
mod info_helpers;
use info_helpers::handle_skills_or_mcp_info_command;

impl App {
    pub(super) fn active_client_session_id(&self) -> Option<&str> {
        if self.is_remote {
            self.remote_session_id.as_deref()
        } else {
            Some(self.session.id.as_str())
        }
    }

    // History resets the observed counters, which then accumulate only new calls.
    pub(super) fn display_token_totals(&self) -> Option<(u64, u64)> {
        let input = self.token_accounting.total_input_tokens;
        let output = self.token_accounting.total_output_tokens;
        if !self.is_remote {
            return Some((input, output));
        }
        let history = self.remote_total_tokens.or_else(|| {
            self.remote_token_usage_totals
                .map(|t| (t.input_tokens, t.output_tokens))
        });
        match history {
            Some((prior_in, prior_out)) => Some((
                prior_in.saturating_add(input),
                prior_out.saturating_add(output),
            )),
            None => ((input, output) != (0, 0)).then_some((input, output)),
        }
    }

    pub(super) fn note_client_focus(&mut self, force: bool) {
        if crate::tui::is_ssh_remote() {
            return;
        }
        let Some(session_id) = self.active_client_session_id() else {
            return;
        };
        let session_id = session_id.to_string();

        if !force
            && self.last_client_focus_session_id.as_deref() == Some(session_id.as_str())
            && self
                .last_client_focus_recorded_at
                .is_some_and(|last| last.elapsed() < Self::CLIENT_FOCUS_RECORD_DEBOUNCE)
        {
            return;
        }

        if crate::client_focus::remember_last_focused_session(&session_id).is_ok() {
            self.last_client_focus_recorded_at = Some(Instant::now());
            self.last_client_focus_session_id = Some(session_id);
        }
    }

    /// Record this client PID's active session without overwriting the global
    /// last-focused session marker (safe for unfocused background clients).
    pub(super) fn note_client_session_only(&self) {
        if crate::tui::is_ssh_remote() {
            return;
        }
        let Some(session_id) = self.active_client_session_id() else {
            return;
        };
        if let Err(error) = crate::client_focus::remember_current_client_session(session_id) {
            crate::logging::debug(&format!("Could not record active client session: {error}"));
        }
    }

    pub(super) fn note_client_interaction(&mut self) {
        self.wake_idle_hibernation();
        // Every key/mouse/paste event routes through here, which makes this the
        // one place that reliably knows the user is actively driving the UI.
        self.last_user_interaction = Some(std::time::Instant::now());
        // A terminal only delivers key/mouse/paste events to the focused window,
        // so receiving one is proof this window is focused *right now*. Adopt that
        // focus state directly instead of relying solely on FocusGained reports:
        // some compositors/multiplexers (Wayland tiling WMs, tmux, certain SSH
        // setups) can drop a FocusGained after a FocusLost, leaving the window
        // wrongly stuck as "unfocused idle". In that state the run loop throttles
        // repaints to ~1 Hz, so scrolling updates state but the screen only
        // repaints about once a second -- the intermittent "can't scroll" bug.
        if !self.client_focus_confirmed {
            self.client_focus_confirmed = true;
            crate::tui::focus_carryover::confirm();
        }
        if !self.client_focused {
            self.set_client_focused(true);
        } else {
            // Keep the last-focused session file aligned with active input
            // (debounced by CLIENT_FOCUS_RECORD_DEBOUNCE) so a missed
            // FocusGained or external write cannot break push-to-talk routing
            // until the user focuses away and returns.
            self.note_client_focus(false);
        }
    }

    /// Whether the client terminal currently has focus. Used to pause decorative
    /// animations and periodic idle redraws for backgrounded windows/tabs.
    pub(crate) fn client_focused(&self) -> bool {
        self.client_focused
    }

    /// Record a terminal focus-state change (from crossterm FocusGained/FocusLost).
    /// Returns true when a redraw is warranted. The normal ratatui diff is enough
    /// to catch up state that changed while the tab was backgrounded: the terminal
    /// still contains the last frame ratatui emitted. Do not invalidate the whole
    /// backend here. Doing so sends an ED2 clear followed by every terminal cell on
    /// each tab switch, which makes focus changes visibly lag on large terminals.
    pub(super) fn set_client_focused(&mut self, focused: bool) -> bool {
        // Every caller acts on a focus report or an input event.
        if !self.client_focus_confirmed {
            self.client_focus_confirmed = true;
            crate::tui::focus_carryover::confirm();
        }
        if self.client_focused == focused {
            return false;
        }
        self.client_focused = focused;
        crate::tui::focus_carryover::record(focused);
        crate::tui::cloud_git::note_client_focus(focused);
        if focused {
            // Schedule an immediate differential frame so a newly-focused window
            // catches up and resumes animation timing from "now".
            self.note_client_focus(true);
            // The todo poll runs slowly while unfocused, so catch up now.
            self.request_remote_todos_refresh_soon();
            true
        } else {
            false
        }
    }

    /// Stop presuming focus that nothing has confirmed.
    ///
    /// A client starts out assuming it is focused, because a terminal reports
    /// focus *changes* only and some terminals report nothing at all. A window
    /// that started in the background, or re-executed from a build that did
    /// not carry its focus state over, therefore stays "focused" until the
    /// user visits it. Measured on such a window on a hidden workspace: 13
    /// full frames and about 55 wakeups a second animating swarm spinners.
    ///
    /// If neither a focus report nor a single key, mouse or paste event has
    /// arrived after [`Self::PRESUMED_FOCUS_TIMEOUT`], treat the window as
    /// unfocused. Any later input or focus report restores it at once, and a
    /// client that has been confirmed once is never expired, so terminals
    /// without focus reporting keep today's behaviour after the first key.
    /// Confirmation is carried across a re-exec, so a window the user is
    /// only watching is not demoted two minutes after every reload.
    pub(super) fn expire_presumed_focus(&mut self) {
        if self.client_focus_confirmed
            || !self.client_focused
            || self.app_started.elapsed() < Self::PRESUMED_FOCUS_TIMEOUT
        {
            return;
        }
        self.set_client_focused(false);
    }

    pub(super) const PRESUMED_FOCUS_TIMEOUT: std::time::Duration =
        std::time::Duration::from_secs(120);

    /// Whether a redraw is worth performing while the terminal is unfocused.
    ///
    /// In a tiling WM an unfocused window can still be visible, so sessions with
    /// live output (streaming/processing, scroll/scroll-copy animations, an active
    /// notification, a rate-limit countdown, or a transient remote startup phase)
    /// keep painting. A purely idle unfocused session skips redraws triggered by
    /// shared-server bus chatter from other sessions; it repaints fully on refocus.
    ///
    /// Reuses `periodic_redraw_required`, which already enumerates the live-activity
    /// conditions, minus the purely decorative idle donut (gated off when unfocused).
    pub(crate) fn unfocused_redraw_warranted(&self) -> bool {
        crate::tui::periodic_redraw_required(self)
            || self.voice_input.is_some()
            || self.external_voice.is_some()
    }

    pub fn display_messages(&self) -> &[DisplayMessage] {
        &self.display_messages
    }

    pub(super) fn bump_display_messages_version(&mut self) {
        self.recompute_display_message_stats();
        self.bump_display_messages_version_no_stats();
    }

    /// Bump the display-messages version without rescanning the transcript to
    /// recompute counters. Callers that have already maintained the cached
    /// counters incrementally (e.g. a single append) use this to stay O(1).
    pub(super) fn bump_display_messages_version_no_stats(&mut self) {
        self.wake_idle_hibernation();
        self.display_messages_version = self.display_messages_version.wrapping_add(1);
        self.bump_context_revision();
        self.refresh_split_view_if_needed();
    }

    pub(super) fn bump_context_revision(&mut self) {
        self.context_revision = self.context_revision.wrapping_add(1);
    }
}
