// Purpose: Define session list updates, overlay outcomes, backing collections and the shared state of the resume picker.
// Invariants: Resolve visible indices against their own collection. Keep explicit takeover distinct from every ordinary resume result.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/memory.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_chrome.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_metadata.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/saved_placement.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: crossterm [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/app/commands/metadata.rs
// ├── crates/jcode-tui/src/tui/app/commands/navigation.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/cloud_resume_tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/resume.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_actions.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/app/navigation.rs
// ├── crates/jcode-tui/src/tui/app/navigation/wheel.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/queued_picker_submission_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/session_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/session.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_picker_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/resume_selection_intent.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/latency.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/memory.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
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
// ├── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/ui_tests/resume_parity.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// ├── src/bin/tui_bench/tui_state.rs
// ├── src/cli/commands/live_session.rs
// ├── src/cli/startup.rs
// └── src/cli/tui_launch/session_picker.rs
//! Interactive session picker with preview
//!
//! Shows the selected conversation as a full-screen canvas with a compact
//! session/search panel reserved on the right.

#[path = "session_picker_resume_setup.rs"]
mod resume_setup;
use resume_setup::standalone_resume_picker;

#[path = "session_picker_presence.rs"]
mod presence;

use super::color_support::rgb;
use crate::session::{CrashedSessionsInfo, Session};
use crate::tui::DisplayMessage;
#[cfg(test)]
use crate::tui::markdown;
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use jcode_session_types::SessionStatus;
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Label for the first-run suggested review action.
const ONBOARDING_REVIEW_LABEL: &str = "Find bugs in my most active repo";

pub use jcode_tui_session_picker::{
    PickerItem, PreviewMessage, ResumeTarget, ServerGroup, SessionFilterMode, SessionInfo,
    SessionSource,
};

#[cfg(test)]
mod benchmark_io;
#[cfg(test)]
mod benchmark_matrix;
mod canvas;
mod cloud_presence;
mod cloud_preview;
mod filter;
mod identity_search;
mod latency;
mod loading;
mod memory;
mod navigation;
mod performance;
#[cfg(test)]
mod performance_tests;
mod preview_chrome;
mod preview_io;
use preview_io::preview_result;
mod preview_metadata;
mod preview_refresh;
mod progressive_preview;
mod render;
mod saved_placement;
mod search_input;
mod selection;
mod session_view;
mod transcript_search;
#[cfg(test)]
mod typing_bench;

#[cfg(test)]
use loading::collect_recent_session_stems;
pub(crate) use loading::send_session_list_updates;
use loading::{
    build_messages_preview, build_messages_preview_with_offset, build_search_index,
    crashed_sessions_from_all_sessions,
};
pub use loading::{
    invalidate_session_list_cache, load_cached_sessions_grouped, load_servers, load_sessions,
    load_sessions_grouped,
};

const SEARCH_CONTENT_BUDGET_BYTES: usize = 12_000;
const DEFAULT_SESSION_SCAN_LIMIT: usize = 500;
const MIN_SESSION_SCAN_LIMIT: usize = 50;
const MAX_SESSION_SCAN_LIMIT: usize = 10_000;

type GroupedSessionList = (Vec<ServerGroup>, Vec<SessionInfo>);

pub(crate) enum SessionListUpdate {
    Cached(GroupedSessionList),
    CloudUnavailable(String),
    Fresh(Result<GroupedSessionList>),
}

