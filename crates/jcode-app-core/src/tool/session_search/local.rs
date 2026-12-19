// Purpose: Collect recent jcode session snapshots, narrow them with the token index or a parallel raw scan, score candidates in parallel and merge external results into one report.
// Invariants: Scans keep the newest sessions within the scan limit, fall back to a raw scan when the index fails, cap indexed and deserialized candidates with a truncation flag, and skip panicked workers instead of failing the search.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/session_search/local.rs
// ├── crates/jcode-app-core/src/tool/session_search.rs
// ├── crates/jcode-app-core/src/tool/session_search/external.rs
// ├── crates/jcode-app-core/src/tool/session_search/results.rs
// ├── crates/jcode-app-core/src/tool/session_search_filters.rs
// ├── crates/jcode-app-core/src/tool/session_search_grouping.rs
// ├── crates/jcode-app-core/src/tool/session_search_index.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use super::*;

/// Legacy JSON index file superseded by the binary token-hash indexes.
const LEGACY_INDEX_FILE_NAME: &str = "session_search_recent_index_v1.json";

#[derive(Debug, Clone)]
pub(super) struct SessionFileCandidate {
    snapshot_path: PathBuf,
    journal_path: PathBuf,
    pub(super) session_id_hint: String,
    mtime: SystemTime,
}

#[derive(Default)]
struct RawFilterOutcome {
    candidates: Vec<SessionFileCandidate>,
    read_errors: usize,
}

#[derive(Default)]
struct SearchWorkerOutcome {
    results: Vec<SearchResult>,
    parse_errors: usize,
}

#[derive(Default)]
pub(super) struct SessionFileCollection {
    pub(super) files: Vec<SessionFileCandidate>,
    pub(super) truncated: bool,
}

/// Synchronous search across session files with parallel raw pre-filtering and
/// journal-aware session loading.
pub(super) fn search_sessions_blocking(
    sessions_dir: &Path,
    query: &QueryProfile,
    options: &SearchOptions,
    log_session_id: &str,
) -> Result<SearchReport> {
    let mut report = SearchReport::default();
    if !query.is_actionable() {
        return Ok(report);
    }

    if source_matches_filter("jcode", options) {
        let collection = collect_session_files(sessions_dir, options.max_scan_sessions)?;
        report.truncated |= collection.truncated;
        let mut files = collection.files;
        if !files.is_empty() {
            files.sort_unstable_by(|a, b| b.mtime.cmp(&a.mtime));
            report.scanned_jcode_sessions = files.len();

            if !options.include_current {
                files.retain(|candidate| candidate.session_id_hint != options.current_session_id);
            }

            if !files.is_empty() {
                let using_index = !options.exhaustive;
                let mut candidates = if options.exhaustive {
                    let raw_filter_outcomes = filter_candidates_parallel(&files, query);
                    report.read_errors += raw_filter_outcomes
                        .iter()
                        .map(|outcome| outcome.read_errors)
                        .sum::<usize>();
                    raw_filter_outcomes
                        .into_iter()
                        .flat_map(|outcome| outcome.candidates)
                        .collect()
                } else {
                    match jcode_index_candidates(&files, query) {
                        Ok(candidates) => candidates,
                        Err(err) => {
                            crate::logging::warn(&format!(
                                "session_search index unavailable; falling back to raw scan: {err}"
                            ));
                            let raw_filter_outcomes = filter_candidates_parallel(&files, query);
                            report.read_errors += raw_filter_outcomes
                                .iter()
                                .map(|outcome| outcome.read_errors)
                                .sum::<usize>();
                            raw_filter_outcomes
                                .into_iter()
                                .flat_map(|outcome| outcome.candidates)
                                .collect()
                        }
                    }
                };
                candidates.sort_unstable_by(|a, b| b.mtime.cmp(&a.mtime));
                report.candidate_jcode_sessions = candidates.len();
                if using_index {
                    let indexed_budget = indexed_candidate_budget(options);
                    if candidates.len() > indexed_budget {
                        candidates.truncate(indexed_budget);
                        report.truncated = true;
                    }
                }
                if candidates.len() > MAX_DESERIALIZE {
                    candidates.truncate(MAX_DESERIALIZE);
                    report.truncated = true;
                }

                let search_outcomes = score_candidates_parallel(&candidates, query, options);
                report.parse_errors += search_outcomes
                    .iter()
                    .map(|outcome| outcome.parse_errors)
                    .sum::<usize>();
                report.results.extend(
                    search_outcomes
                        .into_iter()
                        .flat_map(|outcome| outcome.results),
                );
            }
        }
    }

    if options.include_external {
        let external_report = search_external_sessions(query, options);
        report.scanned_external_sessions += external_report.scanned_external_sessions;
        report
            .external_sources
            .extend(external_report.external_sources);
        report.read_errors += external_report.read_errors;
        report.parse_errors += external_report.parse_errors;
        report.truncated |= external_report.truncated;
        report.results.extend(external_report.results);
    }

    if report.read_errors > 0 || report.parse_errors > 0 {
        crate::logging::warn(&format!(
            "[tool:session_search] skipped unreadable or invalid session files in session {} (read_errors={} parse_errors={})",
            log_session_id, report.read_errors, report.parse_errors
        ));
    }

    report.results.sort_unstable_by(compare_results);
    report.results = group_and_limit_results(report.results, options);
    Ok(report)
}

