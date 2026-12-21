// Purpose: Attach remote identity, history, swarm and side pane state to the application declaration.
// Invariants: Keep session facts and image caches local to each App and place controls after pane state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment/state.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/state.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions/state.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/replay/facts.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/state.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/state.rs
// ├── crates/jcode-tui/src/tui/app/todo_completion.rs
// ├── crates/jcode-tui/src/tui/app/todos_remote_cache.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend/debug_events.rs
// ├── crates/jcode-tui/src/tui/backend/startup_accounts.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image.rs
// ├── crates/jcode-voice/src/speech.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
macro_rules! define_app {
    ($($window:tt)*) => {
        turn_fields::define_app! {
            // Debug socket broadcast channel (if enabled)
            debug_tx: Option<tokio::sync::broadcast::Sender<super::backend::DebugEvent>>,
            // Remote provider info (set when running in remote mode)
            remote_client_instance_id: String,
            claude_cli_controls: auth::claude_cli::Controls,
            pending_startup_accounts: Option<Arc<crate::tui::backend::StartupAccounts>>,
            remote_provider_name: Option<String>,
            remote_provider_model: Option<String>,
            remote_model_route: Option<crate::provider::RouteSelection>,
            /// Remote catalog revision used to await the post-login model snapshot.
            /// Saved-session facts supplied alongside an offline replay file.
            replay_facts: Option<replay::ReplayFacts>,
            /// Monotonic counter bumped each time the server pushes a fresh remote model
            /// catalog snapshot (`AvailableModelsUpdated`). The onboarding readiness
            /// validation uses this to wait for the post-login catalog refresh to land
            /// before capturing the model label, so it reports the freshly-selected
            /// model (e.g. gpt-5.5 after an OpenAI login) instead of the stale pre-login
            /// default.
            remote_model_catalog_generation: u64,
            /// Server-resolved billing identity for subscription and cost displays.
            remote_resolved_credential: Option<jcode_provider_core::ResolvedCredential>,
            /// A hosted inference confirmed this identity, not just a route preference.
            remote_serverless_account_confirmed: bool,
            remote_provider_oauth_email: Option<crate::protocol::ProviderOAuthEmail>,
            /// Daemon-selected saved account identity, independent of telemetry/email sharing.
            remote_provider_oauth_account_label: Option<String>,
            oauth_notice_displayed_at: Option<Instant>,
            /// Remote model/provider/context/effort/credential were seeded from the
            /// last launch's `remote_header_hint` and have not yet been confirmed by
            /// the server. Cleared (and re-derived) when History arrives.
            remote_session_facts_provisional: bool,
            remote_startup_phase: Option<RemoteStartupPhase>,
            remote_startup_phase_started: Option<Instant>,
            /// Local transcript rendered off-thread during a reload fast start, so
            /// the conversation appears without waiting for the server's History.
            /// Send GetModelCatalog once bootstrap History has arrived.
            model_catalog_after_history: bool,
            /// Legacy model selection when no startup account transaction was requested.
            pending_initial_model_spec: Option<String>,
            experience: experience::Survey,
            observation: client_observation::Observation,
            pending_startup_transcript: Option<std::sync::mpsc::Receiver<StartupTranscript>>,
            /// Fingerprint of the locally rendered startup transcript, delivered by
            /// the startup transcript thread before display conversion so the
            /// reconnect can advertise it as `history_base` in Subscribe.
            pending_history_base: Option<std::sync::mpsc::Receiver<(String, crate::protocol::HistoryBase)>>,
            /// The base advertised in the last Subscribe, plus the exact display
            /// prefix it describes, kept until History arrives so a delta History can
            /// be reconstructed even if the visible transcript changed meanwhile.
            advertised_history_base: Option<AdvertisedHistoryBase>,
            /// Unmodified startup transcript, kept only while a base is pending.
            startup_display_snapshot: Option<(
                String,
                Vec<DisplayMessage>,
                Vec<crate::session::RenderedImage>,
            )>,
            remote_reasoning_effort: Option<String>,
            // Outer Some means a request is pending. Inner None is a confirmed default.
            remote_effort_state: remote::effort::RemoteEffortState,
            remote_service_tier: Option<String>,
            remote_available_service_tiers: Option<Vec<String>>,
            remote_reported_service_tier: Option<(Option<String>, String)>,
            remote_service_tier_confirmation_pending: bool,
            remote_transport: Option<String>,
            remote_compaction_mode: Option<crate::config::CompactionMode>,
            remote_available_entries: Vec<String>,
            remote_model_options: Vec<crate::provider::ModelRoute>,
            pending_remote_model_refresh_snapshot: Option<(Vec<String>, Vec<crate::provider::ModelRoute>)>,
            // A names-only live catalog update arrived; refetch full routes when `/model` is open.
            remote_model_routes_stale: bool,
            // Remote MCP servers and skills (set from server in remote mode)
            remote_mcp_servers: Vec<String>,
            remote_skills: Vec<String>,
            // Total session token usage (from server in remote mode)
            remote_total_tokens: Option<(u64, u64)>,
            // Detailed persisted token/cache usage totals (from server in remote mode)
            remote_token_usage_totals: Option<crate::protocol::TokenUsageTotals>,
            // Whether the remote session is canary/self-dev (from server)
            remote_is_canary: Option<bool>,
            // Remote server version (from server)
            remote_server_version: Option<String>,
            // Whether the remote server has a newer binary available
            remote_server_has_update: Option<bool>,
            // Auto-reload server when stale (set on first connect if server_has_update)
            pending_server_reload: bool,
            // Real session id captured from a History event whose payload we deferred
            // because of a server/runtime version mismatch. The deferral returns before
            // `remote_session_id` is assigned, so without stashing the id here the
            // subsequent client reload handoff has no session to resume and would
            // fabricate a bogus `ses_<ts>_<rand>` id, producing
            // "No session found matching ..." on the next launch (issue #328).
            pending_reload_session_id: Option<String>,
            // Defense-in-depth circuit breaker for issue #277: count how many times this
            // client has auto-reloaded the server. A healthy reload happens at most once
            // (afterwards the server is up to date), so repeated auto-reloads indicate a
            // false-positive "update available" loop. Past a small threshold we stop
            // auto-reloading and surface a message instead of flickering forever.
            server_auto_reload_attempts: u32,
            // Remote server short name (e.g., "running", "blazing")
            remote_server_short_name: Option<String>,
            // Remote server icon (e.g., "🔥", "🌫️")
            remote_server_icon: Option<String>,
            // Current message request ID (for remote mode - to match Done events)
            current_message_id: Option<u64>,
            // Whether running in remote mode
            is_remote: bool,
            runtime_mode: AppRuntimeMode,
            // Remote rewind/undo request waiting for the server's replacement History payload.
            pending_remote_rewind_notice: Option<PendingRemoteRewindNotice>,
            // Opaque server-owned SSH session navigation and child-creation state.
            ssh_sessions: remote::ssh_sessions::State,
            // History-recovery watchdog for the "stuck on loading session…" bug. When a
            // remote (re)connect never receives the bootstrap `History` event, every
            // prompt path is gated behind `has_loaded_history()` and the session is
            // permanently stuck on "loading session…" until the user runs `/restart`.
            // These track when the current connection began waiting for history and how
            // many times we have re-requested it, so the watchdog can re-issue
            // `GetHistory` a few times before giving up.
            remote_history_wait_started: Option<Instant>,
            remote_history_recovery_attempts: u32,
            remote_history_recovery_last_attempt: Option<Instant>,
            // Server was just spawned - allow initial connection retries in run_remote
            server_spawning: bool,
            // Whether running in replay mode (readonly playback of a saved session)
            pub is_replay: bool,
            // Suppress terminal title updates for off-screen/silent replay instances.
            suppress_terminal_title_updates: bool,
            /// Override for elapsed time during headless video replay.
            pub replay_elapsed_override: Option<Duration>,
            /// Sim-time at which processing started (video replay only)
            replay_processing_started_ms: Option<f64>,
            // Remember tool call ids that have appeared in the provider transcript
            tool_call_ids: HashSet<String>,
            // Remember tool call ids that already have outputs
            tool_result_ids: HashSet<String>,
            // Number of provider messages already indexed for missing tool-output repair
            tool_output_scan_index: usize,
            remote_session_id: Option<String>,
            accept_startup_pastes: bool,
            cloud_environment: cloud_environment::CloudEnvironment,
            jarvis_speech: Option<jcode_voice::speech::SpeechPlayer>,
            jarvis_listener: jarvis_listen::AlwaysListening,
            // All sessions on the server (remote mode only)
            remote_sessions: Vec<String>,
            remote_side_pane_images: Vec<crate::session::RenderedImage>,
            /// Cached image-set signature. Text-only transcript changes must not
            /// invalidate this because rebuilding it materializes every image payload.
            side_pane_images_signature_cache: std::cell::Cell<Option<(usize, u64)>>,
            // Swarm member status snapshots (remote mode only)
            remote_swarm_members: Vec<crate::protocol::SwarmMemberStatus>,
            /// When `remote_swarm_members` last arrived, so worker stopwatches can
            /// tick locally between server snapshots.
            remote_swarm_members_received_at: Option<std::time::Instant>,
            /// When each swarm agent last sent us a notification, keyed by sender, so
            /// notifications can show time since that agent's previous message.
            swarm_last_message_at: std::collections::HashMap<String, std::time::Instant>,
            /// Transcript index and contents of the newest file-activity row, so
            /// consecutive peer edits stack into it instead of adding rows.
            file_activity_stack: Option<(usize, Vec<remote_notifications::FileActivityEdit>)>,
            // Latest swarm plan snapshot (local or remote server event stream)
            swarm_plan_items: Vec<crate::plan::PlanItem>,
            swarm_plan_version: Option<u64>,
            swarm_plan_swarm_id: Option<String>,
            // Number of connected clients (remote mode only)
            remote_client_count: Option<usize>,
            // Build version tracking for auto-migration
            known_stable_version: Option<String>,
            // Last time we checked for stable version
            last_version_check: Option<Instant>,
            // Pending migration to new stable version
            pending_migration: Option<String>,
            // Session to resume on connect (remote mode)
            resume_session_id: Option<String>,
            // Exit code to use when quitting (for canary wrapper communication)
            requested_exit_code: Option<i32>,
            // Memory feature toggle for this session
            memory_enabled: bool,
            // Automatic end-of-turn review toggle for this session
            autoreview_enabled: bool,
            // Automatic end-of-turn judge toggle for this session
            autojudge_enabled: bool,
            // Last requested `/improve` or `/refactor` mode for this session.
            improve_mode: Option<ImproveMode>,
            // Persist a submitted loop-mode change at this session's turn boundary.
            pending_improve_mode_session: Option<String>,
            // Suppress duplicate memory injection messages for near-identical prompts.
            last_injected_memory_signature: Option<(String, Instant)>,
            // Swarm feature toggle for this session
            swarm_enabled: bool,
            // Debug-only: force the inline swarm gallery active (bypasses spawn-mode
            // and members-present gating) so visual tests can drive it deterministically.
            debug_force_inline_gallery: bool,
            // Currently selected agent index in the inline swarm panel (display order).
            swarm_panel_selected: usize,
            // Whether the inline swarm panel has keyboard focus (navigable list + detail).
            swarm_panel_focused: bool,
            // Whether the focused swarm panel owns the main transcript viewport.
            swarm_panel_full_page: bool,
            // Whether ↓ selected the footer's background tasks pill.
            task_pill_selected: bool,
            task_stop: tasks_dialog_stop::TaskStopState,
            // Parent session to return to after entering a swarm/background agent.
            swarm_navigation: swarm_navigation::SwarmNavigation,
            // Diff display mode (cycle with /diff)
            diff_mode: crate::config::DiffDisplayMode,
            // Center all content (from config)
            pub(crate) centered: bool,
            // Diagram display mode (from config)
            diagram_mode: crate::config::DiagramDisplayMode,
            // Whether the pinned diagram pane has focus
            diagram_focus: bool,
            // Selected diagram index in pinned mode (most recent = 0)
            diagram_index: usize,
            // Diagram scroll offsets in cells (only used when focused)
            diagram_scroll_x: i32,
            diagram_scroll_y: i32,
            // Diagram pane width ratio (percentage)
            diagram_pane_ratio: u8,
            // Animation state for smooth pane ratio transitions
            diagram_pane_ratio_from: u8,
            diagram_pane_ratio_target: u8,
            diagram_pane_anim_start: Option<Instant>,
            // Set once the user manually resizes the pane (drag or +/- keys), so the
            // adaptive image-width default stops overriding their explicit choice.
            diagram_pane_ratio_user_adjusted: bool,
            // Whether the pinned diagram pane is visible
            diagram_pane_enabled: bool,
            // Position of pinned diagram pane (side or top)
            diagram_pane_position: crate::config::DiagramPanePosition,
            // Diagram zoom percentage (100 = normal)
            diagram_zoom: u8,
            // Last diagram hash that was actually visible in the pinned pane.
            // Used to detect identity/layout changes that should reset back to fit.
            last_visible_diagram_hash: Option<u64>,
            // Whether the user is dragging the diagram pane border
            diagram_pane_dragging: bool,
            // Scroll offset for pinned diff pane
            diff_pane_scroll: usize,
            diff_pane_scroll_x: i32,
            side_panel_image_zoom_percent: u8,
            // Full-screen preview of a clicked panel image. Panel scroll/focus stay intact.
            panel_image_preview: Option<u64>,
            diff_pane_focus: bool,
            diff_pane_auto_scroll: bool,
            side_panel: crate::side_panel::SidePanelSnapshot,
            observe_mode_enabled: bool,
            observe_page_markdown: String,
            observe_page_updated_at_ms: u64,
            split_view_enabled: bool,
            split_view_markdown: String,
            split_view_updated_at_ms: u64,
            split_view_rendered_display_version: u64,
            split_view_rendered_streaming_hash: u64,
            todos_view_enabled: bool,
            todos_view_markdown: String,
            todos_view_updated_at_ms: u64,
            todos_view_rendered_hash: u64,
            /// Remote todo snapshot paired with its owning session. Never read SSH
            /// session IDs from laptop-local todo storage.
            remote_todos_payload: Option<(String, String)>,
            remote_todos_cache: std::cell::RefCell<Option<todos_view::remote_cache::RemoteTodoCache>>,
            remote_todos_requested_at: Option<Instant>,
            /// The connected server sends a todo snapshot on every change, so no
            /// periodic poll is needed. Learned from the snapshots themselves and
            /// cleared on reconnect, since the next server may be an older build.
            remote_todos_pushed: bool,
            /// Session with an active hosted lane. Keep redraw scheduling O(1).
            live_todo_worker_session: Option<String>,
            /// Hash of the todo payload rendered into the inline chat todo card, used
            /// to keep the card live-updating while it stays in the transcript.
            todo_card_rendered_hash: u64,
            /// Tracks the display-only full report for the current completed todo cycle.
            todo_completion_report: todo_completion::TodoCompletionReportState,
            /// JSON payload for the pinned todo band (display.pin_todos). `None` when
            /// the feature is off or the session has no todos. Refreshed on tick.
            /// The renderer wiring for these three fields is landing separately, so
            /// they are allowed to be unread until it does.
            #[allow(dead_code)]
            pinned_todos_payload: Option<String>,
            /// Lane bottleneck summary for the top of the pinned todo band.
            pinned_plan_balance_row: Option<String>,
            /// Hash of the todo payload behind `pinned_todos_payload`, used to skip
            /// re-serializing when nothing changed between ticks.
            #[allow(dead_code)]
            pinned_todos_rendered_hash: u64,
            /// Last time the pinned todo band re-read todos from disk (1s throttle).
            #[allow(dead_code)]
            pinned_todos_checked_at: Option<Instant>,
            /// User-expanded state for the pinned todo band's `+N more` row.
            pinned_todos_expanded: bool,
            /// Running and terminal background tasks shown beneath the pinned todo band.
            background_task_rows: Vec<crate::tui::BackgroundTaskRow>,
            /// Asynchronous, bounded queries of justrust's public live-status API.
            justrust_status: crate::tui::justrust_status::Poller,
            /// Tracks synchronous tool waiting vs thinking/editing time for the session.
            sync_wait_ratio: crate::tui::sync_wait_ratio::Tracker,
            last_side_panel_refresh: Option<Instant>,
            // Most recently persisted focus target for dictation routing.
            last_client_focus_recorded_at: Option<Instant>,
            last_client_focus_session_id: Option<String>,
            // Most recently focused side panel page, used to restore visibility when toggled off.
            last_side_panel_focus_id: Option<String>,
            // Side panel takes over the whole transcript column (Alt+M cycle: split -> fullscreen -> hidden).
            side_panel_fullscreen: bool,
            // User explicitly hid the side panel with the side-panel toggle key. While set, incoming snapshots may update
            // pages but must not reopen the panel by restoring focused_page_id.
            side_panel_user_hidden: bool,
            // True when the user explicitly hid the side panel (e.g. Alt+M) rather than
            // it being auto-hidden. This makes the hide "sticky" so transient image
            // repopulation (such as after a server reload/reconnect) does not re-reveal
            // a panel the user deliberately closed.
            side_panel_explicit_hidden: bool,
            // Pin read images to side pane
            pin_images: bool,
            // Inline transcript images render expanded (true) or as collapsed label
            // stubs (false). Toggled with Alt+Shift+I; persisted in UI preferences so
            // it survives restarts and session resumes.
            inline_images_visible: bool,
            // Per-image inline expand level (Fit/Large), keyed by image id. Cycled
            // by clicking the `expand` badge under an image. Absent ids are `Fit`.
            // `expanded_images_version` bumps on every change so the body/full prep
            // caches (which embed anchored images) invalidate exactly like the
            // `inline_images_visible` toggle does.
            expanded_images: std::collections::HashMap<u64, super::ui::inline_image_ui::ImageExpandLevel>,
            expanded_images_version: u64,
            // Auto-hide deadline for the pinned image side pane only.
            pinned_images_auto_hide_deadline: Option<Instant>,
            pinned_images_seen_count: usize,
            // Show a native terminal scrollbar in the chat viewport.
            chat_native_scrollbar: bool,
            // Show a native terminal scrollbar in the side panel.
            side_panel_native_scrollbar: bool,
            $($window)*
        }
    };
}
pub(super) use define_app;
