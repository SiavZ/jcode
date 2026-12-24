// Purpose: Rank available widgets by activity and describe their preferred side, minimum height and stable name.
// Invariants: Overview needs two sections. Exclude the redundant swarm margin list and disabled ambient and tips widgets from automatic selection.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget_commits.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_model.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/info_widget_background_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_directories.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_reflow_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_git_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_stability_analysis.rs
// ├── crates/jcode-tui/src/tui/info_widget_startup_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/row_layout.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/widget_pass.rs
// ├── crates/jcode-tui/src/tui/ui_debug_capture.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// └── crates/jcode-tui/src/tui/ui_tests/swarm_buffer.rs
use super::commits::commits_has_data;
use super::git::changes_has_data;
use super::model::runtime_has_data;
use super::{InfoWidgetData, MemoryActivity, MemoryInfo, UsageInfo, UsageProvider};
use ratatui::layout::Rect;

/// Types of info widgets that can be displayed
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetKind {
    /// Combined overview to reduce scattered widgets
    Overview,
    /// Niri-style workspace map preview
    WorkspaceMap,
    /// Memory sidecar activity
    MemoryActivity,
    /// Subagents/sessions status
    SwarmStatus,
    /// Background work indicator
    BackgroundTasks,
    /// Conversation context compaction status
    Compaction,
    /// Subscription quota bars
    UsageLimits,
    /// Session-level KV cache hit ratio
    KvCache,
    /// Session identity, account and runtime details.
    ModelInfo,
    /// Mermaid diagrams
    Diagrams,
    /// Ambient mode status
    AmbientMode,
    /// Rotating tips/shortcuts
    Tips,
    /// Changes: the dirty file list (the status line owns branch and counts)
    GitStatus,
    /// Native SSH cloud machine and workspace details.
    CloudVm,
    /// Directories known to the attached cloud VM.
    CloudDirectories,
    /// Commits: recent history on the current branch
    Commits,
}

impl WidgetKind {
    /// Priority for display (lower = higher priority)
    pub fn priority(self) -> u8 {
        match self {
            WidgetKind::Diagrams => 0, // Highest priority - user explicitly wants to see it
            WidgetKind::WorkspaceMap => 1,
            WidgetKind::Overview => 2,
            WidgetKind::UsageLimits => 5, // Bumped up - important when near limits
            WidgetKind::KvCache => 6,
            WidgetKind::MemoryActivity => 7,
            WidgetKind::ModelInfo => 8,
            WidgetKind::Compaction => 9,
            WidgetKind::BackgroundTasks => 10,
            WidgetKind::GitStatus => 11,
            WidgetKind::CloudVm => 12,
            WidgetKind::CloudDirectories => 12,
            WidgetKind::Commits => 12,
            WidgetKind::SwarmStatus => 12, // Session list - lower priority
            WidgetKind::AmbientMode => 13, // Scheduled agent - lower priority
            WidgetKind::Tips => 14,        // Did you know - lowest
        }
    }

    /// Preferred side for this widget
    pub fn preferred_side(self) -> Side {
        match self {
            WidgetKind::Diagrams => Side::Right, // Diagrams on right
            WidgetKind::WorkspaceMap => Side::Right,
            WidgetKind::Overview => Side::Right,
            WidgetKind::MemoryActivity => Side::Right,
            WidgetKind::SwarmStatus => Side::Left,
            WidgetKind::Compaction => Side::Left,
            WidgetKind::BackgroundTasks => Side::Left,
            WidgetKind::AmbientMode => Side::Left,
            WidgetKind::UsageLimits => Side::Left,
            WidgetKind::KvCache => Side::Left,
            WidgetKind::ModelInfo => Side::Left,
            WidgetKind::Tips => Side::Left,
            WidgetKind::GitStatus => Side::Left,
            WidgetKind::CloudVm => Side::Left,
            WidgetKind::CloudDirectories => Side::Left,
            WidgetKind::Commits => Side::Left,
        }
    }