#[derive(Clone, Debug)]
pub enum PickerResult {
    Selected(Vec<ResumeTarget>),
    SelectedInCurrentTerminal(Vec<ResumeTarget>),
    SelectedInNewTerminal(Vec<ResumeTarget>),
    /// The user explicitly confirmed handing a live Claude Code process over
    /// to Jcode. This is never emitted by ordinary Enter/resume behavior.
    TakeOverClaude(ResumeTarget),
    RestoreCrashedGroup(Vec<String>),
    /// The onboarding "Start a new session" row was chosen.
    StartNewSession,
    /// The onboarding read-only recent-project architecture review was chosen.
    ReviewRecentProject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnboardingAction {
    StartNewSession,
    ReviewRecentProject,
}

#[derive(Clone, Debug)]
pub enum OverlayAction {
    Continue,
    Close,
    Selected(PickerResult),
}

/// Format duration since a time in a human-readable way
#[path = "session_picker/time_labels.rs"]
mod time_labels;
pub(crate) use time_labels::{format_time_ago, session_resume_time};

/// Which pane has keyboard focus
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaneFocus {
    /// Session list (left pane) - j/k navigate sessions
    Sessions,
    /// Preview (right pane) - j/k scroll preview
    Preview,
}

const PREVIEW_SCROLL_STEP: u16 = 3;
const PREVIEW_PAGE_SCROLL: u16 = PREVIEW_SCROLL_STEP * 3;
const SESSION_PAGE_STEP_COUNT: usize = 3;

/// How often the Active view re-snapshots live presence (which sessions are
/// still working vs ready) while it is on screen.
const LIVE_PRESENCE_REFRESH_INTERVAL: Duration = Duration::from_secs(2);

/// Interactive session picker
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionRef {
    Flat(usize),
    Group {
        group_idx: usize,
        session_idx: usize,
    },
    Orphan(usize),
}

#[derive(Default)]
struct CloudPresence {
    /// Running cloud sessions from the last completed poll, by session id.
    streaming: HashMap<String, Option<std::time::SystemTime>>,
    pending: Option<std::sync::mpsc::Receiver<HashMap<String, Option<std::time::SystemTime>>>>,
    started_at: Option<std::time::Instant>,
}

pub struct SessionPicker {
    /// Flat list of items (headers and sessions)
    items: Vec<PickerItem>,
    /// References into the backing session collections for the filtered view.
    visible_sessions: Vec<SessionRef>,
    /// All sessions (unfiltered, for rebuilding)
    all_sessions: Vec<SessionInfo>,
    /// All server groups (unfiltered, for rebuilding)
    all_server_groups: Vec<ServerGroup>,
    /// All orphan sessions (unfiltered, for rebuilding)
    all_orphan_sessions: Vec<SessionInfo>,
    /// Map from items index to sessions index (only for Session items)
    item_to_session: Vec<Option<usize>>,
    list_state: ListState,
    scroll_offset: u16,
    /// Last rendered maximum preview scroll offset (total wrapped lines minus
    /// the visible height). Lets scroll handlers clamp without re-wrapping and
    /// lets the shared mouse-momentum know when it has reached the bottom.
    preview_max_scroll: u16,
    auto_scroll_preview: bool,
    /// Crashed sessions pending batch restore
    crashed_sessions: Option<CrashedSessionsInfo>,
    /// IDs of sessions that are eligible for current batch restore
    crashed_session_ids: HashSet<String>,
    last_list_area: Option<Rect>,
    last_preview_area: Option<Rect>,
    /// Positive-space reservation for the compact session/search panel.
    reserved_panel_area: Option<Rect>,
    /// Whether to show debug/test/canary sessions
    show_test_sessions: bool,
    /// Spawned agent conversations are hidden by default so /resume stays
    /// focused on top-level threads.
    pub(crate) show_spawned_sessions: bool,
    /// Current list filter mode
    filter_mode: SessionFilterMode,
    /// Search query for filtering sessions
    search_query: String,
    /// Whether we're in search input mode
    pub(crate) search_active: bool,
    /// Feedback from the most recent clipboard action, cleared on the next key.
    copy_notice: Option<&'static str>,
    /// Hidden test session count (debug + canary)
    hidden_test_count: usize,
    /// Which pane has keyboard focus
    focus: PaneFocus,
    /// Sessions explicitly selected for multi-resume / multi-catchup.
    selected_session_ids: HashSet<String>,
    last_mouse_scroll: Option<std::time::Instant>,
    /// Normalized query from the most recent search pass.
    cached_search_query: String,
    search_edit_pending: bool,
    /// Session refs that matched the cached search query.
    cached_search_refs: Vec<SessionRef>,
    /// Cancellable full-text scan, separate from the bounded display cache.
    transcript_search: transcript_search::TranscriptSearch,
    /// Briefly follow new best matches, unless the user starts browsing.
    search_selection: filter::SearchSelection,
    /// Enter waits for the current query results, never for a new deadline.
    pending_search_submission: Option<KeyModifiers>,
    /// Lightweight placeholder shown while the picker list is loading.
    loading_message: Option<String>,
    pub(crate) cloud_warning: Option<String>,
    resume_latency: latency::Latency,
    latency_transcript_rendered: bool,
    pending_preview_load: Option<PendingSessionPreviewLoad>,
    /// Session whose loaded preview was drawn last.
    preview_shown_id: Option<String>,
    /// Session awaited while the previous preview stays up, and since when.
    preview_hold: Option<(String, std::time::Instant)>,
    pending_workspace_load: Option<PendingWorkspaceLoad>,
    preview_load_failures: HashSet<String>,
    /// Pinned todos + prompt offset per loaded preview, keyed by session id.
    preview_extras: HashMap<String, PreviewExtras>,
    /// Onboarding banner shown at the top of the picker (first-run "resume or
    /// start new" experience). When set, the picker reserves space at the top
    /// for the formatted onboarding prompt and shows selectable action rows
    /// above the session list.
    onboarding_banner: Option<Vec<Line<'static>>>,
    /// The highlighted onboarding action. `None` means focus is in the session
    /// list below the action rows.
    onboarding_action: Option<OnboardingAction>,
    /// Cached, fully-wrapped preview content so scrolling does not re-render and
    /// re-wrap the whole preview every frame. Invalidated by content hash and
    /// pane geometry (see [`PreviewCacheKey`]).
    preview_cache: Option<PreviewRenderCache>,
    preview_reuse: PreviewReuse,
    preview_fingerprints: RefCell<std::collections::VecDeque<(SessionRef, u64)>>,
    /// Working directory `/resume` was opened from. Sessions whose `working_dir`
    /// matches this are highlighted so the user can quickly spot sessions from
    /// the same project they are currently in.
    current_dir: Option<String>,
    /// Git common dir of `current_dir`, so sibling worktrees of the same
    /// repository count as the current project.
    current_repo: Option<PathBuf>,
    /// Memoized current-project answers keyed by normalized session dir.
    same_project_cache: RefCell<HashMap<String, bool>>,
    /// Set once the user cycles the filter, so async reloads never replace
    /// their choice with the automatic current-project default.
    filter_mode_user_chosen: bool,
    /// Navigation or marking is deliberate, unlike the automatic first-row highlight.
    user_selection_intent: bool,
    /// Live process presence keyed by session ID (active-pid registry snapshot).
    /// Drives the working/ready badges in the list and the Active filter
    /// membership. Refreshed on load/reseed and periodically while the Active
    /// view is on screen.
    live_presence: std::collections::HashMap<String, crate::session::SessionPresence>,
    /// Actual final-client disconnect timestamps, independent of message time.
    recent_window_closures: HashMap<String, chrono::DateTime<chrono::Utc>>,
    /// When `live_presence` was last snapshotted (throttles periodic refresh).
    live_presence_refreshed_at: Option<std::time::Instant>,
    /// Running turns on cloud hosts, polled off the render thread.
    cloud_presence: CloudPresence,
    /// ID of the session the picker was opened from, labeled "current" in the
    /// list so the user can orient themselves in the Active view.
    current_session_id: Option<String>,
    /// Explicit Claude takeover confirmation. Merely detecting or selecting a
    /// live Claude session never stops it; only confirming this prompt emits
    /// `PickerResult::TakeOverClaude`.
    pending_claude_takeover: Option<ResumeTarget>,
}

mod access;
mod construct;
mod frame;
mod keys;
mod list;
mod preview_load;
mod preview_render;
mod preview_state;
use preview_state::*;
mod rows;
mod standalone;
pub use standalone::pick_session;

#[cfg(test)]
#[path = "session_picker_tests.rs"]
mod tests;