pub(super) fn collect_session_files(
    sessions_dir: &Path,
    max_scan_sessions: usize,
) -> Result<SessionFileCollection> {
    let mut timestamped: BinaryHeap<Reverse<(u64, PathBuf, String)>> = BinaryHeap::new();
    let mut untimestamped = Vec::new();
    let mut truncated = false;
    if !sessions_dir.exists() {
        return Ok(SessionFileCollection::default());
    }
    for entry in std::fs::read_dir(sessions_dir)?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
        else {
            continue;
        };
        if let Some(timestamp_ms) = session_id_timestamp_ms(&stem) {
            timestamped.push(Reverse((timestamp_ms, path, stem)));
            if timestamped.len() > max_scan_sessions {
                timestamped.pop();
                truncated = true;
            }
        } else {
            untimestamped.push((path, stem));
        }
    }

    let mut files =
        Vec::with_capacity(timestamped.len() + untimestamped.len().min(max_scan_sessions));
    for Reverse((timestamp_ms, path, stem)) in timestamped.into_sorted_vec() {
        let journal_path = session_journal_path_from_snapshot(&path);
        files.push(SessionFileCandidate {
            snapshot_path: path,
            journal_path,
            session_id_hint: stem,
            mtime: system_time_from_unix_millis(timestamp_ms),
        });
    }

    // Legacy or imported snapshot names may not contain a timestamp. They are
    // uncommon, so only stat these fallback paths instead of every session file.
    for (path, stem) in untimestamped {
        let journal_path = session_journal_path_from_snapshot(&path);
        let snapshot_mtime = modified_time_or_epoch(&path);
        let journal_mtime = modified_time_or_epoch(&journal_path);
        files.push(SessionFileCandidate {
            snapshot_path: path,
            journal_path,
            session_id_hint: stem,
            mtime: snapshot_mtime.max(journal_mtime),
        });
    }

    if files.len() > max_scan_sessions {
        files.sort_unstable_by(|a, b| b.mtime.cmp(&a.mtime));
        files.truncate(max_scan_sessions);
        truncated = true;
    }

    Ok(SessionFileCollection { files, truncated })
}

fn session_id_timestamp_ms(session_id: &str) -> Option<u64> {
    session_id.split('_').find_map(|part| {
        (part.len() == 13)
            .then(|| part.parse::<u64>().ok())
            .flatten()
    })
}

fn system_time_from_unix_millis(timestamp_ms: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(timestamp_ms)
}

/// Remove the superseded JSON index once so it stops taking up space.
pub(super) fn remove_legacy_index() {
    if let Ok(dir) = index_dir() {
        let _ = std::fs::remove_file(dir.join(LEGACY_INDEX_FILE_NAME));
    }
}

