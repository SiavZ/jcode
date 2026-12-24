// Purpose: Own the dialog stack, route and action types, and snapshots shared by the page builders.
// Invariants: Keep selection indexed into visible rows, exclude the current-position action from rewind searches and retain pending command state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/skill_overrides.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/dialog/task_output.rs
// ├── crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-tui/src/tui/dialog_ask_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_mcp.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// ├── crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tests.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// ├── external: serde_json [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/app/dialog_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/client_commands.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/window_fields.rs
// ├── crates/jcode-tui/src/tui/dialog/answers.rs
// ├── crates/jcode-tui/src/tui/dialog/body.rs
// ├── crates/jcode-tui/src/tui/dialog/navigation.rs
// ├── crates/jcode-tui/src/tui/dialog/text.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── crates/jcode-tui/src/tui/dialog_ask.rs
// ├── crates/jcode-tui/src/tui/dialog_ask_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_mcp.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin.rs
// ├── crates/jcode-tui/src/tui/dialog_plugin_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_rendering.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks.rs
// ├── crates/jcode-tui/src/tui/dialog_tasks_tests.rs
// ├── crates/jcode-tui/src/tui/dialog_tests.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/ui_tests/mod.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
//! Claude Code-style stacked dialogs for `/mcp` and `/skills`: a bordered box
//! with a title, subtitle, info rows and a navigable list. Enter opens the
//! selected entry, Esc steps back one level, typing filters searchable lists.
//!
//! `/mcp`: servers grouped by config file → server (status, command, config
//! location, View tools / Reconnect / Disable) → tools → tool detail.
//! `/skills`: every skill with source and listing cost; Enter/Space cycles
//! on → name-only → user-only → off, saved on close.

use crate::protocol::{RewindCheckpoint, RewindMode};
use crate::skill_overrides::{SkillMode, SkillOverrides};
use crossterm::event::{KeyCode, KeyModifiers};
use jcode_tui_style::theme::{accent_color, dim_color, error_color, success_color, warning_color};

#[path = "dialog_rewind.rs"]
mod rewind;
#[cfg(test)]
#[path = "dialog_rewind_tests.rs"]
mod rewind_tests;
use ratatui::prelude::*;
use ratatui::widgets::{Clear, Paragraph};
use serde_json::Value;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[path = "dialog_ask.rs"]
mod ask;
#[cfg(test)]
#[path = "dialog_ask_tests.rs"]
mod ask_tests;
#[path = "dialog_mcp.rs"]
mod mcp;
#[path = "dialog_plugin.rs"]
mod plugin;
#[path = "dialog_rendering.rs"]
mod rendering;
#[path = "dialog_tasks.rs"]
mod tasks;
#[cfg(test)]
#[path = "dialog_tasks_tests.rs"]
mod tasks_tests;

mod answers;
mod body;
mod navigation;
mod task_output;
mod views;

use crate::protocol::{AskUserAnswer, AskUserQuestion, SwarmMemberStatus};
use crate::tui::BackgroundTaskRowStatus;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use mcp::first_pending_approval;
use mcp::{
    MCP_DOCS_URL, mcp_server_view, mcp_tool_view, mcp_tools_view, scope_of, server_status, str_of,
    tone_prefix,
};
pub use task_output::read_output_tail;
pub(crate) use task_output::{open_task_file, single_line};
pub use tasks::{TAIL_LINES, task_pill};

struct AskRequest {
    request_id: String,
    questions: Vec<AskUserQuestion>,
}

struct AskState {
    request: AskRequest,
    answers: Vec<AskUserAnswer>,
    checked: Vec<bool>,
    other: String,
    /// Parallel ask_user calls wait here instead of replacing the open one.
    queued: VecDeque<AskRequest>,
}

#[derive(Default, Clone)]
struct Snapshot {
    installed: Vec<Value>,
    available: Vec<Value>,
    marketplaces: Vec<Value>,
    errors: Vec<String>,
    busy: bool,
    message: String,
}

struct PluginState {
    directory: PathBuf,
    snapshot: Arc<Mutex<Snapshot>>,
}

/// One background shell as the dialog shows it.
#[derive(Debug, Clone)]
pub struct ShellTask {
    pub task_id: String,
    pub label: String,
    pub status: BackgroundTaskRowStatus,
    pub runtime_secs: Option<u64>,
    pub exit_code: Option<i32>,
    pub error: Option<String>,
    /// `None` when the output file is not on this machine (a remote daemon).
    pub output: Option<Vec<String>>,
}

