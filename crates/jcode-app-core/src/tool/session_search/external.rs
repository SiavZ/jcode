// Purpose: Search Claude, Codex, Pi, OpenCode and Cursor session stores, narrowing each source with its own token index before loading matching records in parallel.
// Invariants: Each source caps its own scan, index failures fall back to scanning every file, candidates are rechecked against real file contents, and panicked workers are skipped.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/opencode.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
use super::*;

pub(super) fn index_dir() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("cache"))
}

pub(super) fn search_external_sessions(
    query: &QueryProfile,
    options: &SearchOptions,
) -> SearchReport {
    let mut report = SearchReport::default();
    let mut records = Vec::new();

    if source_matches_filter("claude", options)
        && let Ok(sessions) =
            crate::import::list_claude_code_sessions_lazy(options.max_scan_sessions)
    {
        report.external_sources.push("claude");
        let sessions: Vec<_> = sessions
            .into_iter()
            .take(options.max_scan_sessions)
            .collect();
        let mut candidates = claude_index_candidates(&sessions, query);
        if !options.exhaustive {
            let budget = indexed_candidate_budget(options);
            if candidates.len() > budget {
                candidates.truncate(budget);
                report.truncated = true;
            }
        }
        records.extend(load_claude_candidates_parallel(&candidates, query, options));
    }

    collect_external_jsonl_source(
        &mut records,
        &mut report,
        "codex",
        ".codex/sessions",
        query,
        options,
        load_codex_external_session,
    );
    collect_external_jsonl_source(
        &mut records,
        &mut report,
        "pi",
        ".pi/agent/sessions",
        query,
        options,
        load_pi_external_session,
    );
    collect_opencode_external_sessions(&mut records, &mut report, query, options);
    collect_external_jsonl_source(
        &mut records,
        &mut report,
        "cursor",
        ".cursor/projects",
        query,
        options,
        load_cursor_external_session,
    );

    // Every source already caps its own scan at `max_scan_sessions`, and the
    // records are loaded by now, so a global cap here would only hide the
    // sources collected last (e.g. Cursor) without saving any IO.
    report.scanned_external_sessions = records.len();
    for record in records {
        append_external_session_results(&mut report.results, &record, query, options);
    }
    report.external_sources.sort_unstable();
    report.external_sources.dedup();
    report
}

fn collect_external_jsonl_source(
    records: &mut Vec<ExternalSessionRecord>,
    report: &mut SearchReport,
    source: &'static str,
    root_relative: &str,
    query: &QueryProfile,
    options: &SearchOptions,
    loader: fn(&Path, bool) -> ImportCoreResult<Option<ExternalSessionRecord>>,
) {
    if !source_matches_filter(source, options) {
        return;
    }
    let Ok(root) = crate::storage::user_home_path(root_relative) else {
        return;
    };
    if !root.exists() {
        return;
    }
    report.external_sources.push(source);
    let paths = collect_recent_files_recursive(&root, "jsonl", options.max_scan_sessions);
    let mut candidates = external_index_candidate_paths(source, &paths, query);
    // Like the jcode path, cap how many candidate files get fully parsed.
    // Candidates arrive most-recent-first; exhaustive mode skips the cap.
    if !options.exhaustive {
        let budget = indexed_candidate_budget(options);
        if candidates.len() > budget {
            candidates.truncate(budget);
            report.truncated = true;
        }
    }
    let outcomes = load_external_candidates_parallel(&candidates, query, options, loader);
    for outcome in outcomes {
        report.parse_errors += outcome.parse_errors;
        records.extend(outcome.records);
    }
}

/// Narrow `paths` to plausible matches using the per-source incremental
/// index. Falls back to scanning everything if the index cannot be built.
/// Candidates are still re-verified against the real file contents, so index
/// hash collisions cannot produce wrong results.
pub(super) fn external_index_candidate_paths(
    source: &'static str,
    paths: &[PathBuf],
    query: &QueryProfile,
) -> Vec<PathBuf> {
    let index = index_dir()
        .map(|dir| dir.join(format!("session_search_{source}_index_v2.bin")))
        .and_then(|index_path| {
            let specs: Vec<IndexFileSpec> = paths
                .iter()
                .map(|path| {
                    let (mtime_ms, size) = session_search_index::stat_ms_size(path);
                    IndexFileSpec {
                        key: path.to_string_lossy().into_owned(),
                        mtime_ms,
                        size,
                    }
                })
                .collect();
            session_search_index::build_or_update(&index_path, &specs, &|slot| {
                let path = &paths[slot];
                std::fs::read(path).ok().map(|raw| {
                    let path_text = path.to_string_lossy();
                    let mut text = String::with_capacity(path_text.len() + 1 + raw.len());
                    text.push_str(&path_text);
                    text.push(' ');
                    text.push_str(&String::from_utf8_lossy(&raw));
                    text
                })
            })
        });

    match index {
        Ok(index) => index
            .candidate_slots(&query.terms, query.min_term_matches)
            .into_iter()
            .filter_map(|slot| paths.get(slot).cloned())
            .collect(),
        Err(err) => {
            crate::logging::warn(&format!(
                "session_search {source} index unavailable; scanning all files: {err}"
            ));
            paths.to_vec()
        }
    }
}

#[derive(Default)]
struct ExternalLoadOutcome {
    records: Vec<ExternalSessionRecord>,
    parse_errors: usize,
}