/// Build/update the incremental jcode session index and return the candidate
/// subset of `files` that plausibly match `query`.
pub(super) fn jcode_index_candidates(
    files: &[SessionFileCandidate],
    query: &QueryProfile,
) -> Result<Vec<SessionFileCandidate>> {
    let index_path = index_dir()?.join("session_search_jcode_index_v2.bin");
    let specs: Vec<IndexFileSpec> = files
        .iter()
        .map(|file| {
            // Journals grow after the snapshot is written, so identity covers
            // both files.
            let (snap_mtime, snap_size) = session_search_index::stat_ms_size(&file.snapshot_path);
            let (journal_mtime, journal_size) =
                session_search_index::stat_ms_size(&file.journal_path);
            IndexFileSpec {
                key: file.session_id_hint.clone(),
                mtime_ms: snap_mtime.max(journal_mtime),
                size: snap_size.wrapping_add(journal_size),
            }
        })
        .collect();

    let index = session_search_index::build_or_update(&index_path, &specs, &|slot| {
        let file = &files[slot];
        let mut read_errors = 0;
        read_candidate_raw(file, &mut read_errors).map(|raw| {
            let mut text = String::with_capacity(file.session_id_hint.len() + 1 + raw.len());
            text.push_str(&file.session_id_hint);
            text.push(' ');
            text.push_str(&String::from_utf8_lossy(&raw));
            text
        })
    })?;

    Ok(index
        .candidate_slots(&query.terms, query.min_term_matches)
        .into_iter()
        .filter_map(|slot| files.get(slot).cloned())
        .collect())
}

fn modified_time_or_epoch(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn filter_candidates_parallel(
    files: &[SessionFileCandidate],
    query: &QueryProfile,
) -> Vec<RawFilterOutcome> {
    if files.is_empty() {
        return Vec::new();
    }
    let thread_count = SCAN_THREADS.min(files.len());
    let chunk_size = files.len().div_ceil(thread_count);

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in files.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut outcome = RawFilterOutcome::default();
                for candidate in chunk {
                    if path_matches_query(&candidate.session_id_hint, query) {
                        outcome.candidates.push(candidate.clone());
                        continue;
                    }

                    let Some(raw) = read_candidate_raw(candidate, &mut outcome.read_errors) else {
                        continue;
                    };
                    if raw_matches_query(&raw, query) {
                        outcome.candidates.push(candidate.clone());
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
                        "session_search raw pre-filter worker panicked; skipping that worker's candidates",
                    );
                    RawFilterOutcome::default()
                }
            })
            .collect()
    })
}

fn read_candidate_raw(
    candidate: &SessionFileCandidate,
    read_errors: &mut usize,
) -> Option<Vec<u8>> {
    let mut raw = match std::fs::read(&candidate.snapshot_path) {
        Ok(data) => data,
        Err(_) => {
            *read_errors += 1;
            return None;
        }
    };

    if candidate.journal_path.exists() {
        match std::fs::read(&candidate.journal_path) {
            Ok(journal) => {
                raw.push(b'\n');
                raw.extend_from_slice(&journal);
            }
            Err(_) => *read_errors += 1,
        }
    }

    Some(raw)
}

fn score_candidates_parallel(
    candidates: &[SessionFileCandidate],
    query: &QueryProfile,
    options: &SearchOptions,
) -> Vec<SearchWorkerOutcome> {
    if candidates.is_empty() {
        return Vec::new();
    }
    let thread_count = SCAN_THREADS.min(candidates.len());
    let chunk_size = candidates.len().div_ceil(thread_count);

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in candidates.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                let mut outcome = SearchWorkerOutcome::default();
                for candidate in chunk {
                    match Session::load_from_path(&candidate.snapshot_path) {
                        Ok(session) => {
                            append_session_results(&mut outcome.results, &session, query, options)
                        }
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
                        "session_search scoring worker panicked; skipping that worker's results",
                    );
                    SearchWorkerOutcome::default()
                }
            })
            .collect()
    })
}
