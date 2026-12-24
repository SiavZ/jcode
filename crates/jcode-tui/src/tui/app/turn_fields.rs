// Purpose: Declare App with the transcript, composer, active turn, recovery and onboarding fields.
// Invariants: Expand at the app module root and append session fields after the selection state without changing drop order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/power_inhibit.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-tui-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity.rs
// ├── crates/jcode-tui/src/tui/app/rewind/state.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_history_marker.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/timed_loop.rs
// ├── crates/jcode-tui/src/tui/app/update_sim.rs
// ├── crates/jcode-tui/src/tui/stream_buffer.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── ./crates/jcode-tui/src/tui/{app.rs} ./crates/jcode-tui/src/tui/app/{cloud_environment.rs, local.rs, remote.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_followups.rs, remote_header_hint.rs, remote_stall_guard_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_tests.rs, remote_tests_additional_tests.rs, session_fields.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_initial_state.rs} ./crates/jcode-tui/src/tui/app/local/{background.rs}
// ├── ./crates/jcode-tui/src/tui/app/local/{events.rs, usage.rs} ./crates/jcode-tui/src/tui/app/remote/{debug.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{disconnected.rs, dispatch.rs, effort.rs, input_dispatch.rs, key_handling.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{latency.rs, login_completion.rs, queue_recovery.rs, queued.rs, reconnect.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{reconnect_helpers_01.rs, retry.rs, server_event_handlers.rs, server_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_events_event_dispatch.rs, session_persistence.rs, ssh_sessions.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{ssh_sessions_tests.rs, terminal.rs, tick.rs, turn_identity_tests.rs, watchdog.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{workspace.rs} ./crates/jcode-tui/src/tui/app/remote/effort/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{restore.rs, send.rs, split.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{accounts.rs, client_commands.rs, enter.rs, key_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{model_commands.rs, planning_commands.rs, review_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{rewind.rs, session_commands.rs, tiers.rs, update.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/enter/{slash_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/key_events/{overlays.rs, shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/queue_recovery/{continuation.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, connect.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs, cache_miss.rs, catalog.rs, collaboration.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{control_replies.rs, errors.rs, history.rs, injections.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{model_changed.rs, notifications.rs, progress.rs, session.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{stream.rs, terminal.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{runtime_reload.rs, session.rs, transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs} ./crates/jcode-tui/src/tui/app/remote_followups/{idle_send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{reload.rs, swarm_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{remote_live_status.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{tool_stream_rollback.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs, overload_replay.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{restored_session_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{remote_events_reload_04.rs, remote_events_reload_05.rs, remote_failover_routes.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_recovery.rs, scroll_copy_03.rs, state_model_poke_03.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{swarm_plan_graph_inline.rs, todo_card.rs, window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{connection_header.rs, credential_breaker.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/{external_turns.rs, split_requests.rs, token_cost.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_05/{completion_gates.rs, ownership_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/{part_01.rs, spawn_restoration.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{picker_effort_routes.rs, speed_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/{reload_input_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{draft_undo.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{image_clicks.rs, image_draw.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{history_anchors.rs, scroll_momentum.rs, transcript_overlays.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{catalog_cache.rs, catalog_failures.rs, cerebras_login.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{login_activation.rs, model_routes_ui.rs, provider_labels.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_01/{provider_fixtures.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/part_02/{credential_fallback.rs, picker_providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_preview.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{pinned_layout.rs, todo_expansion.rs, todo_hit_testing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/voice_input/{voice_history.rs}
// └── ./crates/jcode-tui/src/tui/app/tests/window_accounts_local/{account_responses.rs}
macro_rules! define_app {
    ($($session:tt)*) => {
        pub struct App {
            provider: Arc<dyn Provider>,
            registry: Registry,
            skills: Arc<SkillRegistry>,
            mcp_manager: Arc<RwLock<McpManager>>,
            messages: Vec<Message>,
            session: Session,
            agent_models_global_scope: bool,
            pending_agent_model_request_id: Option<u64>,
            display_messages: Vec<DisplayMessage>,
            display_messages_version: u64,
            display_user_message_count: usize,
            display_edit_tool_message_count: usize,
            display_edit_line_counts: (usize, usize),
            terminal_title: RefCell<terminal_title::TerminalTitleState>,
            compacted_history_lazy: CompactedHistoryLazyState,
            recent_history_paging: state_ui_history_marker::RecentHistoryPagingState,
            /// When older compacted history has just been loaded, this anchors the
            /// viewport to the content the reader was looking at so the prepend does not
            /// visibly jump. Resolved into `scroll_offset` by the next render frame.
            pending_history_anchor: Option<HistoryScrollAnchor>,
            /// Set when a resize rewraps the transcript while the reader is paused in
            /// history. Holds the reading position in content coordinates (which
            /// message, which row inside it) captured against the pre-resize geometry,
            /// and is resolved against each new frame until the renderer reports that
            /// it applied it. See `jcode_tui_messages::anchor`.
            pending_resize_anchor: Option<PendingResizeAnchor>,
            input: String,
            reset_hint_seen: RefCell<Option<(String, Instant)>>,
            command_candidates_cache: RefCell<Option<CommandCandidatesCache>>,
            /// Per-input memo for `command_suggestions()`; see
            /// [`CommandSuggestionsCache`].
            command_suggestions_cache: RefCell<Option<CommandSuggestionsCache>>,
            /// Monotonic frame counter bounding the lifetime of
            /// `command_suggestions_cache` to a single frame.
            command_suggestions_epoch: std::cell::Cell<u64>,
            cursor_pos: usize,
            scroll_offset: usize,
            /// Pauses auto-scroll when user scrolls up during streaming
            auto_scroll_paused: bool,
            active_skill: Option<String>,
            is_processing: bool,
            // Live streaming/turn progress (text, per-turn tokens, TPS tracking).
            streaming: StreamingProgress,
            /// Keeps the machine awake while a turn is processing/streaming.
            power_inhibitor: crate::power_inhibit::PowerInhibitor,
            should_quit: bool,
            // Message queueing
            queued_messages: Vec<String>,
            // Unsent prompts a person typed; only those lift a lost tool approval.
            typed_prompts: Vec<String>,
            /// Images belonging to the next combined queued user turn, never the composer draft.
            queued_message_images: Vec<(String, String)>,
            /// Slash (`/...`) and shell (`!...`) commands queued with Ctrl+Enter while
            /// a turn was running. They run as real commands once the turn ends.
            queued_commands: Vec<String>,
            // Each command runs as an independent prompt with its own marker indices.
            queued_command_attachments: Vec<Vec<(String, String)>>,
            hidden_queued_system_messages: Vec<String>,
            // Upstream provider (e.g., which provider OpenRouter routed to)
            upstream_provider: Option<String>,
            // Display-only inference facts. Never write these back to the selection.
            serving_route: Option<serverless_serving::ServingRoute>,
            // Active stream connection type (websocket/https/etc.)
            connection_type: Option<String>,
            // Provider-supplied human-readable transport detail for the current stream
            status_detail: Option<String>,
            // Session-wide token + cache accounting (accumulated across all turns).
            token_accounting: TokenAccounting,
            // KV cache baseline tracking + per-turn miss attribution.
            kv_cache: KvCacheState,
            // Accumulated session cost + cached per-model pricing.
            cost: CostState,
            // Context limit tracking (for compaction warning)
            context_limit: u64,
            context_warning_shown: bool,
            // Context info (what's loaded in system prompt)
            context_info: crate::prompt::ContextInfo,
            // Monotonic revision for prompt/context-affecting state. Info widgets use this to avoid stale
            // cached context after compaction, prompt rebuilds, tool-definition refreshes, or message edits.
            context_revision: u64,
            // Track last streaming activity for "stale" detection
            last_stream_activity: Option<Instant>,
            // Wall-clock time when the last assistant response was completed/pushed
            last_response_at: Option<std::time::SystemTime>,
            // When the user last pressed a key, mouse-scrolled, or pasted.
            //
            // Distinct from `last_stream_activity`, which tracks *provider* output: a
            // user typing into an idle session produces no stream events at all, so that
            // field cannot tell "actively composing" from "sitting untouched". The redraw
            // scheduler needs the difference so it can keep the decorative animation out
            // of the way of keystrokes.
            last_user_interaction: Option<Instant>,
            // Provider has emitted MessageEnd, but the turn is still finalizing bookkeeping.
            stream_message_ended: bool,
            // A remote Done received while paced text is still buffered. The redraw
            // tick replays it after the backlog drains and one final live frame renders,
            // preventing Done from force-flushing a whole provider burst at once.
            deferred_stream_done_id: Option<u64>,
            deferred_stream_done_identity: Option<crate::protocol::TurnIdentity>,
            remote_turn_fence: remote::turn_identity::TurnFence,
            remote_queue_retry_not_before: Option<Instant>,
            // Server-reported processing snapshot captured from resume/history before live events arrive.
            remote_resume_activity: Option<RemoteResumeActivity>,
            // First tick at which a queued follow-up was observed sitting undispatched
            // while the client was idle. Drives the starvation watchdog that recovers a
            // stranded auto-poke continuation instead of spinning forever.
            queued_followup_starved_since: Option<Instant>,
            // Esc redirected the turn to a pending follow-up prompt. Remote servers
            // send Done before Interrupted, so the follow-up waits for Interrupted
            // (or this deadline) or the late Interrupted would clobber the new turn.
            remote_interrupt_ack_deadline: Option<Instant>,
            // Reload reconnect is waiting for server history before deciding whether to continue.
            pending_reload_reconnect_status: Option<PendingReloadReconnectStatus>,
            // Keep recovery identities after dispatch so delayed History cannot requeue
            // the same continuation. Reset only when a new server reload begins.
            scheduled_reload_recoveries: HashSet<(String, String)>,
            // A reload recovery continuation was queued. It must run as its own turn
            // so user follow-ups queued before the reload still wait for that turn to end.
            reload_recovery_dispatch_pending: bool,
            // Current status
            status: ProcessingStatus,
            // Subagent status (shown during Task tool execution)
            subagent_status: Option<String>,
            // Batch progress (shown during batch tool execution)
            batch_progress: Option<crate::bus::BatchProgress>,
            processing_started: Option<Instant>,
            // Start of the current live segment, retained across transport recovery.
            visible_turn_started: Option<Instant>,
            poke_timing: turn_timing::PokeTiming,
            // When the last API response completed (for cache TTL tracking)
            last_api_completed: Option<Instant>,
            // Provider/model that produced the last completed API response. A warm cache is only
            // meaningful for the same provider and model; switching either should make cache state cold.
            last_api_completed_provider: Option<String>,
            last_api_completed_model: Option<String>,
            // Input tokens from the last completed turn (for cache TTL display)
            last_turn_input_tokens: Option<u64>,
            // Pending turn to process (allows UI to redraw before processing starts)
            pending_turn: bool,
            // When armed by /poke, automatically continue prompting until todos are complete.
            auto_poke_incomplete_todos: bool,
            /// Whether auto-poke is on by default for this session (`features.auto_poke`).
            /// When true, finishing a poke cycle (all todos complete, or a turn with no
            /// todo list at all) must leave auto-poke armed for the next batch of work;
            /// otherwise the default-on feature would silently switch itself off after
            /// the first turn and never poke again. Explicit `/poke off` still wins.
            auto_poke_default_on: bool,
            /// Whether the current auto-poke cycle has already challenged an abrupt
            /// final confidence increase. Low or missing completion confidence keeps
            /// retrying, but a spike gets one dedicated independent-validation turn.
            todo_confidence_spike_challenged: bool,
            /// Whether this turn's deferred quality-check digest has already been
            /// delivered. The digest asks the model to verify weak points, so re-asking
            /// after it has done so would loop; one delivery per turn is the contract.
            todo_gate_digest_delivered: bool,
            /// How many completion-confidence gate nudges the current auto-poke cycle
            /// has sent. Without a budget, a model that stops updating its todos gets
            /// nudged on every turn forever, silently burning an API call per tick.
            todo_completion_gate_attempts: u8,
            /// Last session/todo/goal state challenged by the ownership gate. Repeating
            /// the same check cannot resolve an external blocker or stale assessment.
            last_todo_ownership_fingerprint: Option<String>,
            /// Whether the clean completion handoff has already requested a user-facing
            /// final response for the current todo cycle.
            todo_final_response_requested: bool,
            /// Todo state at the final-response handoff. Unchanged finished work must
            /// not re-enter quality gates on later turn-end or timer callbacks.
            final_response_todo_fingerprint: Option<String>,
            /// Last incomplete state and its bounded automatic continuation budget.
            last_auto_poke_fingerprint: Option<String>,
            auto_poke_attempts: u8,
            /// Open work for which another attached window owns continuation.
            peer_poke_fingerprint: Option<String>,
            /// Set when the current turn ended with a provider guardrail/refusal stop
            /// (ServerEvent::ProviderGuardrail). Consumed by the Done handler to
            /// update `consecutive_guardrail_stops`.
            turn_guardrail_stopped: bool,
            /// Consecutive turns that ended in a provider guardrail/refusal stop.
            /// Auto-poke and overnight poke must stop re-sending after a few of
            /// these: the same request refused once is almost always refused again,
            /// so blindly poking loops forever (observed live: one refused API call
            /// every ~7s until manually interrupted).
            consecutive_guardrail_stops: u8,
            // When armed by /overnight, automatically continue guarded follow-up turns until wake/wrap.
            timed_loop: Option<timed_loop::TimedLoop>,
            overnight_auto_poke: Option<OvernightAutoPokeState>,
            // Pending cross-provider resend after a failover warning/countdown.
            pending_provider_failover: Option<PendingProviderFailover>,
            /// Selection at dispatch, only for quota errors before the first inference.
            hosted_failover_source: Option<serverless_serving::Account>,
            /// Automatic targets attempted for the logical user turn, including held
            /// resends. Never reset this merely because a retry starts a new API call.
            automatic_failover_targets: Vec<AutomaticFailoverAttempt>,
            automatic_failover_stopped: bool,
            // Interactive "switch to next best model/method and resend" offer surfaced
            // after a provider turn error; accepted with a keypress.
            pending_fallback_offer: Option<PendingFallbackOffer>,
            // F2 is scoped to one failed request. Never mix it into the reload or user queues.
            local_resume: Option<serverless_recovery::LocalResume>,
            // Remote sessions: the failed turn payload staged by an accepted fallback
            // offer, dispatched once the server confirms the route switch.
            pending_fallback_resend: Option<FallbackResendPayload>,
            // Interactive "spawn a jcode agent to merge the diverged update" offer shown
            // after an update fails because the local checkout and upstream diverged.
            // Accepted with the same key as the fallback offer.
            pending_merge_offer: Option<PendingMergeOffer>,
            // Local session file write to flush once the first "sending" frame is visible.
            session_save_pending: bool,
            // Tool calls detected during streaming (shown in real-time with details)
            streaming_tool_calls: Vec<ToolCall>,
            // Assistant transcript messages committed during the current provider
            // attempt (at ToolStart boundaries). A RetryRollback removes exactly this
            // many trailing assistant messages; reset whenever a new API attempt's
            // output starts cleanly or the turn ends.
            attempt_committed_assistant_messages: usize,
            // Whether the in-flight remote send has streamed any output (text,
            // reasoning, or a tool call). Reset on each send. A turn that already
            // showed output is not held for a full overload resend, because the new
            // answer would be appended to the partial one.
            remote_turn_streamed_output: bool,
            // Provider continuation and local rewind state.
            provider_session_id: Option<String>,
            rewind_undo_snapshot: Option<LocalRewindUndoSnapshot>,
            rewind_ui: rewind::RewindUiState,
            cancel_requested: bool,
            // Quit confirmation: tracks when first Ctrl+C was pressed
            quit_pending: Option<Instant>,
            // Debounce redraw storms while the terminal is being resized.
            last_resize_redraw: Option<Instant>,
            // A throttled resize still needs one trailing geometry reset and repaint at
            // the final terminal dimensions.
            resize_redraw_pending: bool,
            // Cached MCP server names and tool counts (updated on connect/disconnect)
            mcp_server_names: Vec<(String, usize)>,
            // When the current connection phase (authenticating/connecting/waiting) began.
            // Reset on every phase change so the "suspiciously long" yellow status is
            // measured per-attempt instead of inheriting the whole-turn elapsed time
            // (which would immediately render yellow on later round-trips of a turn).
            connection_phase_started: Option<Instant>,
            // Semantic stream buffer for chunked output
            stream_buffer: StreamBuffer,
            // Track thinking start time for extended thinking display
            thinking_start: Option<Instant>,
            // Whether we've inserted the current turn's thought line
            thought_line_inserted: bool,
            // Buffer for accumulating thinking content during a thinking session
            thinking_buffer: String,
            // Whether the legacy single-line thought prefix was emitted this session
            thinking_prefix_emitted: bool,
            // Whether we are currently streaming reasoning (dim+italic) text
            reasoning_streaming: bool,
            // Incomplete trailing reasoning line awaiting a newline. Rendered live as the
            // streaming buffer's tail (dim+italic) so reasoning trickles in token-by-token;
            // promoted to a committed line once its newline arrives.
            reasoning_pending_line: String,
            // Byte length of the live partial-reasoning markup currently appended to
            // `streaming_text` (the rendered tail of `reasoning_pending_line`). Truncated
            // and re-appended on each delta so the in-progress line updates in place.
            reasoning_partial_len: usize,
            // Byte offset in `streaming_text` where the current reasoning block began
            // (recorded by `open_reasoning_region`). Used in `current` mode to slice the
            // closed reasoning block back out of the stream in place, keeping any answer
            // text that preceded it in order.
            reasoning_block_start: Option<usize>,
            // Reasoning traces anchored during the current turn (`current`
            // reasoning-display mode). Each entry tracks the display index plus the
            // transcript's wrapped-line total when it anchored, so stale traces can be
            // garbage-collected once they are provably scrolled off-screen (no visible
            // motion). All remaining traces are removed when the next user prompt is
            // submitted, keeping `current` mode ephemeral across turns without ever
            // moving a trace while it is visible.
            turn_reasoning_traces: Vec<TurnReasoningTrace>,
            // Hot-reload: if set, exec into new binary with this session ID (no rebuild)
            reload_requested: Option<String>,
            // Hot-rebuild: if set, do full git pull + cargo build + tests then exec
            rebuild_requested: Option<String>,
            // Update: if set, check for and download update from GitHub releases then exec
            update_requested: Option<String>,
            // Interactive background client maintenance action currently running
            background_client_action: Option<crate::bus::ClientMaintenanceAction>,
            // Reload the updated/rebuilt client once the current turn is idle
            pending_background_client_reload: Option<(String, crate::bus::ClientMaintenanceAction)>,
            // Restart: if set, exec into current binary with this session ID (no build)
            restart_requested: Option<String>,
            restart_local_requested: Option<String>,
            // Exit-mode idle hibernation: quit and leave a waiter that resumes this session
            hibernate_exit_requested: Option<String>,
            // `/cloud` or `/local` finished: reattach at the new location on quit.
            cloud_handoff_requested: Option<CloudHandoff>,
            // Running `/cloud` or `/local` job (wakes the machine, moves the session).
            cloud_job: Option<commands_cloud::CloudJob>,
            pending_cloud_handoff: Option<commands_cloud::PendingCloudHandoff>,
            // Request id of a ready handoff that already interrupted the running turn.
            cloud_interrupt_sent_for: Option<u64>,
            // Remote mode: the daemon turn must be cancelled for a ready handoff.
            cloud_remote_interrupt_pending: bool,
            cloud_recovery_context: Option<(String, String)>,
            cloud_recovery_auto_pending: bool,
            // One autonomous diagnosis per command/session per client lifetime. A
            // diagnosis must never become an endless failed-handoff/recovery loop.
            cloud_recovery_auto_attempted: std::collections::HashSet<(String, String)>,
            // Pasted content storage (displayed as placeholders, expanded on submit)
            pasted_contents: Vec<String>,
            // Image/video attachments use the same (media_type, base64_data) wire list.
            pending_images: Vec<(String, String)>,
            input_image_markers: input_images::InputImageMarkers,
            // Expanded prompt history (Alt+E) backfill: (transcript rows when the last
            // older-history load was requested, loads requested since the toggle).
            prompt_history_backfill: (Option<usize>, u8),
            // One-shot flag: the next submitted prompt is routed to a new headed session.
            route_next_prompt_to_new_session: bool,
            // Restore-time flag: auto-submit restored input after startup.
            submit_input_on_startup: bool,
            /// Debug guard: tracks the last reason the startup auto-submit was deferred
            /// so `process_remote_followups` logs each distinct blocker exactly once
            /// instead of spamming every tick. Used to debug headed-spawn prompts that
            /// appear "seen but never sent".
            startup_submit_deferred_reason: Option<&'static str>,
            /// One-shot/session-local preview of the first-run onboarding empty state.
            onboarding_preview_mode: bool,
            /// Whether an onboarding rehearsal is running (see `onboarding_sim.rs`):
            /// the real first-run flow, started as if this install were new.
            onboarding_sim: bool,
            /// Active time-based, non-destructive update experience preview.
            update_sim: Option<update_sim::UpdateSimulator>,
            /// Active guided first-run onboarding flow (model select -> continue ->
            /// transcript pick -> suggestions). `None` when not onboarding.
            onboarding_flow: Option<onboarding_flow::OnboardingFlow>,
            /// Shared cancellation guard for delayed post-login model catalog refreshes.
            /// Onboarding completion clears it so a late catalog result cannot override
            /// the model after the user has moved into a normal session.
            onboarding_auto_model_selection_active: Arc<AtomicBool>,
            /// Model last chosen by onboarding automation. A later catalog event may
            /// improve it only while the active model still matches this value.
            onboarding_auto_model_selection_baseline: Arc<std::sync::Mutex<Option<String>>>,
            /// One-shot guard: have we evaluated whether to auto-start the onboarding
            /// flow on startup yet? The fresh-install path logs in at the CLI before the
            /// TUI launches, so no in-TUI login event fires; this lets us still begin the
            /// flow once the TUI is ready and already authenticated.
            onboarding_startup_checked: bool,
            /// `Some(started_at)` between committing the login-import screen (Enter on
            /// the Yes/No list) and the async import resolving via `LoginCompleted`.
            /// While set, the onboarding welcome card shows an "Importing your
            /// logins..." progress state instead of the manual-login recovery copy, so
            /// the user isn't told to "log in again" right after choosing to import. The
            /// timestamp lets the onboarding tick watchdog recover the flow if the async
            /// `LoginCompleted` event never arrives (e.g. a wedged runtime), so the user
            /// can never be permanently stranded on the progress screen. `None` when no
            /// import is in flight.
            onboarding_import_in_progress: Option<Instant>,
            /// Set when a login import attempt failed (or imported nothing), so the
            /// onboarding recovery screen can explain what went wrong and give concrete
            /// next steps instead of the generic first-run "log in to get started" copy.
            /// `None` when there is no failure to report. Cleared when the user leaves
            /// the recovery screen (opens the picker) or onboarding advances.
            onboarding_import_error: Option<String>,
            /// The provider id we were importing/validating when onboarding failed, used
            /// to target the agent repair brief (`jcode auth-test --provider X`). `None`
            /// when unknown.
            onboarding_import_failed_provider: Option<String>,
            /// Pending first-run model-validation request for the new-session screen.
            /// In remote/client mode the live default model is reported by the server
            /// asynchronously, so we record that a validation is wanted and let the
            /// onboarding tick fire it once a concrete model id (not "unknown") is
            /// known. `None` means no validation is pending.
            onboarding_pending_model_validation: Option<onboarding_flow::OnboardingPendingValidation>,
            /// Prefetched result of the onboarding recent-project lookup. `None` means no
            /// prefetch was started; `Some(slot)` holds `None` while the background scan
            /// runs and `Some(result)` once it finished. Keeps the first-run "find bugs"
            /// action from blocking on a cold session-list disk scan.
            onboarding_recent_project_prefetch:
                Option<std::sync::Arc<std::sync::Mutex<Option<Option<std::path::PathBuf>>>>>,
            // Inline UI state for copy badges ([Alt] [⇧] [S])
            copy_badge_ui: CopyBadgeUiState,
            // Modal in-app selection/copy state for the chat viewport.
            copy_selection_mode: bool,
            copy_selection_anchor: Option<crate::tui::CopySelectionPoint>,
            copy_selection_cursor: Option<crate::tui::CopySelectionPoint>,
            copy_selection_pending_anchor: Option<crate::tui::CopySelectionPoint>,
            copy_selection_dragging: bool,
            copy_selection_goal_column: Option<usize>,
            /// While drag-selecting with the mouse held at the top/bottom edge of a pane,
            /// keep auto-scrolling on every tick (browser-style) until the drag leaves the
            /// edge or ends. Stores the pane and whether to scroll upward.
            copy_selection_edge_autoscroll: Option<(crate::tui::CopySelectionPane, bool)>,
            /// Temporary composer viewport while dragging, independent of the caret.
            input_selection_scroll: Option<usize>,
            $($session)*
        }
    };
}
pub(super) use define_app;