/// Pre-filter and load external session files in parallel. External stores
/// like `~/.codex/sessions` can hold gigabytes of JSONL, so scanning them on a
/// single thread dominates search latency.
fn load_external_candidates_parallel(
    paths: &[PathBuf],
    query: &QueryProfile,
    options: &SearchOptions,
    loader: fn(&Path, bool) -> ImportCoreResult<Option<ExternalSessionRecord>>,
) -> Vec<ExternalLoadOutcome> {
    if paths.is_empty() {
        return Vec::new();
    }
    let thread_count = SCAN_THREADS.min(paths.len());
    let chunk_size = paths.len().div_ceil(thread_count);

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in paths.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut outcome = ExternalLoadOutcome::default();
                for path in chunk {
                    if !external_path_or_raw_matches_query(path, query) {
                        continue;
                    }
                    match loader(path, options.include_tools) {
                        Ok(Some(record)) => outcome.records.push(record),
                        Ok(None) => {}
                        Err(_) => outcome.parse_errors += 1,
                    }
                }
                outcome
            }));
        }
        handles
            .into_iter()
            .map(|handle| match handle.join() {
                Ok(outcome) => outcome,
                Err(_) => {
                    crate::logging::warn(
                        "session_search external scan worker panicked; skipping that worker's sessions",
                    );
                    ExternalLoadOutcome::default()
                }
            })
            .collect()
    })
}

/// Narrow claude sessions to plausible matches with the incremental index.
/// Indexed text includes the session metadata (id, prompt, summary, project)
/// so metadata-only matches keep working.
pub(super) fn claude_index_candidates(
    sessions: &[jcode_import_core::ClaudeCodeSessionInfo],
    query: &QueryProfile,
) -> Vec<jcode_import_core::ClaudeCodeSessionInfo> {
    let index = index_dir()
        .map(|dir| dir.join("session_search_claude_index_v2.bin"))
        .and_then(|index_path| {
            let specs: Vec<IndexFileSpec> = sessions
                .iter()
                .map(|session| {
                    let (mtime_ms, size) =
                        session_search_index::stat_ms_size(Path::new(&session.full_path));
                    IndexFileSpec {
                        key: session.full_path.clone(),
                        mtime_ms,
                        size,
                    }
                })
                .collect();
            session_search_index::build_or_update(&index_path, &specs, &|slot| {
                let session = &sessions[slot];
                let raw = std::fs::read(&session.full_path).unwrap_or_default();
                let mut text = String::with_capacity(raw.len() + 256);
                text.push_str(&session.full_path);
                text.push(' ');
                text.push_str(&session.session_id);
                text.push(' ');
                text.push_str(&session.first_prompt);
                if let Some(summary) = &session.summary {
                    text.push(' ');
                    text.push_str(summary);
                }
                if let Some(project) = &session.project_path {
                    text.push(' ');
                    text.push_str(project);
                }
                text.push(' ');
                text.push_str(&String::from_utf8_lossy(&raw));
                Some(text)
            })
        });

    match index {
        Ok(index) => index
            .candidate_slots(&query.terms, query.min_term_matches)
            .into_iter()
            .filter_map(|slot| sessions.get(slot).cloned())
            .collect(),
        Err(err) => {
            crate::logging::warn(&format!(
                "session_search claude index unavailable; scanning all files: {err}"
            ));
            sessions.to_vec()
        }
    }
}

/// Pre-filter and load Claude Code session files in parallel, mirroring the
/// JSONL source scan above.
fn load_claude_candidates_parallel(
    sessions: &[jcode_import_core::ClaudeCodeSessionInfo],
    query: &QueryProfile,
    options: &SearchOptions,
) -> Vec<ExternalSessionRecord> {
    if sessions.is_empty() {
        return Vec::new();
    }
    let thread_count = SCAN_THREADS.min(sessions.len());
    let chunk_size = sessions.len().div_ceil(thread_count);

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in sessions.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut records = Vec::new();
                for session in chunk {
                    let path = PathBuf::from(&session.full_path);
                    if !external_path_or_raw_matches_query(&path, query)
                        && !external_text_matches_query(&session.session_id, query)
                        && !external_text_matches_query(&session.first_prompt, query)
                        && !session
                            .summary
                            .as_deref()
                            .is_some_and(|summary| external_text_matches_query(summary, query))
                        && !session
                            .project_path
                            .as_deref()
                            .is_some_and(|project| external_text_matches_query(project, query))
                    {
                        continue;
                    }
                    let messages = load_claude_external_messages(&path, options.include_tools);
                    let created_at = session.created.unwrap_or_else(Utc::now);
                    let updated_at = session.modified.or(session.created).unwrap_or(created_at);
                    let title = session
                        .summary
                        .clone()
                        .filter(|summary| !summary.trim().is_empty())
                        .unwrap_or_else(|| truncate_title_text(&session.first_prompt, 72));
                    records.push(ExternalSessionRecord {
                        source: "claude",
                        session_id: session.session_id.clone(),
                        short_name: Some(format!(
                            "claude {}",
                            jcode_core::util::truncate_str(&session.session_id, 8)
                        )),
                        title: Some(title),
                        working_dir: session.project_path.clone(),
                        provider_key: Some("claude-code".to_string()),
                        model: None,
                        created_at,
                        updated_at,
                        path,
                        messages,
                    });
                }
                records
            }));
        }
        handles
            .into_iter()
            .flat_map(|handle| match handle.join() {
                Ok(records) => records,
                Err(_) => {
                    crate::logging::warn(
                        "session_search claude scan worker panicked; skipping that worker's sessions",
                    );
                    Vec::new()
                }
            })
            .collect()
    })
}

fn external_path_or_raw_matches_query(path: &Path, query: &QueryProfile) -> bool {
    if path_matches_query(&path.to_string_lossy(), query) {
        return true;
    }
    std::fs::read(path)
        .map(|raw| raw_matches_query(&raw, query))
        .unwrap_or(false)
}

fn external_text_matches_query(text: &str, query: &QueryProfile) -> bool {
    jcode_session_types::normalized_session_search_text_matches(&text.to_lowercase(), query)
}