/// Everything the dialog lists, refreshed by the app about once a second.
#[derive(Debug, Clone, Default)]
pub struct TasksSnapshot {
    pub shells: Vec<ShellTask>,
    pub agents: Vec<SwarmMemberStatus>,
    pub native: Vec<jcode_provider_core::ProviderTask>,
    pub taken_at: Option<std::time::Instant>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TaskTarget {
    Shell(String),
    Agent(String),
    Provider(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    McpList,
    McpServer(String),
    McpTools(String),
    McpTool(String, String),
    Skills,
    Plugin(String),
    PluginDetail(String, String, String),
    PluginConfirm(Vec<String>),
    PluginAddMarketplace,
    RewindList,
    RewindModes(String),
    AskUser,
    Tasks,
    TaskShell(String),
    TaskAgent(String),
    TaskProvider(String),
}

#[derive(Debug, Clone, PartialEq)]
enum ItemAction {
    Open(Route),
    Back,
    Close,
    /// Runtime `mcp` command args, e.g. `["reconnect", "github"]`.
    Mcp(Vec<String>),
    CycleSkill(String),
    Plugin(Vec<String>),
    Rewind(String, RewindMode),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tone {
    Success,
    Error,
    Warning,
    Off,
    Running,
}

impl Tone {
    fn glyph(self) -> &'static str {
        match self {
            Tone::Success => "✔",
            Tone::Error => "✘",
            Tone::Warning => "⚠",
            Tone::Off => "◯",
            Tone::Running => "●",
        }
    }

    fn color(self) -> Color {
        match self {
            Tone::Success => success_color(),
            Tone::Error => error_color(),
            Tone::Warning => warning_color(),
            Tone::Off => dim_color(),
            Tone::Running => accent_color(),
        }
    }
}

#[derive(Debug, Clone)]
struct Item {
    group: Option<String>,
    icon: Option<Tone>,
    label: String,
    meta: Vec<String>,
    /// Matched by search but not shown (a skill's description).
    search_text: String,
    action: Option<ItemAction>,
}

#[derive(Debug, Clone)]
struct View {
    route: Route,
    title: String,
    subtitle: String,
    info: Vec<(String, String)>,
    /// Rows Claude Code prints unpadded after the aligned info rows
    /// (`Capabilities: tools`, `Tools: 4 tools`).
    inline_info: Vec<(String, String)>,
    /// Styled tags after the title (a tool's `[read-only]` …).
    title_tags: Vec<Span<'static>>,
    body: Vec<String>,
    body_scroll: usize,
    items: Vec<Item>,
    notes: Vec<String>,
    empty: String,
    searchable: bool,
    /// Actions shown as `1. …` and runnable by digit (a server's menu).
    numbered: bool,
    /// What Esc does instead of stepping back (the approval prompt's "no").
    on_escape: Option<ItemAction>,
    /// Item whose label keeps its end visible when too wide (a text field).
    tail_item: Option<usize>,
    filter: String,
    /// Index into the filtered items.
    selected: usize,
    /// A titled box of preformatted lines (a task's output tail) and the
    /// text shown when it is empty. Lines are truncated, never wrapped.
    boxed: Option<(String, Vec<String>, String)>,
}

impl View {
    fn new(route: Route, title: impl Into<String>) -> Self {
        Self {
            route,
            title: title.into(),
            subtitle: String::new(),
            info: Vec::new(),
            inline_info: Vec::new(),
            title_tags: Vec::new(),
            body: Vec::new(),
            body_scroll: 0,
            items: Vec::new(),
            notes: Vec::new(),
            empty: String::new(),
            searchable: false,
            numbered: false,
            on_escape: None,
            tail_item: None,
            filter: String::new(),
            selected: 0,
            boxed: None,
        }
    }

    fn visible(&self) -> Vec<usize> {
        let needle = self.filter.to_lowercase();
        (0..self.items.len())
            .filter(|&index| {
                let item = &self.items[index];
                if !needle.is_empty()
                    && self.route == Route::RewindList
                    && matches!(item.action, Some(ItemAction::Close))
                {
                    return false;
                }
                needle.is_empty()
                    || item.label.to_lowercase().contains(&needle)
                    || item
                        .meta
                        .iter()
                        .any(|meta| meta.to_lowercase().contains(&needle))
                    || item.search_text.to_lowercase().contains(&needle)
            })
            .collect()
    }
}

/// One skill row for the `/skills` dialog.
#[derive(Debug, Clone)]
pub struct SkillRow {
    pub name: String,
    pub description: String,
    /// `user`, `project` or `plugin`.
    pub source: String,
    /// `disable-model-invocation` in frontmatter: fixed at user-only.
    pub author_user_only: bool,
}

#[derive(Debug, Clone)]
struct SkillsState {
    rows: Vec<SkillRow>,
    saved: SkillOverrides,
    current: SkillOverrides,
    sort_by_tokens: bool,
}

#[derive(Debug, PartialEq)]
pub enum DialogKey {
    Handled,
    Close,
    /// Send `mcp` with these args to the daemon.
    Mcp(Vec<String>),
    Rewind {
        checkpoint_id: String,
        mode: RewindMode,
    },
    /// Reply to an `ask_user` request; `None` means dismissed.
    AskUser {
        request_id: String,
        answers: Option<Vec<crate::protocol::AskUserAnswer>>,
    },
    /// Stop a background shell or a spawned agent.
    StopTask(TaskTarget),
    /// Switch this terminal to a spawned agent's session.
    EnterAgent(String),
    /// Compose a direct message in the existing prompt editor.
    MessageAgent(String),
}

pub struct Dialog {
    stack: Vec<View>,
    mcp: Option<Value>,
    skills: Option<SkillsState>,
    plugin: Option<PluginState>,
    rewind: Option<Vec<RewindCheckpoint>>,
    ask: Option<AskState>,
    tasks: Option<TasksSnapshot>,
    pub pending_rewind: bool,
    /// Shown under the subtitle: progress or the last error.
    status: Option<String>,
    /// Args of the `mcp` action awaiting a reply.
    pub pending_mcp: Option<Vec<String>>,
}

mod text;
use text::*;

#[cfg(test)]
#[path = "dialog_tests.rs"]
mod tests;
