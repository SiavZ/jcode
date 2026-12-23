// Purpose: Warm local and imported history indexes and run validated searches on a blocking worker.
// Invariants: Bound result, context and scan counts before searching and allow individual warmup sources to fail independently.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-base/src/import/discovery.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/search.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async_trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/session_search/execution.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// └── crates/jcode-app-core/src/tool/session_search_part_03_tests.rs
use super::*;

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
                "intent": crate::tool::intent_schema_property(),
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
