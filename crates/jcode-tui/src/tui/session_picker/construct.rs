// Purpose: Initialize flat, grouped or still-loading pickers and activate source, catch-up or live filters.
// Invariants: Build crash membership from the backing inventory and refresh presence before rebuilding populated lists.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_selection_intent_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/refresh_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/resume_canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/scrolling.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_keys.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/search_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/startup_benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;

impl SessionPicker {
    pub fn new(sessions: Vec<SessionInfo>) -> Self {
        let hidden_test_count = sessions.iter().filter(|s| s.is_debug).count();

        let crashed_sessions = crashed_sessions_from_all_sessions(&sessions);
        let crashed_session_ids: HashSet<String> =
            crashed_sessions.as_ref().map_or_else(HashSet::new, |info| {
                info.session_ids.iter().cloned().collect()
            });

        let mut picker = Self {
            items: Vec::new(),
            visible_sessions: Vec::new(),
            all_sessions: sessions,
            all_server_groups: Vec::new(),
            all_orphan_sessions: Vec::new(),
            item_to_session: Vec::new(),
            list_state: ListState::default(),
            scroll_offset: 0,
            preview_max_scroll: 0,
            auto_scroll_preview: true,
            crashed_sessions,
            crashed_session_ids,
            last_list_area: None,
            last_preview_area: None,
            reserved_panel_area: None,
            show_test_sessions: false,
            show_spawned_sessions: false,
            filter_mode: SessionFilterMode::All,
            search_query: String::new(),
            search_active: false,
            copy_notice: None,
            hidden_test_count,
            focus: PaneFocus::Sessions,
            selected_session_ids: HashSet::new(),
            last_mouse_scroll: None,
            cached_search_query: String::new(),
            search_edit_pending: false,
            cached_search_refs: Vec::new(),
            transcript_search: Default::default(),
            search_selection: Default::default(),
            pending_search_submission: None,
            loading_message: None,
            cloud_warning: None,
            resume_latency: Default::default(),
            latency_transcript_rendered: false,
            pending_preview_load: None,
            preview_shown_id: None,
            preview_hold: None,
            pending_workspace_load: None,
            preview_load_failures: HashSet::new(),
            preview_extras: HashMap::new(),
            onboarding_banner: None,
            onboarding_action: None,
            preview_cache: None,
            preview_reuse: Default::default(),
            preview_fingerprints: Default::default(),
            current_dir: None,
            current_repo: None,
            same_project_cache: RefCell::new(HashMap::new()),
            filter_mode_user_chosen: false,
            user_selection_intent: false,
            live_presence: std::collections::HashMap::new(),
            recent_window_closures: HashMap::new(),
            live_presence_refreshed_at: None,
            cloud_presence: Default::default(),
            current_session_id: None,
            pending_claude_takeover: None,
        };
        picker.refresh_live_presence();
        picker.rebuild_items();
        picker
    }

    /// Create a lightweight picker that can render immediately while sessions
    /// are scanned in the background.
    pub fn loading() -> Self {
        Self {
            items: Vec::new(),
            visible_sessions: Vec::new(),
            all_sessions: Vec::new(),
            all_server_groups: Vec::new(),
            all_orphan_sessions: Vec::new(),
            item_to_session: Vec::new(),
            list_state: ListState::default(),
            scroll_offset: 0,
            preview_max_scroll: 0,
            auto_scroll_preview: true,
            crashed_sessions: None,
            crashed_session_ids: HashSet::new(),
            last_list_area: None,
            last_preview_area: None,
            reserved_panel_area: None,
            show_test_sessions: false,
            show_spawned_sessions: false,
            filter_mode: SessionFilterMode::All,
            search_query: String::new(),
            search_active: false,
            copy_notice: None,
            hidden_test_count: 0,
            focus: PaneFocus::Sessions,
            selected_session_ids: HashSet::new(),
            last_mouse_scroll: None,
            cached_search_query: String::new(),
            search_edit_pending: false,
            cached_search_refs: Vec::new(),
            transcript_search: Default::default(),
            search_selection: Default::default(),
            pending_search_submission: None,
            loading_message: Some("Loading sessions…".to_string()),
            cloud_warning: None,
            resume_latency: Default::default(),
            latency_transcript_rendered: false,
            pending_preview_load: None,
            preview_shown_id: None,
            preview_hold: None,
            pending_workspace_load: None,
            preview_load_failures: HashSet::new(),
            preview_extras: HashMap::new(),
            onboarding_banner: None,
            onboarding_action: None,
            preview_cache: None,
            preview_reuse: Default::default(),
            preview_fingerprints: Default::default(),
            current_dir: None,
            current_repo: None,
            same_project_cache: RefCell::new(HashMap::new()),
            filter_mode_user_chosen: false,
            user_selection_intent: false,
            live_presence: std::collections::HashMap::new(),
            recent_window_closures: HashMap::new(),
            live_presence_refreshed_at: None,
            cloud_presence: Default::default(),
            current_session_id: None,
            pending_claude_takeover: None,
        }
    }