    /// Minimum height needed for this widget
    pub fn min_height(self) -> u16 {
        match self {
            WidgetKind::Diagrams => 10, // Diagrams need more space
            WidgetKind::WorkspaceMap => 1,
            WidgetKind::Overview => 8,
            WidgetKind::MemoryActivity => 3,
            WidgetKind::SwarmStatus => 3,
            WidgetKind::Compaction => 3,
            WidgetKind::BackgroundTasks => 2,
            WidgetKind::AmbientMode => 3,
            WidgetKind::UsageLimits => 3,
            WidgetKind::KvCache => 3,
            WidgetKind::ModelInfo => 1,
            WidgetKind::Tips => 3,
            WidgetKind::GitStatus => 1,
            WidgetKind::CloudVm => 16,
            WidgetKind::CloudDirectories => 3,
            WidgetKind::Commits => 1,
        }
    }

    /// All widget kinds in priority order
    pub fn all_by_priority() -> &'static [WidgetKind] {
        &[
            WidgetKind::Diagrams,
            WidgetKind::WorkspaceMap,
            WidgetKind::Overview,
            WidgetKind::UsageLimits,
            WidgetKind::MemoryActivity,
            WidgetKind::ModelInfo,
            WidgetKind::Compaction,
            WidgetKind::BackgroundTasks,
            WidgetKind::GitStatus,
            WidgetKind::CloudVm,
            WidgetKind::CloudDirectories,
            WidgetKind::Commits,
            WidgetKind::SwarmStatus,
            WidgetKind::AmbientMode,
            WidgetKind::Tips,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WidgetKind::Diagrams => "diagrams",
            WidgetKind::WorkspaceMap => "workspace",
            WidgetKind::Overview => "overview",
            WidgetKind::MemoryActivity => "memory",
            WidgetKind::SwarmStatus => "swarm",
            WidgetKind::BackgroundTasks => "background",
            WidgetKind::Compaction => "compaction",
            WidgetKind::AmbientMode => "ambient",
            WidgetKind::UsageLimits => "usage",
            WidgetKind::KvCache => "kv-cache",
            WidgetKind::ModelInfo => "model",
            WidgetKind::Tips => "tips",
            WidgetKind::GitStatus => "git",
            WidgetKind::CloudVm => "cloud",
            WidgetKind::CloudDirectories => "cloud-directories",
            WidgetKind::Commits => "commits",
        }
    }
}

/// Which side of the screen a widget is on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

pub(crate) fn is_overview_mergeable(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::SwarmStatus
            | WidgetKind::BackgroundTasks
            | WidgetKind::Compaction
            | WidgetKind::ModelInfo
            | WidgetKind::UsageLimits
            | WidgetKind::KvCache
            | WidgetKind::GitStatus
    )
}

/// A placed widget with its location and type
#[derive(Debug, Clone)]
pub struct WidgetPlacement {
    pub kind: WidgetKind,
    pub rect: Rect,
    pub side: Side,
}
impl InfoWidgetData {
    fn widget_disabled(kind: WidgetKind) -> bool {
        matches!(kind, WidgetKind::AmbientMode | WidgetKind::Tips)
    }

    pub(in crate::tui) fn visible_usage(&self) -> Option<&UsageInfo> {
        self.usage_info.as_ref().filter(|info| info.should_render())
    }

    fn has_usage(&self) -> bool {
        self.visible_usage().is_some()
            || crate::tui::info_widget_overview::startup_usage_pending(self)
            // Anthropic shows "Usage unavailable" rather than hiding its card.
            || self
                .usage_info
                .as_ref()
                .is_some_and(|u| u.provider == UsageProvider::Anthropic)
    }

    pub fn is_empty(&self) -> bool {
        self.context_info.is_none()
            && self.queue_mode.is_none()
            && self.model.is_none()
            && !self.has_usage()
            && self.memory_info.is_none()
            && self.swarm_info.is_none()
            && self.background_info.is_none()
            && self.diagrams.is_empty()
            && self.cloud_info.is_none()
            && self.workspace_rows.is_empty()
    }

