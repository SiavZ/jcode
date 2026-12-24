// Purpose: Define TuiState, caption data and full-content image signatures for frame reuse.
// Invariants: Keep the renderer callable through a trait object and hash image anchors as well as payloads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/render_state.rs
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs} ./crates/jcode-tui/src/tui/app/input/{history.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{shortcuts.rs} ./crates/jcode-tui/src/tui/app/navigation/{mouse.rs, panels.rs}
// ├── ./crates/jcode-tui/src/tui/app/{redraw_schedule_debug.rs, replay_export_tests.rs, replay_snapshot_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{run_shell.rs, state_ui.rs, state_ui_info.rs, state_ui_runtime_turn_stats.rs}
// ├── ./crates/jcode-tui/src/tui/app/{swarm_panel_key_tests.rs, tasks_dialog.rs, tui_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_inline_swarm_tests.rs, tui_state_panel.rs, tui_state_presentation.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_state_sidebar_usage_tests.rs, tui_state_widget_usage_tests.rs, turn_usage_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_reset.rs, usage_reset_widget_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{key_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{model_changed.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/run_shell/{repaint.rs} ./crates/jcode-tui/src/tui/app/session_usage/{open_call.rs}
// ├── ./crates/jcode-tui/src/tui/app/swarm_navigation/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{agent_profile_commands.rs, input_text_selection.rs, model_browser.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{model_effort_step.rs, onboarding_flow.rs, onboarding_golden.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_copy_selection/{composer_autoscroll.rs, composer_drag.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_eval/{signal_coverage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{login_choices.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{part_02.rs, remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{interrupt_delivery.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, part_01.rs, tier_reports.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, login_and_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{split_requests.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{catalog_activity.rs, part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{pending_model_switch.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{composer_editing.rs, composer_shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{local_submission.rs, part_01.rs, speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs, startup_update_progress.rs}
// ├── ./crates/jcode-tui/src/tui/{mod.rs, mod_helpers_01.rs, redraw_schedule.rs, send_mode_indicator.rs, ui_animations.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_file_diff.rs, ui_inline_interactive.rs, ui_input_status_rendering.rs, ui_onboarding.rs}
// ├── ./crates/jcode-tui/src/tui/{ui_overlays.rs, ui_prepare.rs, ui_viewport.rs}
// ├── ./crates/jcode-tui/src/tui/redraw_schedule/{cadence.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{live_chrome_parity_tests.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/ui/{draw_frame.rs, last_frame.rs, test_render_lock.rs}
// ├── ./crates/jcode-tui/src/tui/ui/draw_frame/{capture.rs, chrome_rows.rs, full_screen.rs, info_dock.rs, input_rows.rs}
// ├── ./crates/jcode-tui/src/tui/ui/draw_frame/{pane_layout.rs, row_layout.rs, transcript_pane.rs, transcript_prep.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/{persistent.rs, provider_label.rs, secondary.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image/{anchored_items.rs, geometry.rs, payloads.rs}
// ├── ./crates/jcode-tui/src/tui/ui_input/{command_overlays.rs, composer_metrics.rs, composer_mode.rs, composer_rendering.rs}
// ├── ./crates/jcode-tui/src/tui/ui_input/{cursor_movement.rs, live_status.rs, notification_area.rs, notification_spans.rs}
// ├── ./crates/jcode-tui/src/tui/ui_input/{notification_tests.rs, overscroll_status.rs, queued_messages.rs}
// ├── ./crates/jcode-tui/src/tui/ui_overlays/{help.rs} ./crates/jcode-tui/src/tui/ui_overlays/help/{commands.rs, keys.rs}
// ├── ./crates/jcode-tui/src/tui/ui_prepare/{body_builder.rs, body_cached.rs, body_incremental.rs, body_prepended.rs}
// ├── ./crates/jcode-tui/src/tui/ui_prepare/{frame_compose.rs, header_cache.rs, streaming.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/frame_flicker/{notification_row.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{prepare_additional_tests.rs, test_state.rs}
// └── ./crates/jcode-tui/src/tui/ui_viewport/{pinned_todo_areas.rs, tail_scroll.rs, visible_transcript.rs}
use super::*;

/// Hash a rendered image's transcript anchor into `hasher`. Shared by the
/// default and `App` implementations of `side_pane_images_signature` so both
/// stay in lockstep.
pub(crate) fn hash_rendered_image_anchor(
    anchor: Option<&crate::session::RenderedImageAnchor>,
    hasher: &mut impl std::hash::Hasher,
) {
    use std::hash::Hash;
    match anchor {
        None => 0u8.hash(hasher),
        Some(crate::session::RenderedImageAnchor::ToolCall { id }) => {
            1u8.hash(hasher);
            id.hash(hasher);
        }
        Some(crate::session::RenderedImageAnchor::UserPrompt { ordinal }) => {
            2u8.hash(hasher);
            ordinal.hash(hasher);
        }
    }
}

/// Hash every field that affects inline image rendering. The production App
/// memoizes this signature until its image set changes, so exact payload hashing
/// happens on image updates rather than during scrolling. Correctness matters
/// here: sampling can miss a same-length change and reuse a stale prepared frame.
pub(crate) fn hash_rendered_image_signature_fields(
    image: &crate::session::RenderedImage,
    hasher: &mut impl std::hash::Hasher,
) {
    use std::hash::Hash;

    image.media_type.hash(hasher);
    image.data.hash(hasher);
    image.label.hash(hasher);
    hash_rendered_image_anchor(image.anchor.as_ref(), hasher);
}

#[derive(Debug, Clone)]
pub struct JarvisCaption {
    pub id: u64,
    pub text: String,
    pub score: Option<(f64, bool)>,
}

/// Trait for TUI state consumed by the shared renderer.
///
/// This is a wide (114-method) presentation interface: the read-only surface the
/// renderer needs from `App`. The methods are grouped into the domain sections
/// below (transcript, input, scroll, stream/status, provider, session/server,
/// workspace, diagram pane, diff pane, side panel, inline, overlay, copy
/// selection, onboarding, misc). See `docs/TUISTATE_TRAIT_DECOMPOSITION.md` for
/// the incremental plan to split these into composable sub-traits.
pub trait TuiState {
    /// Bounded last frame while derived caches are released. Source transcripts
    /// remain resident, but the renderer must not re-materialize them at idle.
    fn hibernation_frame(&self) -> Option<&ratatui::buffer::Buffer> {
        None
    }
    fn hibernation_notice(&self) -> Option<&str> {
        None
    }
    // ---- Transcript ----
    fn display_messages(&self) -> &[DisplayMessage];
    fn display_user_message_count(&self) -> usize;
    /// Number of user prompts hidden before the first visible message because of
    /// compacted-history truncation. Used to keep prompt numbers absolute.
    fn compacted_hidden_user_prompts(&self) -> usize {
        0
    }
    fn has_display_edit_tool_messages(&self) -> bool;
    fn side_pane_images(&self) -> Vec<crate::session::RenderedImage>;
    /// Cheap signature of the current inline-image set: `(count, content_hash)`.
    /// Used by the prepared-frame cache so the inline image section invalidates
    /// when images are added/removed without cloning the payloads every frame.
    /// The default implementation derives it from `side_pane_images`; overrides
    /// can provide a cheaper path.
    fn side_pane_images_signature(&self) -> (usize, u64) {
        use std::hash::Hasher;
        let images = self.side_pane_images();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for image in &images {
            hash_rendered_image_signature_fields(image, &mut hasher);
        }
        (images.len(), hasher.finish())
    }
    /// Version counter for display_messages (monotonic, increments on mutation)
    fn display_messages_version(&self) -> u64;
    fn streaming_text(&self) -> &str;
    /// Content signature for the prepare cache. Views without tracked mutations
    /// hash on demand so even same-length replacements invalidate correctly.
    fn streaming_text_hash(&self) -> u64 {
        ui::hash_text_for_cache(self.streaming_text())
    }
    /// JSON payload for the pinned todo band rendered at the top of the chat
    /// viewport when `display.pin_todos` is enabled. `None` when the feature
    /// is off or the session has no todos.
    fn pinned_todos_payload(&self) -> Option<&str> {
        None
    }
    /// Hosted workers do not appear in the local swarm roster.
    fn has_live_todo_worker(&self) -> bool {
        false
    }
    /// Whether the pinned todo band is temporarily expanded to show every row.
    fn pinned_todos_expanded(&self) -> bool {
        false
    }
    /// Live build telemetry displayed below the pinned todo band.
    fn justrust_status(&self) -> Option<&justrust_status::StatusRow> {
        None
    }
    /// Lane bottleneck summary shown at the top of the pinned todo band.
    fn plan_balance_row(&self) -> Option<&str> {
        None
    }
    /// Synchronous wait-to-think/edit warning displayed below the pinned todo band when high.
    fn sync_wait_ratio_row(&self) -> Option<&sync_wait_ratio::SyncWaitRow> {
        None
    }
    /// Running and recently completed background tasks for the session.
    fn background_task_rows(&self) -> &[BackgroundTaskRow] {
        &[]
    }

    // ---- Input ----
    /// Authentication input is never an AI prompt, including async exchanges.
    fn login_input_hint(&self) -> Option<&'static str> {
        None
    }
    /// Whether the active login prompt captures a secret (API key) that should be masked.
    fn login_input_is_secret(&self) -> bool {
        false
    }
    fn input(&self) -> &str;
    /// Whether the one-based composer image tag has a pending payload.
    /// This does not acknowledge delivery to a provider.
    fn input_image_attached(&self, _number: usize) -> bool {
        false
    }
    fn input_has_attachment(&self, kind: &str, number: usize) -> bool {
        kind == "image" && self.input_image_attached(number)
    }
    fn cursor_pos(&self) -> usize;
    fn is_processing(&self) -> bool;
    fn queued_messages(&self) -> &[String];
    /// Slash/shell commands queued with Ctrl+Enter to run after the turn.
    fn queued_commands(&self) -> &[String] {
        &[]
    }
    fn interleave_message(&self) -> Option<&str>;
    /// Messages sent as soft interrupt but not yet injected (shown in queue preview)
    fn pending_soft_interrupts(&self) -> &[String];

    // ---- Scroll ----
    fn scroll_offset(&self) -> usize;
    /// Whether auto-scroll to bottom is paused (user scrolled up during streaming)
    fn auto_scroll_paused(&self) -> bool;
    /// Whether the screen is currently in the terminal-style cleared state
    /// produced by Ctrl+L / Cmd+L: the transcript ends in a blank spacer, the
    /// view is pinned to the bottom, and nothing is streaming. In that state
    /// the renderer collapses the (entirely blank) messages viewport so the
    /// status line and numbered prompt sit at the *top* of the screen, exactly
    /// like a terminal after `clear`, instead of floating at the bottom under
    /// a screenful of blanks.
    fn terminal_clear_collapsed(&self) -> bool {
        false
    }
    /// Content-coordinate reading position captured before a resize rewrapped
    /// the transcript. The renderer resolves it against the frame it is drawing
    /// so the anchored message stays under the reader.
    fn pending_resize_anchor(&self) -> Option<jcode_tui_messages::ContentPos> {
        None
    }
    /// When older compacted history is being loaded in, this is the reader's
    /// captured distance (in wrapped lines) from the bottom of the transcript.
    /// The renderer uses it to keep the viewport anchored to the same content as
    /// older messages are prepended above, instead of snapping to the new top.
    fn pending_history_anchor_lines_from_bottom(&self) -> Option<usize> {
        None
    }
    /// Whether a mouse drag-selection is currently held at the top/bottom edge of
    /// a pane and should keep auto-scrolling on every tick (browser-style). When
    /// true the redraw loop must stay responsive even if the transcript is
    /// otherwise idle, since the terminal sends no further events while the mouse
    /// is held still.
    fn copy_selection_edge_autoscroll_active(&self) -> bool {
        false
    }

    // ---- Provider ----
    fn provider_name(&self) -> String;
    fn provider_model(&self) -> String;
    /// Upstream provider (e.g., which provider OpenRouter routed to)
    fn upstream_provider(&self) -> Option<String>;
    /// Active transport/connection type (websocket/https/etc.)
    fn connection_type(&self) -> Option<String>;
    /// Provider-supplied human-readable status detail for the current stream.
    fn status_detail(&self) -> Option<String>;
    fn mcp_servers(&self) -> Vec<(String, usize)>;
    fn available_skills(&self) -> Vec<String>;
    /// Authoritative active credential (OAuth vs API key) for a dual-auth
    /// provider, as resolved from the live provider / remote server rather than
    /// from the `JCODE_RUNTIME_PROVIDER` env var. The header must prefer this
    /// over its own env-based heuristic: the TUI client process often does not
    /// inherit `JCODE_RUNTIME_PROVIDER` (it is set inside the agent/server
    /// process), so the env heuristic silently falls back to "auto prefers
    /// OAuth" and the header claimed OAuth while the info widget correctly
    /// reported an API key. Returns `None` when the credential cannot be
    /// determined, in which case callers fall back to the cached `AuthStatus`.
    fn active_dual_credential(
        &self,
        _provider: jcode_provider_core::ActiveProvider,
    ) -> Option<crate::auth::ActiveCredential> {
        None
    }

    /// Session-bound OAuth account for the current provider, when known.
    fn startup_oauth_account_label(&self) -> Option<String> {
        None
    }

    /// Display-only pool key from a successful hosted inference, never a requested route.
    fn confirmed_serverless_account_key(&self) -> Option<String> {
        None
    }

    /// Display-only provider and response model, independent of route selection.
    fn serving_route(&self) -> Option<(&str, &str, Option<jcode_provider_core::ServingAuth>)> {
        None
    }

    // ---- Stream / status ----
    fn streaming_tokens(&self) -> (u64, u64);
    fn streaming_cache_tokens(&self) -> (Option<u64>, Option<u64>);
    /// Output tokens per second during streaming (for status bar)
    fn output_tps(&self) -> Option<f32>;
    fn streaming_tool_calls(&self) -> Vec<ToolCall>;
    fn elapsed(&self) -> Option<Duration>;
    /// Time since the current connection phase (authenticating/connecting/
    /// waiting for response/retrying) began. Used to decide when a connection
    /// attempt has been suspiciously long and should render yellow, measured
    /// per-attempt rather than inheriting the whole-turn elapsed time. Defaults
    /// to `elapsed()` for impls that do not track per-phase timing.
    fn connection_phase_elapsed(&self) -> Option<Duration> {
        self.elapsed()
    }
    fn status(&self) -> ProcessingStatus;
    fn command_suggestions(&self) -> Vec<(String, &'static str)>;
    /// Invalidate any per-frame memo backing [`Self::command_suggestions`].
    ///
    /// Called once at the top of each rendered frame. The suggestion list is
    /// read many times while composing a single frame; implementations may
    /// cache within a frame but must not serve that cache across frames, since
    /// the list also depends on mutable session state. Defaults to a no-op for
    /// impls that do not cache.
    fn advance_command_suggestions_epoch(&self) {}
    fn command_suggestion_selected(&self) -> usize {
        0
    }
    /// Snapshot of the Ctrl+R reverse prompt-history search overlay, or None
    /// when the overlay is closed.
    fn prompt_history_search(&self) -> Option<PromptHistorySearchView> {
        None
    }
    fn active_skill(&self) -> Option<String>;
    fn subagent_status(&self) -> Option<String>;
    /// Progress of a currently-running batch tool call.
    fn batch_progress(&self) -> Option<crate::bus::BatchProgress>;
    fn time_since_activity(&self) -> Option<Duration>;
    /// Time elapsed since the last assistant response was completed, if any.
    fn time_since_last_response(&self) -> Option<Duration> {
        None
    }
    /// Whether the client terminal currently has focus. Decorative animations and
    /// periodic idle redraws pause while unfocused so backgrounded windows/tabs do
    /// not burn CPU. Defaults to true for state impls that do not track focus.
    fn client_focused(&self) -> bool {
        true
    }
    /// Whether the provider/server has ended the visible assistant message while turn cleanup
    /// still finishes in the background.
    fn stream_message_ended(&self) -> bool {
        false
    }
    /// Total session token usage (input, output) - used for high usage warnings
    fn total_session_tokens(&self) -> Option<(u64, u64)>;
    /// Number of jcode compactions already applied to this session, when known.
    fn session_compaction_count(&self) -> usize {
        0
    }

    // ---- Session / server ----
    /// Whether running in remote (client-server) mode
    fn is_remote_mode(&self) -> bool;
    /// Whether running in canary/self-dev mode
    fn is_canary(&self) -> bool;
    /// Whether running in replay mode
    fn is_replay(&self) -> bool;
    /// Only dashboard exports replace the composer with read-only client facts.
    fn replay_snapshot(&self) -> Option<&ReplayFacts> {
        None
    }
    /// Diff display mode (off/inline/full-inline/file)
    fn diff_mode(&self) -> crate::config::DiffDisplayMode;
    /// Current session ID (if available)
    fn current_session_id(&self) -> Option<String>;
    /// Session display name (memorable short name like "fox" or "oak")
    fn session_display_name(&self) -> Option<String>;
    /// Server display name (modifier like "running" or "blazing") - only set in remote mode
    fn server_display_name(&self) -> Option<String>;
    /// Server icon (e.g., "🔥", "🌫️") - only set in remote mode
    fn server_display_icon(&self) -> Option<String>;
    /// Server binary version (e.g., "v0.25.19-dev (abc1234)") - remote mode only
    fn server_display_version(&self) -> Option<String> {
        None
    }
    /// List of all session IDs on the server (remote mode only)
    fn server_sessions(&self) -> Vec<String>;
    /// Number of connected clients (remote mode only)
    fn connected_clients(&self) -> Option<usize>;
    /// Short-lived notice shown in the status line (e.g., model switch, toggle diff)
    fn status_notice(&self) -> Option<String>;
    /// Built-in voice input status while recording or transcribing:
    /// `(recording, text)`. Shown ahead of every other notice.
    fn voice_input_status(&self) -> Option<(bool, String)> {
        None
    }
    fn jarvis_transcript(&self) -> Option<&std::collections::VecDeque<crate::tui::JarvisCaption>> {
        None
    }
    /// Voice input rendered in the composer instead of the status line.
    fn voice_composer_preview(&self) -> Option<VoiceComposerPreview> {
        None
    }
    /// How long since the user last pressed a key, scrolled, or pasted, or
    /// `None` when they have not interacted yet.
    ///
    /// Distinct from [`time_since_activity`], which tracks provider output:
    /// typing into an idle session produces no stream events, so only this can
    /// tell "actively composing" from "sitting untouched".
    fn time_since_user_interaction(&self) -> Option<Duration> {
        None
    }
    /// Distinct learned-keybinding nudge shown in its own pop-out color, e.g.
    /// "you usually do X the slow way, press <key>". Separate from
    /// [`status_notice`] so the UI can style it differently.
    fn learn_hint(&self) -> Option<String> {
        None
    }
    /// Inline hotkey feedback: "you just pressed X → does Y" for rarely-used
    /// known chords, or "X isn't bound · nearest ..." for unknown chords.
    fn hotkey_feedback(&self) -> Option<String> {
        None
    }
    /// First-use experimental feature warning for the currently active operation.
    fn active_experimental_feature_notice(&self) -> Option<String> {
        None
    }
    /// Whether a transient remote startup phase is active and should keep redraws responsive.
    fn remote_startup_phase_active(&self) -> bool;
    /// Whether mouse-wheel smoothing has queued lines to animate.
    fn has_pending_mouse_scroll_animation(&self) -> bool {
        false
    }
    /// Whether the paced stream buffer still holds text that later ticks will
    /// reveal. While streamed text sits on screen with no backlog (e.g. the
    /// model is thinking or running a tool after emitting text), nothing in the
    /// transcript changes per tick, so the animation cadence is pure waste.
    /// Defaults to true so state impls that do not track a backlog keep the
    /// conservative fast cadence.
    fn stream_reveal_pending(&self) -> bool {
        true
    }
    /// Optional configured keybinding label for external dictation.
    fn dictation_key_label(&self) -> Option<String>;
    /// Label of the `scroll_to_bottom` chord shown in the "Jump to bottom"
    /// pill, or `None` when the action is unbound.
    fn jump_to_bottom_key_label(&self) -> Option<String> {
        None
    }
    /// Time since app started (for startup animations)
    fn animation_elapsed(&self) -> f32;
    /// Time remaining until rate limit resets (if rate limited)
    fn rate_limit_remaining(&self) -> Option<Duration>;
    /// Whether queue mode is enabled (true = wait, false = immediate)
    fn queue_mode(&self) -> bool;
    /// Whether the next normal prompt will be routed into a new headed session.
    fn next_prompt_new_session_armed(&self) -> bool {
        false
    }
    /// Whether there is a stashed input (saved via Ctrl+S)
    fn has_stashed_input(&self) -> bool;
    /// Context info (what's loaded in context window - static + dynamic)
    fn context_info(&self) -> crate::prompt::ContextInfo;
    /// Authoritative, freshness-tagged context snapshot used by widgets.
    fn context_snapshot(&self) -> ContextSnapshot {
        let info = self.context_info();
        ContextSnapshot {
            info: (info.total_chars > 0).then_some(info),
            revision: 0,
            fresh: true,
        }
    }
    /// Context window limit in tokens (if known)
    fn context_limit(&self) -> Option<usize>;
    super::panel_state::panel_methods!();
}
