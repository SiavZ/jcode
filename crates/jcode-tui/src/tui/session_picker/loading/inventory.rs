// Purpose: Merge bounded native windows, parallel external scans and locally known cloud leases into the resume inventory.
// Invariants: Keep separate visible and debug limits, honor external opt-out and never republish an invalidated cache generation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/session_lease.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: anyhow [runtime]
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/ranking.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/startup_benchmarks.rs
use super::*;

const SESSION_LIST_CACHE_TTL: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct SessionListCacheEntry {
    loaded_at: Instant,
    sessions_dir: PathBuf,
    scan_limit: usize,
    /// Part of the cache key: toggling `display.external_sessions` must not
    /// serve a stale list that still contains (or still omits) other CLIs'
    /// transcripts.
    external_sessions: bool,
    sessions: Vec<SessionInfo>,
}

#[derive(Default)]
struct SessionListCacheState {
    generation: u64,
    entry: Option<SessionListCacheEntry>,
}

fn session_list_cache() -> &'static Mutex<SessionListCacheState> {
    static CACHE: OnceLock<Mutex<SessionListCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SessionListCacheState::default()))
}

pub fn invalidate_session_list_cache() {
    if let Ok(mut state) = session_list_cache().lock() {
        state.generation = state.generation.wrapping_add(1);
        state.entry = None;
    }
}

#[cfg(test)]
type PublishHook = Box<dyn Fn() + Send>;

#[cfg(test)]
fn before_session_list_cache_publish_hook() -> &'static Mutex<Option<PublishHook>> {
    static HOOK: OnceLock<Mutex<Option<PublishHook>>> = OnceLock::new();
    HOOK.get_or_init(|| Mutex::new(None))
}

#[cfg(test)]
fn run_before_session_list_cache_publish_hook() {
    if let Ok(hook) = before_session_list_cache_publish_hook().lock()
        && let Some(hook) = hook.as_ref()
    {
        hook();
    }
}

#[cfg(test)]
pub(crate) fn set_before_session_list_cache_publish_hook(hook: Option<Box<dyn Fn() + Send>>) {
    if let Ok(mut slot) = before_session_list_cache_publish_hook().lock() {
        *slot = hook;
    }
}

pub fn load_sessions() -> Result<Vec<SessionInfo>> {
    load_sessions_inner(false)
}

