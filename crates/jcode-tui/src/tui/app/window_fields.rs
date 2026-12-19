// Purpose: Declare the per-client picker, input, shortcut, focus and overlay fields of App.
// Invariants: Pass all fields through the session declaration without changing types, visibility or initialization requirements.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── crates/jcode-tui/src/tui/account_picker.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/state.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/commit_log.rs
// ├── crates/jcode-tui/src/tui/app/debug.rs
// ├── crates/jcode-tui/src/tui/app/dictation.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/usage.rs
// ├── crates/jcode-tui/src/tui/app/idle_heap_release.rs
// ├── crates/jcode-tui/src/tui/app/idle_hibernation.rs
// ├── crates/jcode-tui/src/tui/app/input/terminal_replies.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/input_selection/state.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/state.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/recovery_state.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge/state.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset/state.rs
// ├── crates/jcode-tui/src/tui/app/voice_input.rs
// ├── crates/jcode-tui/src/tui/app/window_account/pending.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/login_picker.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// └── crates/jcode-tui/src/tui/workspace_client.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/app.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
macro_rules! define_app {
    () => {
        session_fields::define_app! {
            // Passive inline UI (informational blocks shown above input).
            inline_view_state: Option<super::InlineViewState>,
            // Interactive model/provider picker
            inline_interactive_state: Option<super::InlineInteractiveState>,
            // Cached model picker entries. Building these can require hydrating large provider catalogs.
            model_picker_cache: Option<ModelPickerCache>,
            model_picker_catalog_revision: u64,
            // Short-lived provider boost after login so newly authenticated models surface in /models.
            recent_authenticated_provider: Option<(String, Instant)>,
            /// A successful login/import has invalidated the catalog, but the refreshed
            /// provider snapshot has not reached this client yet. While set, `/model`
            /// shows a loading state instead of reusing the pre-login catalog.
            auth_catalog_refresh_pending: bool,
            pending_model_picker_load: Option<PendingModelPickerLoad>,
            model_picker_load_request_id: u64,
            // Pending model switch from picker (for remote mode async processing)
            pending_model_switch: Option<String>,
            pending_route_selection: Option<crate::provider::RouteSelection>,
            pending_automatic_failover_route: Option<crate::provider::RouteSelection>,
            pending_automatic_failover_request_id: Option<u64>,
            pending_automatic_failover_started: Option<Instant>,
            // Carry the picker's reasoning effort through remote model switches so
            // the server does not fall back to its configured default (#427).
            pending_reasoning_effort: Option<String>,
            // Companion SetReasoningEffort forwarded right after a model-picker switch:
            // suppress the separate "✓ Reasoning effort → ..." transcript line since
            // the model switch already confirmed the selection.
            suppress_next_reasoning_effort_message: bool,
            // Remote SetModel has been sent but ModelChanged has not arrived yet. User
            // prompts submitted in this window are held so the first request cannot race
            // the model switch and use stale provider/model state.
            remote_model_switch_in_flight: bool,
            pending_prompt_after_model_switch: Option<input::PreparedInput>,
            // A manually submitted prompt that arrived before the remote session's
            // bootstrap History payload was applied. Submitting in that window is racy:
            // the locally-echoed user message is wiped by the `session_changed`
            // `clear_display_messages()` in the History handler (the prompt "vanishes"
            // while the server still streams a reply). Hold it until history loads and
            // let `process_remote_followups` dispatch it, exactly like a staged startup
            // prompt.
            pending_prompt_before_history: Option<input::PreparedInput>,
            /// User echo for a headed fork prompt sent before bootstrap History arrives.
            /// History replaces the transcript, so the echo must be applied afterwards.
            pending_startup_prompt_echo: Option<String>,
            // Pending account switch from inline picker (for remote mode async processing)
            pending_account_picker_action: Option<crate::tui::AccountPickerAction>,
            /// Account this window uses per provider family ("claude" | "openai"),
            /// from History / SessionAccountChanged (remote) or the local pin.
            window_accounts: Vec<crate::protocol::SessionAccountInfo>,
            /// Per-window same-provider failover override (`None` = config default).
            window_account_failover: Option<bool>,
            /// Account requests sent to the server, applied only once the server
            /// answers that request id with Done (an Error leaves the window as is).
            pending_account_requests: std::collections::HashMap<u64, window_account::PendingAccountRequest>,
            /// Last sent account switch, used only as the cycle cursor until acknowledged.
            pending_account_switch_target: Option<crate::tui::AccountPickerAction>,
            // Keybindings for model switching
            model_switch_keys: ModelSwitchKeys,
            // Keybindings for effort switching
            effort_switch_keys: super::keybind::EffortSwitchKeys,
            speed_switch_keys: super::keybind::SpeedSwitchKeys,
            // Keybindings for scrolling
            scroll_keys: ScrollKeys,
            // Keybinding for centered-mode toggle
            centered_toggle_keys: CenteredToggleKeys,
            // Configurable pane / mode toggle keybindings
            toggle_keys: super::keybind::ToggleKeys,
            // Keybindings for Niri-style workspace navigation
            workspace_navigation_keys: WorkspaceNavigationKeys,
            // Optional configured keybinding for external dictation
            dictation_key: OptionalBinding,
            // Optional configured keybinding for spawning a fresh session in a new terminal
            new_terminal_key: OptionalBinding,
            // Optional configured keybinding for opening the /resume session picker
            open_resume_key: OptionalBinding,
            // Keybinding that starts/stops built-in voice input (Ctrl+Space default)
            voice_input_key: OptionalBinding,
            // Active built-in voice input (Nari streaming), if recording or finishing
            voice_input: Option<voice_input::VoiceInput>,
            // Last voice key press, to tell a held key's auto-repeat from a new press
            voice_input_last_press: Option<Instant>,
            // Push-to-talk captured outside this client (`jcode companion`), with the
            // time it was last updated so a vanished sender cannot leave it stuck.
            external_voice: Option<(crate::protocol::VoiceActivity, Instant)>,
            // Optional configured keybinding for accepting the post-error fallback offer
            fallback_switch_key: OptionalBinding,
            // Config reload generation the keybinding snapshot above was parsed at.
            // Polled on idle ticks so config.toml keybinding edits hot-reload
            // without a restart.
            keybindings_config_generation: u64,
            // Active external dictation session, if one is running
            dictation_session: Option<dictation::ActiveDictation>,
            // Whether an external dictation command is currently running
            dictation_in_flight: bool,
            // Ownership token for the current dictation request.
            dictation_request_id: Option<String>,
            // Session that owned the current dictation request when it was started.
            dictation_target_session_id: Option<String>,
            // Keep the current chat viewport while typing instead of snapping to bottom.
            typing_scroll_lock: bool,
            // Scroll bookmark: stashed scroll position for quick teleport back
            scroll_bookmark: Option<usize>,
            // Stashed input: saved via Ctrl+S for later retrieval
            stashed_input: Option<input_images::InputUndoSnapshot>,
            // Undo history for in-progress input editing (Ctrl+Z)
            input_undo_stack: Vec<input_images::InputUndoSnapshot>,
            /// Attachment count at each `input_undo_stack` entry (same length), so
            /// undo also detaches images pasted after that snapshot.
            input_undo_image_counts: Vec<usize>,
            /// Attachments discarded by each Ctrl+C draft clear, keyed by the undo
            /// depth of that clear's snapshot, so Ctrl+Z restores images with text.
            cleared_draft_images: Vec<(usize, Vec<(String, String)>)>,
            /// Anchor (byte offset into `input`) of the editable composer selection;
            /// the other end is `cursor_pos`. `None` means no selection.
            input_selection_anchor: Option<input_selection::InputSelectionAnchor>,
            /// Derives double/triple clicks for word/line selection in the composer.
            input_selection_clicks: input_selection::ClickCounter,
            input_typing_undo: Option<(Instant, usize)>,
            terminal_reply_filter: input::terminal_replies::OscColorReplyFilter,
            // Ctrl+Up's draft, restored when Down passes the newest history entry.
            history_draft: Option<input_images::InputUndoSnapshot>,
            // Short-lived notice for status feedback (model switch, cycle diff mode, etc.)
            status_notice: Option<(String, Instant)>,
            // Distinct learned-keybinding nudge ("you keep doing X the slow way, press
            // <key>"). Rendered in its own pop-out color, separate from status_notice,
            // and shown at most once per session.
            learn_hint: Option<(String, Instant)>,
            // Whether a learned-keybinding nudge has already been surfaced this session.
            learn_hint_shown_this_session: bool,
            terminal_setup_hint_shown_this_session: bool,
            // Whether the swarm-config-is-a-prompt hint has been surfaced this session.
            swarm_hint_shown_this_session: bool,
            subscribe_nudge: subscribe_nudge::SubscribeNudgeState,
            // Inline hotkey feedback: "pressed X → does Y" for rare known chords or
            // "X isn't bound · nearest: ..." for unknown; same slot as learn_hint.
            hotkey_feedback: Option<(String, Instant)>,
            // Lazily-loaded persisted per-action hotkey usage counters.
            hotkey_usage: Option<hotkey_feedback::HotkeyUsageState>,
            // Per-chord counts of unknown-hotkey notices shown this session.
            unknown_hotkey_seen: std::collections::HashMap<String, u32>,
            // When the last unknown-hotkey notice was shown, for rate limiting.
            last_unknown_hotkey_notice: Option<Instant>,
            // Persistent startup notice card (e.g. launch-hotkeys / welcome tip) shown on
            // the idle screen of a fresh session. Stashed so it can be re-applied after
            // the remote History bootstrap clears the transcript for a brand-new session,
            // which otherwise makes the card flash for a moment and disappear.
            pending_startup_notice: Option<(String, String)>,
            // Experimental feature warnings already shown in this session.
            experimental_feature_warnings_seen: HashSet<String>,
            // Active first-use experimental warning for the currently running tool.
            active_experimental_feature_notice: Option<String>,
            // Message to interleave during processing (set via Ctrl+Enter in queue mode)
            interleave_message: Option<String>,
            // Image attachments associated with the staged interleave message.
            interleave_images: Vec<(String, String)>,
            // Message sent as soft interrupt but not yet injected (shown in queue preview until injected)
            pending_soft_interrupts: Vec<String>,
            pending_soft_interrupt_images: Vec<(String, Vec<(String, String)>)>,
            // Soft interrupts written to the socket but not yet acknowledged by the server.
            pending_soft_interrupt_requests: Vec<(u64, String)>,
            // Every soft interrupt still shown as pending, by request id. Unlike the
            // list above this survives the ack, so recovery can name them to the server.
            sent_soft_interrupts: Vec<(u64, String)>,
            // In-flight by-id cancel used to recover stranded soft interrupts.
            soft_interrupt_recovery: Option<remote::queue_recovery::SoftInterruptRecovery>,
            // Whether the current remote turn should trigger autoreview after completion.
            autoreview_after_current_turn: bool,
            // Whether the current remote turn should trigger autojudge after completion.
            autojudge_after_current_turn: bool,
            // Startup message to preload into the next spawned split window.
            pending_split_startup_message: Option<String>,
            // Parent/original session that feedback flows should report back to after a split launch.
            pending_split_parent_session_id: Option<String>,
            // Startup user prompt to auto-submit in the next spawned split window.
            pending_split_prompt: Option<PendingSplitPrompt>,
            // Optional model override to apply before opening the next spawned split window.
            pending_split_model_override: Option<String>,
            // Optional provider key override to persist into the next spawned split window.
            pending_split_provider_key_override: Option<String>,
            // Human-friendly label for the next spawned split window flow.
            pending_split_label: Option<String>,
            // Timestamp for showing a temporary client-side running state while a split launch is in flight.
            pending_split_started_at: Option<Instant>,
            // Ask the remote followup loop to issue a split request once idle.
            pending_split_request: bool,
            // Ask the followup loop to issue a transfer request once idle.
            pending_transfer_request: bool,
            // Local transfer preparation currently running in the background.
            pending_local_transfer: Option<PendingLocalTransfer>,
            // Queue mode: if true, Enter during processing queues; if false, Enter queues to send next
            // Toggle with Ctrl+Tab or Ctrl+T
            queue_mode: bool,
            // Automatically reload the remote server when a newer server binary is detected.
            auto_server_reload: bool,
            // After an interrupt, wait one redraw before auto-dispatching queued followups so
            // the queued preview can render in the interrupted state first.
            pending_queued_dispatch: bool,
            // Tab completion state: (base_input, suggestion_index)
            // base_input is the original input before cycling, suggestion_index is current position
            tab_completion_state: Option<(String, usize)>,
            // Selected row in the visible command suggestion list.
            command_suggestion_selected: usize,
            // Time when app started (for startup animations)
            app_started: Instant,
            // Whether the client terminal currently has focus. When the terminal window
            // or tab is backgrounded (FocusLost), decorative animations and periodic
            // idle redraws are paused so a swarm of background sessions does not burn
            // CPU animating screens nobody is looking at. Defaults to true because not
            // every terminal reports focus events.
            client_focused: bool,
            // Whether a focus report or an input event has confirmed `client_focused`
            // since this process started. Until then focus is only presumed; see
            // `expire_presumed_focus`.
            client_focus_confirmed: bool,
            // Optional client runtime memory logger for low-overhead attribution journaling.
            runtime_memory_log: Option<RuntimeMemoryLogController>,
            // Once-per-idle-period retained-heap trim state (see idle_heap_release.rs).
            idle_heap_release: idle_heap_release::IdleHeapRelease,
            idle_hibernation: idle_hibernation::IdleHibernation,
            // Binary modification time when client started (for smart reload detection)
            client_binary_mtime: Option<std::time::SystemTime>,
            // Rate limit state: when rate limit resets (if rate limited)
            rate_limit_reset: Option<Instant>,
            // Automatic quota resumes reserved for the current local logical turn.
            local_usage_limit_resume_attempts: u8,
            // When the server last reported a credential change (login, account
            // switch, credential file edit). A limit error for a turn sent before this
            // belongs to the previous account and must not hold the turn.
            credentials_changed_at: Option<Instant>,
            // `rate_limit_reset` value that an account change pulled forward, so the
            // resend tick does not also claim "Rate limit reset".
            account_change_resend_at: Option<Instant>,
            // Message being sent when rate limit hit (to auto-retry in remote mode)
            rate_limit_pending_message: Option<PendingRemoteMessage>,
            // Consecutive turn errors that classify as credential/auth failures.
            // Reset on turn success or auth change; drives the credential-failure
            // circuit breaker that halts automatic resends (see
            // CREDENTIAL_FAILURE_BREAKER_THRESHOLD).
            consecutive_credential_failures: u32,
            // Last turn-level stream error (used by /fix to choose recovery actions)
            last_stream_error: Option<String>,
            // Raw text of the most recent user prompt that started a turn. Restored to the
            // input box if the turn fails (e.g. "token refresh needed") so the user does not
            // lose what they typed and can resend after recovering.
            last_submitted_input: Option<String>,
            last_submitted_draft: Option<(Option<u64>, input::PreparedInput)>,
            // Prompt restored after a turn error, withdrawn if the server later resumes
            // that turn (e.g. after a reload) so it does not linger in the input line.
            restored_failed_input: Option<String>,
            // Store reload info to pass to agent after reconnection (remote mode)
            reload_info: Vec<String>,
            debug_trace: DebugTrace,
            // Incremental markdown renderer for streaming text (uses RefCell for interior mutability)
            streaming_md_renderer: RefCell<IncrementalMarkdownRenderer>,
            /// Ambient mode system prompt override (when running as visible ambient cycle)
            ambient_system_prompt: Option<String>,
            /// Pending login flow: if set, next input is intercepted as OAuth code or API key
            pending_login: Option<PendingLogin>,
            remote_login: Option<auth_remote::RemoteLogin>,
            remote_login_onboarding: auth_remote::Onboarding,
            /// Pending account picker follow-up input (new label or setting value)
            pending_account_input: Option<auth::PendingAccountInput>,
            /// Pending SSH remote target prompt. Stores the friendly remote name.
            pending_ssh_remote_name: Option<String>,
            /// One-shot flag: force the next paint to clear the terminal first.
            /// Needed after native terminal scrolls mutate the screen outside ratatui's diff model.
            force_full_redraw: bool,
            /// One-shot flag: force the next paint to re-emit every cell by invalidating
            /// ratatui's previous buffer, without an intermediate ED2 clear escape.
            /// Chat scrolling uses this to clear wide-grapheme ghosts (ratatui #2357)
            /// without the clear-then-repaint flicker around kitty image placeholders
            /// (issue #404).
            force_full_repaint: bool,
            /// Last mouse scroll event timestamp (for trackpad velocity detection)
            last_mouse_scroll: Option<Instant>,
            /// Active smooth-scroll target for queued mouse-wheel motion.
            mouse_scroll_target: Option<MouseScrollTarget>,
            /// Remaining queued mouse-wheel lines. Positive = down, negative = up.
            mouse_scroll_queue: i16,
            jump_to_bottom_mouse_down: bool,
            /// Absolute paths edited by the agent's edit-style tool calls, derived
            /// from `display_messages` and cached by `display_messages_version`.
            agent_edited_cache: std::cell::RefCell<
                Option<(
                    u64,
                    std::sync::Arc<std::collections::HashSet<std::path::PathBuf>>,
                )>,
            >,
            /// Scroll offset for changelog overlay (None = not visible)
            changelog_scroll: Option<usize>,
            help_scroll: Option<usize>,
            model_status_scroll: Option<usize>,
            model_status_content: String,
            /// Commit log overlay (None = not visible)
            commit_log_overlay: Option<commit_log::CommitLogOverlay>,
            /// Session picker overlay (None = not visible)
            session_picker_overlay: Option<RefCell<super::session_picker::SessionPicker>>,
            session_picker_mode: SessionPickerMode,
            pending_session_picker_load: Option<PendingSessionPickerLoad>,
            catchup_return_stack: Vec<String>,
            pending_catchup_resume: Option<PendingCatchupResume>,
            in_flight_catchup_resume: Option<PendingCatchupResume>,
            /// Login picker overlay (None = not visible)
            login_picker_overlay: Option<RefCell<super::login_picker::LoginPicker>>,
            /// Account picker overlay (None = not visible)
            account_picker_overlay: Option<RefCell<super::account_picker::AccountPicker>>,
            /// `/mcp` or `/skills` dialog (None = not visible)
            dialog: Option<super::dialog::Dialog>,
            /// Request id of the in-flight `mcp` runtime command.
            mcp_request_id: Option<u64>,
            /// Profile command replies are control traffic, never turn completion.
            agent_profile_request_ids: std::collections::HashSet<u64>,
            agent_profile_picker_request_id: Option<u64>,
            agent_profile_ui: agent_profiles::AgentProfileUi,
            /// Whether this client already asked about new project MCP servers.
            mcp_approval_checked: bool,
            /// Usage overlay (None = not visible)
            usage_overlay: Option<RefCell<super::usage_overlay::UsageOverlay>>,
            /// Whether a usage refresh request is currently in flight.
            usage_report_refreshing: bool,
            /// Provider query from `/usage <provider>`; None shows every provider.
            usage_provider_filter: Option<String>,
            usage_reset: usage_reset::ResetState,
            /// Whether a `/productivity` report generation is currently in flight.
            productivity_refreshing: bool,
            /// Last time the passive overnight progress card polled its run files.
            last_overnight_card_refresh: Option<Instant>,
            /// Per-client Niri-style workspace navigation state. Previously a process
            /// global; now owned per App instance.
            workspace_client: super::workspace_client::WorkspaceClientState,
            /// Reverse prompt-history search overlay state (Ctrl+R). None = closed.
            prompt_history_search: Option<prompt_history::PromptHistorySearchState>,
            /// Active session's independent prompt journal (oldest first, deduped).
            persisted_prompt_history: Option<Vec<String>>,
            prompt_history_scope: prompt_history::PromptHistoryScope,
        }
    };
}
pub(super) use define_app;