    /// Create a picker with server grouping
    pub fn new_grouped(server_groups: Vec<ServerGroup>, orphan_sessions: Vec<SessionInfo>) -> Self {
        // Count totals before filtering
        let _total_session_count: usize = server_groups
            .iter()
            .map(|g| g.sessions.len())
            .sum::<usize>()
            + orphan_sessions.len();
        let hidden_test_count: usize = server_groups
            .iter()
            .flat_map(|g| g.sessions.iter())
            .chain(orphan_sessions.iter())
            .filter(|s| s.is_debug)
            .count();

        // Gather all sessions for crash detection
        let all_for_crash: Vec<SessionInfo> = server_groups
            .iter()
            .flat_map(|g| g.sessions.iter())
            .chain(orphan_sessions.iter())
            .cloned()
            .collect();
        let crashed_sessions = crashed_sessions_from_all_sessions(&all_for_crash);
        let crashed_session_ids: HashSet<String> =
            crashed_sessions.as_ref().map_or_else(HashSet::new, |info| {
                info.session_ids.iter().cloned().collect()
            });

        let (all_sessions, all_orphan_sessions) = if server_groups.is_empty() {
            (orphan_sessions, Vec::new())
        } else {
            (Vec::new(), orphan_sessions)
        };

        let mut picker = Self {
            items: Vec::new(),
            visible_sessions: Vec::new(),
            all_sessions,
            all_server_groups: server_groups,
            all_orphan_sessions,
            item_to_session: Vec::new(),
            list_state: ListState::default(),
            scroll_offset: 0,
            preview_max_scroll: 0,
            auto_scroll_preview: true,
            crashed_sessions,
            crashed_session_ids,
            last_list_area: None,
            last_preview_area: None,
            reserved_panel_area: None,
            show_test_sessions: false,
            show_spawned_sessions: false,
            filter_mode: SessionFilterMode::All,
            search_query: String::new(),
            search_active: false,
            copy_notice: None,
            hidden_test_count,
            focus: PaneFocus::Sessions,
            selected_session_ids: HashSet::new(),
            last_mouse_scroll: None,
            cached_search_query: String::new(),
            search_edit_pending: false,
            cached_search_refs: Vec::new(),
            transcript_search: Default::default(),
            search_selection: Default::default(),
            pending_search_submission: None,
            loading_message: None,
            cloud_warning: None,
            resume_latency: Default::default(),
            latency_transcript_rendered: false,
            pending_preview_load: None,
            preview_shown_id: None,
            preview_hold: None,
            pending_workspace_load: None,
            preview_load_failures: HashSet::new(),
            preview_extras: HashMap::new(),
            onboarding_banner: None,
            onboarding_action: None,
            preview_cache: None,
            preview_reuse: Default::default(),
            preview_fingerprints: Default::default(),
            current_dir: None,
            current_repo: None,
            same_project_cache: RefCell::new(HashMap::new()),
            filter_mode_user_chosen: false,
            user_selection_intent: false,
            live_presence: std::collections::HashMap::new(),
            recent_window_closures: HashMap::new(),
            live_presence_refreshed_at: None,
            cloud_presence: Default::default(),
            current_session_id: None,
            pending_claude_takeover: None,
        };
        picker.refresh_live_presence();
        picker.rebuild_items();
        picker
    }

    pub fn activate_catchup_filter(&mut self) {
        self.filter_mode = SessionFilterMode::CatchUp;
        self.rebuild_items();
    }

    /// Switch to the Active (live sessions) view: snapshot presence and filter
    /// the list down to sessions with a running process.
    pub fn activate_active_filter(&mut self) {
        self.filter_mode = SessionFilterMode::Active;
        self.refresh_live_presence();
        self.rebuild_items();
    }

    /// Restrict the picker to a single external CLI source (onboarding flow:
    /// "continue where you left off" in Codex or Claude Code).
    pub fn activate_external_cli_filter(&mut self, mode: SessionFilterMode) {
        self.filter_mode = mode;
        self.rebuild_items();
    }
}
