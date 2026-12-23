// Purpose: Validate search limits, source aliases, roles and dates and match local and external session attributes.
// Invariants: Treat all roles as unrestricted, normalize Claude aliases and reject external records for required local-only flags.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/search.rs
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search_grouping.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_01_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_02_tests.rs
// ├── crates/jcode-app-core/src/tool/session_search_part_03_tests.rs
// └── crates/jcode-app-core/src/tool/session_search_part_04_tests.rs
//! Input filter parsing and validation for session search.

use crate::session::{Session, StoredMessage};
use chrono::{DateTime, NaiveDate, Utc};
use jcode_import_core::ExternalSessionRecord;
use jcode_session_types::session_search_field_filter_matches as field_filter_matches;

pub(super) fn validate_bounded_usize(
    value: Option<i64>,
    default: usize,
    min: usize,
    max: usize,
    name: &str,
) -> std::result::Result<usize, String> {
    let Some(value) = value else {
        return Ok(default);
    };
    if value < min as i64 || value > max as i64 {
        return Err(format!(
            "{name} must be between {min} and {max}; received {value}."
        ));
    }
    Ok(value as usize)
}

pub(super) fn parse_role_filter(
    raw: Option<&str>,
) -> std::result::Result<Option<RoleFilter>, String> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if raw.eq_ignore_ascii_case("all") {
        return Ok(None);
    }
    RoleFilter::parse(raw).map(Some).ok_or_else(|| {
        format!("role must be one of all, user, assistant, or metadata; received {raw}.")
    })
}

pub(super) fn normalize_optional_filter(raw: Option<String>) -> Option<String> {
    raw.map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

pub(super) fn normalize_source_filter(
    raw: Option<&str>,
) -> std::result::Result<Option<String>, String> {
    let Some(source) = raw.map(str::trim).filter(|source| !source.is_empty()) else {
        return Ok(None);
    };
    let normalized = source.to_ascii_lowercase();
    match normalized.as_str() {
        "all" => Ok(None),
        "jcode" | "claude" | "claude-code" | "codex" | "pi" | "opencode" | "cursor" => {
            Ok(Some(normalized.replace("claude-code", "claude")))
        }
        _ => Err(format!(
            "source must be one of all, jcode, claude, codex, pi, opencode, or cursor; received {source}."
        )),
    }
}

pub(super) fn parse_datetime_filter(
    raw: Option<&str>,
    name: &str,
) -> std::result::Result<Option<DateTime<Utc>>, String> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(Some(dt.with_timezone(&Utc)));
    }
    if let Ok(date) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let Some(naive) = date.and_hms_opt(0, 0, 0) else {
            return Err(format!("{name} has an invalid date: {raw}."));
        };
        return Ok(Some(DateTime::from_naive_utc_and_offset(naive, Utc)));
    }
    Err(format!(
        "{name} must be an RFC3339 timestamp or YYYY-MM-DD date; received {raw}."
    ))
}

/// Max session snapshots/journals to deserialize after raw pre-filtering.
pub(super) const MAX_DESERIALIZE: usize = 500;

/// Number of parallel threads for file scanning/loading.
pub(super) const SCAN_THREADS: usize = 8;

pub(super) const DEFAULT_LIMIT: usize = 10;
pub(super) const MAX_LIMIT: usize = 50;
pub(super) const DEFAULT_MAX_PER_SESSION: usize = 1;
pub(super) const MAX_MAX_PER_SESSION: usize = 20;
pub(super) const DEFAULT_MAX_SCAN_SESSIONS: usize = 1000;
pub(super) const MAX_MAX_SCAN_SESSIONS: usize = 10_000;
pub(super) const MAX_CONTEXT_MESSAGES: usize = 5;
pub(super) const INDEX_SCORE_CANDIDATE_MULTIPLIER: usize = 2;

#[derive(Debug, Clone)]
pub(super) struct SearchOptions {
    pub(super) current_session_id: String,
    pub(super) working_dir_filter: Option<String>,
    pub(super) limit: usize,
    pub(super) max_per_session: usize,
    pub(super) include_current: bool,
    pub(super) include_tools: bool,
    pub(super) include_system: bool,
    pub(super) include_external: bool,
    pub(super) role_filter: Option<RoleFilter>,
    pub(super) provider_filter: Option<String>,
    pub(super) model_filter: Option<String>,
    pub(super) source_filter: Option<String>,
    pub(super) saved_filter: Option<bool>,
    pub(super) debug_filter: Option<bool>,
    pub(super) canary_filter: Option<bool>,
    pub(super) after: Option<DateTime<Utc>>,
    pub(super) before: Option<DateTime<Utc>>,
    pub(super) context_before: usize,
    pub(super) context_after: usize,
    pub(super) max_scan_sessions: usize,
    pub(super) exhaustive: bool,
}