    /// Check if a specific widget kind has data to display
    pub fn has_data_for(&self, kind: WidgetKind) -> bool {
        if Self::widget_disabled(kind) {
            return false;
        }

        match kind {
            WidgetKind::Diagrams => !self.diagrams.is_empty(),
            WidgetKind::WorkspaceMap => !self.workspace_rows.is_empty(),
            WidgetKind::Overview => {
                let mut sections = 0usize;
                if runtime_has_data(self) {
                    sections += 1;
                }
                if self
                    .background_info
                    .as_ref()
                    .map(|b| b.has_content())
                    .unwrap_or(false)
                {
                    sections += 1;
                }
                if self.queue_mode.is_some() {
                    sections += 1;
                }
                if self.has_usage() {
                    sections += 1;
                }
                if self.cache_hit_info.is_some() {
                    sections += 1;
                }
                if self.compaction_info.is_some() {
                    sections += 1;
                }
                if self.dual_git_info.is_some()
                    || self
                        .git_info
                        .as_ref()
                        .map(changes_has_data)
                        .unwrap_or(false)
                {
                    sections += 1;
                }
                if self.cloud_info.is_some() {
                    sections += 1;
                }
                // Only useful as a "join" mode when there are multiple sections.
                sections >= 2
            }
            WidgetKind::MemoryActivity => self
                .memory_info
                .as_ref()
                .map(MemoryInfo::should_render)
                .unwrap_or(false),
            // The pinned progress view already presents managed agents.
            // Do not duplicate that information in the margin HUD.
            WidgetKind::SwarmStatus => false,
            WidgetKind::BackgroundTasks => self
                .background_info
                .as_ref()
                .map(|b| b.has_content())
                .unwrap_or(false),
            WidgetKind::Compaction => self.compaction_info.is_some(),
            WidgetKind::AmbientMode => false,
            WidgetKind::UsageLimits => self.has_usage(),
            WidgetKind::KvCache => self.cache_hit_info.is_some(),
            WidgetKind::ModelInfo => runtime_has_data(self),
            WidgetKind::Tips => false,
            WidgetKind::GitStatus => {
                self.dual_git_info.is_some()
                    || self
                        .git_info
                        .as_ref()
                        .map(changes_has_data)
                        .unwrap_or(false)
            }
            WidgetKind::CloudVm => self.cloud_info.is_some(),
            WidgetKind::CloudDirectories => self.cloud_info.is_some(),
            WidgetKind::Commits => self
                .git_info
                .as_ref()
                .map(commits_has_data)
                .unwrap_or(false),
        }
    }

    /// Get list of widget kinds that have data, in priority order
    /// Get effective priority for a widget, accounting for dynamic state.
    /// UsageLimits gets bumped up when usage is high.
    /// MemoryActivity gets bumped up while memory work is actively processing.
    pub fn effective_priority(&self, kind: WidgetKind) -> u8 {
        match kind {
            WidgetKind::MemoryActivity => {
                if self
                    .memory_info
                    .as_ref()
                    .and_then(|info| info.activity.as_ref())
                    .map(MemoryActivity::is_processing)
                    .unwrap_or(false)
                {
                    0
                } else {
                    kind.priority()
                }
            }
            WidgetKind::UsageLimits => {
                let max_pct = self
                    .usage_info
                    .as_ref()
                    .map(|u| u.max_usage_pct())
                    .unwrap_or(0);
                if max_pct >= 80 {
                    1 // Very high - right after diagrams
                } else if max_pct >= 50 {
                    3 // Elevated - after overview
                } else {
                    kind.priority()
                }
            }
            WidgetKind::Compaction => {
                if self
                    .compaction_info
                    .as_ref()
                    .map(|info| info.is_compacting)
                    .unwrap_or(false)
                {
                    2
                } else {
                    kind.priority()
                }
            }
            WidgetKind::SwarmStatus => {
                // A session actively managing agents wants them visible: the
                // dock is the cockpit for the swarm, so rank it just under
                // other widgets while any managed agent is still live.
                let managing = self
                    .swarm_info
                    .as_ref()
                    .map(|s| !s.managed_members.is_empty())
                    .unwrap_or(false);
                if managing { 3 } else { kind.priority() }
            }
            WidgetKind::BackgroundTasks => {
                // This widget is the only place task progress shows, so a
                // running or failed task must outrank passive stat widgets.
                let actionable = self.background_info.as_ref().is_some_and(|info| {
                    info.running_count > 0
                        || info
                            .rows
                            .iter()
                            .any(|row| row.status != crate::tui::BackgroundTaskRowStatus::Completed)
                });
                if actionable { 4 } else { kind.priority() }
            }
            _ => kind.priority(),
        }
    }

    pub fn available_widgets(&self) -> Vec<WidgetKind> {
        let mut widgets: Vec<WidgetKind> = WidgetKind::all_by_priority()
            .iter()
            .copied()
            .filter(|&kind| self.has_data_for(kind))
            .collect();
        widgets.sort_by_key(|&kind| self.effective_priority(kind));
        widgets
    }
}
