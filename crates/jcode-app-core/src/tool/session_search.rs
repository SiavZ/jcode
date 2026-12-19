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
use chrono::{DateTime, NaiveDate, Utc};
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
    session_search_field_filter_matches as field_filter_matches,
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

/// Warm the recent-session search indexes in the background so the first
/// interactive `session_search` call does not pay the cold indexing cost.
/// Covers the jcode store plus the external stores (claude/codex/pi/cursor).
pub fn spawn_recent_index_warmup() {
    tokio::task::spawn_blocking(|| {
        let start = std::time::Instant::now();
        remove_legacy_index();
        let empty_query = QueryProfile::new("__jcode_index_warmup__");

        let jcode_count = (|| -> Result<usize> {
            let sessions_dir = storage::jcode_dir()?.join("sessions");
            let collection = collect_session_files(&sessions_dir, DEFAULT_MAX_SCAN_SESSIONS)?;
            if collection.files.is_empty() {
                return Ok(0);
            }
            let _ = jcode_index_candidates(&collection.files, &empty_query)?;
            Ok(collection.files.len())
        })()
        .unwrap_or_else(|err| {
            crate::logging::info(&format!("jcode session index warmup skipped: {err}"));
            0
        });

        let mut external_count = 0usize;
        for (source, root_relative) in [
            ("codex", ".codex/sessions"),
            ("pi", ".pi/agent/sessions"),
            ("cursor", ".cursor/projects"),
        ] {
            let Ok(root) = crate::storage::user_home_path(root_relative) else {
                continue;
            };
            if !root.exists() {
                continue;
            }
            let paths = collect_recent_files_recursive(&root, "jsonl", DEFAULT_MAX_SCAN_SESSIONS);
            external_count += paths.len();
            let _ = external_index_candidate_paths(source, &paths, &empty_query);
        }
        if let Ok(sessions) =
            crate::import::list_claude_code_sessions_lazy(DEFAULT_MAX_SCAN_SESSIONS)
        {
            external_count += sessions.len();
            let _ = claude_index_candidates(&sessions, &empty_query);
        }

        crate::logging::info(&format!(
            "Session search index warmup completed for {jcode_count} jcode + {external_count} external session(s) in {}ms",
            start.elapsed().as_millis()
        ));
    });
}

#[async_trait]
impl Tool for SessionSearchTool {
    fn name(&self) -> &str {
        "session_search"
    }