pub(super) fn load_sessions_inner(bypass_cache: bool) -> Result<Vec<SessionInfo>> {
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    let scan_limit = session_scan_limit();
    let want_external = include_external_sessions();

    let cache_generation = if let Ok(state) = session_list_cache().lock() {
        if !bypass_cache
            && let Some(entry) = state.entry.as_ref()
            && entry.sessions_dir == sessions_dir
            && entry.scan_limit == scan_limit
            && entry.external_sessions == want_external
            && entry.loaded_at.elapsed() <= SESSION_LIST_CACHE_TTL
        {
            return Ok(entry.sessions.clone());
        }
        state.generation
    } else {
        0
    };

    let candidates = if sessions_dir.exists() {
        // Keep startup responsive by avoiding `session_has_history` here. That helper parses
        // snapshots/journals, and `load_session_summary` below parses the same files again.
        // Instead, gather a recency-ordered candidate window cheaply from metadata and let the
        // single summary pass filter empty sessions while filling up to `scan_limit` entries.
        let mut candidates =
            collect_recent_session_candidates(&sessions_dir, session_candidate_window(scan_limit))?;
        if include_old_saved_sessions_on_initial_load() {
            let mut seen: HashSet<String> = candidates.iter().cloned().collect();
            for stem in collect_saved_session_candidates(&sessions_dir)? {
                if seen.insert(stem.clone()) {
                    candidates.push(stem);
                }
            }
        }
        candidates
    } else {
        Vec::new()
    };

    // Loading the catch-up "seen" state once (instead of per session) avoids
    // re-reading and re-parsing `catchup_seen.json` for every candidate.
    let catchup_seen = crate::catchup::CatchupSeenSnapshot::load();
    let sessions_dir_ref = &sessions_dir;
    let catchup_ref = &catchup_seen;

    let (mut sessions, external_sessions) = std::thread::scope(|scope| {
        // One handle for all five external scans (they fan out internally), so
        // the opt-out is a single branch and external work still overlaps the
        // jcode session parsing below.
        let external_handle =
            scope.spawn(move || load_external_sessions(want_external, scan_limit));

        // Phase 1: walk the recency-ordered candidates in parallel windows until
        // we have collected `scan_limit` non-empty sessions. `boundary` marks the
        // candidate index where the serial fill would start applying the saved
        // gate, so beyond it we only keep saved sessions (Phase 2). Parsing each
        // window in parallel keeps the per-file JSON cost off the critical path.
        //
        // Windows are sized to `scan_limit`: only the final window (the one that
        // crosses `scan_limit`) can over-parse, so wasted work is bounded to a
        // single window's worth of candidates while still parallelizing widely.
        let mut sessions: Vec<SessionInfo> = Vec::new();
        // Debug/canary sessions are hidden in the default picker view. Do not let a
        // burst of self-dev or swarm workers consume the entire recency budget and
        // crowd out ordinary sessions. Keep a separate bounded debug budget so the
        // test-session toggle still has useful recent entries without making the
        // default list appear to jump from a handful of Jcode rows straight to old
        // external transcripts.
        let mut visible_session_count = 0usize;
        let mut debug_session_count = 0usize;
        let mut boundary = candidates.len();
        let window = scan_limit.max(1);
        let mut start = 0;
        'fill: while start < candidates.len() {
            let end = (start + window).min(candidates.len());
            let batch = candidates[start..end].to_vec();
            let parsed = parallel_map(batch, move |stem| {
                parse_jcode_session_info(sessions_dir_ref, &stem, catchup_ref)
            });
            for (offset, parsed_session) in parsed.into_iter().enumerate() {
                if let Some(info) = parsed_session {
                    if info.is_debug {
                        if debug_session_count < scan_limit {
                            debug_session_count += 1;
                            sessions.push(info);
                        }
                    } else {
                        visible_session_count += 1;
                        sessions.push(info);
                    }
                    if visible_session_count >= scan_limit {
                        boundary = start + offset + 1;
                        break 'fill;
                    }
                }
            }
            start = end;
        }

        // Phase 2: beyond the fill boundary the serial loader only keeps saved
        // sessions. Compute the cheap saved tail-gate across the remaining
        // candidates in parallel, then fully parse just the gate-passers.
        if boundary < candidates.len() {
            let tail: Vec<String> = candidates[boundary..].to_vec();
            let gate_passers: Vec<String> = parallel_map(tail, move |stem| {
                let path = sessions_dir_ref.join(format!("{stem}.json"));
                session_snapshot_or_journal_has_saved_metadata(&path).then_some(stem)
            })
            .into_iter()
            .flatten()
            .collect();
            let saved_sessions = parallel_map(gate_passers, move |stem| {
                parse_jcode_session_info(sessions_dir_ref, &stem, catchup_ref)
            });
            sessions.extend(saved_sessions.into_iter().flatten());
        }

        (
            sessions,
            external_handle.join().unwrap_or_else(|_| {
                crate::logging::debug("External session loader thread failed");
                Vec::new()
            }),
        )
    });
    sessions.extend(external_sessions);

    // A moved session's local snapshot stops changing. Keep it discoverable
    // even after it falls outside the recency window, without waking the host
    // or making an SSH connection just to open the picker.
    include_cloud_sessions(&sessions_dir, &catchup_seen, &mut sessions);

    limit_sessions_by_recency(&mut sessions, scan_limit);

    #[cfg(test)]
    run_before_session_list_cache_publish_hook();

    if let Ok(mut state) = session_list_cache().lock()
        && state.generation == cache_generation
    {
        state.entry = Some(SessionListCacheEntry {
            loaded_at: Instant::now(),
            sessions_dir,
            scan_limit,
            external_sessions: want_external,
            sessions: sessions.clone(),
        });
    }

    Ok(sessions)
}

/// Apply a single visible budget after merging every source. Hidden test sessions
/// have their own bounded budget so toggling them remains useful without pushing
/// ordinary conversations out of the most recent results. Saved and cloud
/// sessions compete by recency too, rather than reserving extra visible slots.
pub(super) fn limit_sessions_by_recency(sessions: &mut Vec<SessionInfo>, limit: usize) {
    sessions.sort_by_cached_key(|s| std::cmp::Reverse(super::super::session_resume_time(s)));
    let mut visible = 0;
    let mut debug = 0;
    sessions.retain(|session| {
        let count = if session.is_debug {
            &mut debug
        } else {
            &mut visible
        };
        *count += 1;
        *count <= limit
    });
}