impl SearchOptions {
    #[cfg(test)]
    pub(super) fn for_test(current_session_id: impl Into<String>) -> Self {
        Self {
            current_session_id: current_session_id.into(),
            working_dir_filter: None,
            limit: DEFAULT_LIMIT,
            max_per_session: DEFAULT_MAX_PER_SESSION,
            include_current: false,
            include_tools: false,
            include_system: false,
            include_external: true,
            role_filter: None,
            provider_filter: None,
            model_filter: None,
            source_filter: None,
            saved_filter: None,
            debug_filter: None,
            canary_filter: None,
            after: None,
            before: None,
            context_before: 0,
            context_after: 0,
            max_scan_sessions: DEFAULT_MAX_SCAN_SESSIONS,
            exhaustive: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RoleFilter {
    User,
    Assistant,
    Metadata,
}

impl RoleFilter {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user" => Some(Self::User),
            "assistant" => Some(Self::Assistant),
            "metadata" | "session" => Some(Self::Metadata),
            _ => None,
        }
    }
}

/// How many index candidates are worth fully parsing/scoring for one search.
pub(super) fn indexed_candidate_budget(options: &SearchOptions) -> usize {
    options
        .limit
        .saturating_mul(options.max_per_session)
        .saturating_mul(INDEX_SCORE_CANDIDATE_MULTIPLIER)
        .max(options.limit)
        .max(1)
}

pub(super) fn source_matches_filter(source: &str, options: &SearchOptions) -> bool {
    options
        .source_filter
        .as_deref()
        .map(|filter| source.eq_ignore_ascii_case(filter))
        .unwrap_or(true)
}

pub(super) fn jcode_session_matches_filters(session: &Session, options: &SearchOptions) -> bool {
    if !source_matches_filter("jcode", options) {
        return false;
    }
    if !provider_matches(session.provider_key.as_deref(), "jcode", options) {
        return false;
    }
    if !field_filter_matches(session.model.as_deref(), options.model_filter.as_deref()) {
        return false;
    }
    if options
        .saved_filter
        .is_some_and(|expected| session.saved != expected)
    {
        return false;
    }
    if options
        .debug_filter
        .is_some_and(|expected| session.is_debug != expected)
    {
        return false;
    }
    if options
        .canary_filter
        .is_some_and(|expected| session.is_canary != expected)
    {
        return false;
    }
    true
}

pub(super) fn external_session_matches_filters(
    session: &ExternalSessionRecord,
    options: &SearchOptions,
) -> bool {
    if !source_matches_filter(session.source, options) {
        return false;
    }
    if !provider_matches(session.provider_key.as_deref(), session.source, options) {
        return false;
    }
    if !field_filter_matches(session.model.as_deref(), options.model_filter.as_deref()) {
        return false;
    }
    if options.saved_filter == Some(true)
        || options.debug_filter == Some(true)
        || options.canary_filter == Some(true)
    {
        return false;
    }
    true
}

fn provider_matches(provider_key: Option<&str>, source: &str, options: &SearchOptions) -> bool {
    let Some(filter) = options.provider_filter.as_deref() else {
        return true;
    };
    field_filter_matches(provider_key, Some(filter)) || source.to_ascii_lowercase().contains(filter)
}

pub(super) fn role_filter_allows_metadata(options: &SearchOptions) -> bool {
    options
        .role_filter
        .map(|role| role == RoleFilter::Metadata)
        .unwrap_or(true)
}

pub(super) fn role_filter_allows_message(msg: &StoredMessage, options: &SearchOptions) -> bool {
    let Some(role_filter) = options.role_filter else {
        return true;
    };
    match role_filter {
        RoleFilter::User => msg.role == crate::message::Role::User,
        RoleFilter::Assistant => msg.role == crate::message::Role::Assistant,
        RoleFilter::Metadata => false,
    }
}

pub(super) fn role_filter_allows_external_message(role: &str, options: &SearchOptions) -> bool {
    let Some(role_filter) = options.role_filter else {
        return true;
    };
    match role_filter {
        RoleFilter::User => role.eq_ignore_ascii_case("user"),
        RoleFilter::Assistant => role.eq_ignore_ascii_case("assistant"),
        RoleFilter::Metadata => false,
    }
}
