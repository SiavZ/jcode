// Purpose: Define the search request, assemble source scanners and render matches or a filtered empty result.
// Invariants: Use the same visibility and per-session options for populated and empty reports.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_grouping.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-app-core/src/tool/session_search_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/search.rs
// ├── crates/jcode-session-types/src/search_results.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search/searchable_text.rs
// ├── crates/jcode-app-core/src/tool/session_search_grouping.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// └── crates/jcode-app-core/src/tool/session_search_part_03_tests.rs
//! Cross-session search tool - RAG across all past sessions
//!
//! The tool is optimized for agent recall rather than raw grep output:
//! - current session, system reminders, and tool-only messages are hidden by default
//! - session metadata is searchable and returned as first-class results
//! - snapshot + journal persistence is searched so recent messages are visible
//! - results are grouped by session by default to avoid duplicate floods

use super::session_search_index::{self, IndexFileSpec};
use super::{Tool, ToolContext, ToolOutput};
use crate::message::ContentBlock;
use crate::session::{Session, StoredMessage, session_journal_path_from_snapshot};
use crate::storage;
use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use jcode_import_core::{
    ExternalMessageRecord, ExternalSessionRecord, ImportCoreResult, collect_recent_files_recursive,
    load_claude_external_messages, load_codex_external_session, load_cursor_external_session,
    load_opencode_external_session, load_pi_external_session,
};
use jcode_session_types::{
    SessionSearchContextLine as ResultContextLine, SessionSearchQueryProfile as QueryProfile,
    SessionSearchRenderOptions, SessionSearchReport as SearchReport,
    SessionSearchResult as SearchResult, SessionSearchResultKind as SearchResultKind,
    format_session_search_no_results, format_session_search_results,
    score_session_search_text_match as score_message_match,
    session_search_datetime_matches as session_datetime_matches,
    session_search_format_datetime as format_datetime,
    session_search_path_matches_query as path_matches_query,
    session_search_raw_matches_query as raw_matches_query,
    session_search_truncate_title_text as truncate_title_text,
    session_search_working_dir_matches as working_dir_matches,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Deserialize)]
struct SearchInput {
    query: String,
    #[serde(default)]
    working_dir: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    /// Include the active session in results. Defaults to false because this tool
    /// is meant for recalling past sessions and otherwise tends to find itself.
    #[serde(default)]
    include_current: Option<bool>,
    /// Include raw tool calls/results. Defaults to false because they usually
    /// crowd out the conclusions the agent is trying to recall.
    #[serde(default)]
    include_tools: Option<bool>,
    /// Include system/display messages and system reminders. Defaults to false.
    #[serde(default)]
    include_system: Option<bool>,
    /// Maximum number of hits from a single session. Defaults to 1 for diversity.
    #[serde(default)]
    max_per_session: Option<i64>,
    /// Restrict matches to user, assistant, metadata results, or all transcript roles.
    #[serde(default)]
    role: Option<String>,
    /// Restrict sessions by provider key/source label substring.
    #[serde(default)]
    provider: Option<String>,
    /// Restrict sessions by model substring.
    #[serde(default)]
    model: Option<String>,
    /// Restrict to sessions updated/messages at or after this RFC3339 timestamp or YYYY-MM-DD date.
    #[serde(default)]
    after: Option<String>,
    /// Restrict to sessions updated/messages at or before this RFC3339 timestamp or YYYY-MM-DD date.
    #[serde(default)]
    before: Option<String>,
    /// Restrict Jcode sessions by saved/bookmarked flag.
    #[serde(default)]
    saved: Option<bool>,
    /// Restrict Jcode sessions by debug flag.
    #[serde(default)]
    debug: Option<bool>,
    /// Restrict Jcode sessions by canary flag.
    #[serde(default)]
    canary: Option<bool>,
    /// Restrict source: jcode, claude, codex, pi, opencode, cursor, or all.
    #[serde(default)]
    source: Option<String>,
    /// Include external session sources discovered by the session picker. Defaults to true.
    #[serde(default)]
    include_external: Option<bool>,
    /// Number of preceding messages to include around each hit.
    #[serde(default)]
    context_before: Option<i64>,
    /// Number of following messages to include around each hit.
    #[serde(default)]
    context_after: Option<i64>,
    /// Bound the number of recent sessions scanned per source.
    #[serde(default)]
    max_scan_sessions: Option<i64>,
    /// Scan every available Jcode session instead of the recent indexed subset.
    #[serde(default)]
    exhaustive: Option<bool>,
}

pub struct SessionSearchTool;

impl SessionSearchTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for SessionSearchTool {
    fn default() -> Self {
        Self::new()
    }
}

mod execution;
pub use execution::spawn_recent_index_warmup;

#[path = "session_search_filters.rs"]
mod session_search_filters;
use session_search_filters::*;

mod local;
use local::*;
mod external;
use external::*;
mod opencode;
use opencode::*;
mod results;
use results::*;

mod searchable_text;
use searchable_text::searchable_message_text;

#[path = "session_search_grouping.rs"]
mod session_search_grouping;
use session_search_grouping::{compare_results, group_and_limit_results};

fn render_options(options: &SearchOptions) -> SessionSearchRenderOptions {
    SessionSearchRenderOptions {
        include_current: options.include_current,
        include_external: options.include_external,
        include_tools: options.include_tools,
        include_system: options.include_system,
        max_per_session: options.max_per_session,
        has_working_dir_filter: options.working_dir_filter.is_some(),
    }
}

fn format_results(query: &str, report: &SearchReport, options: &SearchOptions) -> String {
    format_session_search_results(query, report, &render_options(options))
}

fn no_results_message(query: &str, options: &SearchOptions) -> String {
    format_session_search_no_results(query, &render_options(options))
}

#[cfg(test)]
#[path = "session_search_tests.rs"]
mod session_search_tests;