/// Scan every supported foreign agent CLI in parallel, or nothing at all when
/// the user opted out via `display.external_sessions` (issue #674). Returning
/// early skips the filesystem work entirely rather than filtering afterwards.
fn load_external_sessions(enabled: bool, scan_limit: usize) -> Vec<SessionInfo> {
    if !enabled {
        return Vec::new();
    }
    std::thread::scope(|scope| {
        let claude = scope.spawn(|| load_external_claude_code_sessions(scan_limit));
        let codex = scope.spawn(|| load_external_codex_sessions(scan_limit));
        let pi = scope.spawn(|| load_external_pi_sessions(scan_limit));
        let opencode = scope.spawn(|| load_external_opencode_sessions(scan_limit));
        let cursor = scope.spawn(|| load_external_cursor_sessions(scan_limit));

        let mut external = Vec::new();
        for handle in [claude, codex, pi, opencode, cursor] {
            match handle.join() {
                Ok(sessions) => external.extend(sessions),
                Err(_) => crate::logging::warn("External session loader panicked"),
            }
        }
        external
    })
}

pub(super) fn include_cloud_sessions(
    sessions_dir: &Path,
    catchup_seen: &crate::catchup::CatchupSeenSnapshot,
    sessions: &mut Vec<SessionInfo>,
) {
    let Some(entries) = storage::session_leases_dir().and_then(|dir| std::fs::read_dir(dir).ok())
    else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let Some(lease) = storage::read_session_lease(id) else {
            continue;
        };
        let Some(host) = lease
            .away_host
            .as_ref()
            .filter(|host| !host.trim().is_empty())
        else {
            continue;
        };
        if lease.session_id != id {
            continue;
        }
        if !sessions.iter().any(|session| session.id == id) {
            let session = parse_jcode_session_info(sessions_dir, id, catchup_seen)
                .unwrap_or_else(|| cloud_session_stub(&lease));
            sessions.push(session);
        }
        if let Some(session) = sessions.iter_mut().find(|session| session.id == id) {
            // A migrated local snapshot is historical. Verified cloud metadata
            // must win for display, project scoping, sorting, and search.
            if let Some(title) = mobile_inventory::title(id) {
                session.title = title;
                session.working_dir = lease.repo_root.clone();
                if let Ok(updated_at) = chrono::DateTime::parse_from_rfc3339(&lease.updated_at) {
                    let updated_at = updated_at.with_timezone(&chrono::Utc);
                    session.last_message_time = updated_at;
                    session.last_active_at = Some(updated_at);
                    session.needs_catchup =
                        catchup_seen.needs_catchup(id, updated_at, &session.status);
                }
                session.search_index = build_search_index_from_summary(
                    id,
                    &session.short_name,
                    &session.title,
                    session.working_dir.as_deref(),
                    session.save_label.as_deref(),
                    &session.search_index,
                );
            }
            session.server_name = Some(format!("cloud: {host}"));
            session.server_icon = Some("☁".to_string());
            // Host metadata, not transcript text from the preceding section.
            push_mark(&mut session.search_index, Source::Other);
            session
                .search_index
                .push_str(&format!("cloud {}", host.to_lowercase()));
        }
    }
}

/// A migration can leave only a lease or a hidden handoff notice locally.
/// The ownership record is enough to attach without inventing transcript data.
pub(super) fn cloud_session_stub(lease: &storage::SessionLease) -> SessionInfo {
    let id = &lease.session_id;
    let short_name = extract_session_name(id).unwrap_or(id).to_string();
    let updated_at = chrono::DateTime::parse_from_rfc3339(&lease.updated_at)
        .map(|time| time.with_timezone(&chrono::Utc))
        .unwrap_or_default();
    let title =
        mobile_inventory::title(id).unwrap_or_else(|| format!("{short_name} (cloud session)"));
    let search_index = build_search_index(
        id,
        &short_name,
        &title,
        lease.repo_root.as_deref(),
        None,
        &[],
    );
    SessionInfo {
        id: id.clone(),
        parent_id: None,
        icon: session_icon(&short_name).to_string(),
        short_name,
        title,
        message_count: 0,
        user_message_count: 0,
        assistant_message_count: 0,
        created_at: updated_at,
        last_message_time: updated_at,
        last_active_at: Some(updated_at),
        working_dir: lease.repo_root.clone(),
        model: None,
        provider_key: None,
        is_canary: false,
        is_debug: false,
        saved: false,
        save_label: None,
        status: SessionStatus::Closed,
        needs_catchup: false,
        estimated_tokens: 0,
        first_user_prompt: None,
        messages_preview: Vec::new(),
        search_index,
        server_name: None,
        server_icon: None,
        source: SessionSource::Jcode,
        resume_target: ResumeTarget::JcodeSession {
            session_id: id.clone(),
        },
        external_path: None,
        user_intention: None,
        todo_statuses: Vec::new(),
    }
}