    fn description(&self) -> &str {
        "Search past chat sessions. Current session and tool noise hidden by default."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "intent": super::intent_schema_property(),
                "query": {
                    "type": "string",
                    "description": "Distinctive keywords; stop-word-only queries are rejected."
                },
                "working_dir": {
                    "type": "string",
                    "description": "Working directory path prefix, case-insensitive."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_LIMIT,
                    "description": "Max results."
                },
                "include_current": {
                    "type": "boolean",
                    "description": "Include this session. Default false."
                },
                "include_tools": {
                    "type": "boolean",
                    "description": "Include raw tools; default false. Intents and todos remain searchable."
                },
                "include_system": {
                    "type": "boolean",
                    "description": "Include system messages. Default false."
                },
                "max_per_session": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_MAX_PER_SESSION,
                    "description": "Hits per session. Default 1."
                },
                "role": {
                    "type": "string",
                    "enum": ["all", "user", "assistant", "metadata"],
                    "description": "Default all."
                },
                "provider": {
                    "type": "string",
                    "description": "Provider substring, e.g. openai."
                },
                "model": {
                    "type": "string",
                    "description": "Model substring."
                },
                "after": {
                    "type": "string",
                    "description": "At or after this RFC3339 time or YYYY-MM-DD date."
                },
                "before": {
                    "type": "string",
                    "description": "At or before; same formats as after."
                },
                "saved": {
                    "type": "boolean",
                    "description": "Filter Jcode sessions by saved flag."
                },
                "debug": {
                    "type": "boolean",
                    "description": "Filter by debug/test flag."
                },
                "canary": {
                    "type": "boolean",
                    "description": "Filter by canary flag."
                },
                "source": {
                    "type": "string",
                    "enum": ["all", "jcode", "claude", "codex", "pi", "opencode", "cursor"],
                    "description": "Default all."
                },
                "include_external": {
                    "type": "boolean",
                    "description": "Include non-Jcode sessions. Default true."
                },
                "context_before": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": MAX_CONTEXT_MESSAGES,
                    "description": "Messages shown before each hit."
                },
                "context_after": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": MAX_CONTEXT_MESSAGES,
                    "description": "Messages shown after each hit."
                },
                "max_scan_sessions": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MAX_MAX_SCAN_SESSIONS,
                    "description": "Max sessions per source. OpenCode legacy metadata is fully ranked before this cap."
                },
                "exhaustive": {
                    "type": "boolean",
                    "description": "Search every session, not just the recent indexed subset. Slower."
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let params: SearchInput = serde_json::from_value(input)?;
        let limit = match validate_bounded_usize(params.limit, DEFAULT_LIMIT, 1, MAX_LIMIT, "limit")
        {
            Ok(limit) => limit,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let max_per_session = match validate_bounded_usize(
            params.max_per_session,
            DEFAULT_MAX_PER_SESSION,
            1,
            MAX_MAX_PER_SESSION,
            "max_per_session",
        ) {
            Ok(max_per_session) => max_per_session.min(limit),
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let context_before = match validate_bounded_usize(
            params.context_before,
            0,
            0,
            MAX_CONTEXT_MESSAGES,
            "context_before",
        ) {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let context_after = match validate_bounded_usize(
            params.context_after,
            0,
            0,
            MAX_CONTEXT_MESSAGES,
            "context_after",
        ) {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let exhaustive = params.exhaustive.unwrap_or(false);
        let max_scan_sessions = match validate_bounded_usize(
            params.max_scan_sessions,
            DEFAULT_MAX_SCAN_SESSIONS,
            1,
            MAX_MAX_SCAN_SESSIONS,
            "max_scan_sessions",
        ) {
            Ok(value) => {
                if exhaustive {
                    usize::MAX
                } else {
                    value
                }
            }
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let role_filter = match parse_role_filter(params.role.as_deref()) {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let source_filter = match normalize_source_filter(params.source.as_deref()) {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let after = match parse_datetime_filter(params.after.as_deref(), "after") {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };
        let before = match parse_datetime_filter(params.before.as_deref(), "before") {
            Ok(value) => value,
            Err(message) => return Ok(ToolOutput::new(message).with_title("session_search")),
        };

        let query = QueryProfile::new(&params.query);
        if query.is_empty() {
            return Ok(ToolOutput::new("Query cannot be empty.").with_title("session_search"));
        }
        if !query.is_actionable() {
            return Ok(ToolOutput::new(format!(
                "Query '{}' is too generic after removing common stop words. Add at least one distinctive keyword.",
                params.query.trim()
            ))
            .with_title("session_search"));
        }

        let sessions_dir = storage::jcode_dir()?.join("sessions");

        let options = SearchOptions {
            current_session_id: ctx.session_id.clone(),
            working_dir_filter: params.working_dir.clone(),
            limit,
            max_per_session,
            include_current: params.include_current.unwrap_or(false),
            include_tools: params.include_tools.unwrap_or(false),
            include_system: params.include_system.unwrap_or(false),
            include_external: params.include_external.unwrap_or(true),
            role_filter,
            provider_filter: normalize_optional_filter(params.provider),
            model_filter: normalize_optional_filter(params.model),
            source_filter,
            saved_filter: params.saved,
            debug_filter: params.debug,
            canary_filter: params.canary,
            after,
            before,
            context_before,
            context_after,
            max_scan_sessions,
            exhaustive,
        };

        let report = tokio::task::spawn_blocking({
            let session_id = ctx.session_id.clone();
            let query = query.clone();
            let options = options.clone();
            move || search_sessions_blocking(&sessions_dir, &query, &options, &session_id)
        })
        .await??;

        if report.results.is_empty() {
            return Ok(ToolOutput::new(no_results_message(&params.query, &options))
                .with_title("session_search"));
        }

        Ok(
            ToolOutput::new(format_results(&params.query, &report, &options))
                .with_title("session_search"),
        )
    }
}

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
