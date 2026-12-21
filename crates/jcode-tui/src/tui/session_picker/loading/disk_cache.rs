// Purpose: Serialize borrowed inventories and reparse native rows modified since the cached snapshot.
// Invariants: Match directory, scan limit, saved and external flags, schema and age before returning any cached groups.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/startup_benchmarks.rs
use super::*;

pub(super) fn session_scan_limit() -> usize {
    jcode_env::var("JCODE_SESSION_PICKER_MAX_SESSIONS")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .map(|n| n.clamp(MIN_SESSION_SCAN_LIMIT, MAX_SESSION_SCAN_LIMIT))
        .unwrap_or(DEFAULT_SESSION_SCAN_LIMIT)
}

/// Whether the picker lists transcripts discovered from other agent CLIs.
///
/// On by default (they can be resumed or imported), but it clutters the picker
/// for users who only ever want jcode's own sessions, so `[display]
/// external_sessions = false` (or `JCODE_EXTERNAL_SESSIONS=0`) opts out
/// (issue #674). Checked before spawning the scan threads so opting out also
/// skips the filesystem work.
pub(super) fn include_external_sessions() -> bool {
    crate::config::config().display.external_sessions
}

pub(super) fn include_old_saved_sessions_on_initial_load() -> bool {
    jcode_env::var("JCODE_SESSION_PICKER_INCLUDE_OLD_SAVED")
        .ok()
        .is_some_and(|raw| matches!(raw.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

pub(super) const SESSION_LIST_DISK_CACHE_VERSION: u32 = 6;
const SESSION_LIST_DISK_CACHE_MAX_AGE_SECONDS: i64 = 7 * 24 * 60 * 60;

#[derive(Serialize, Deserialize)]
pub(super) struct GroupedSessionListDiskCache<Groups = Vec<ServerGroup>, Orphans = Vec<SessionInfo>>
{
    pub(super) version: u32,
    pub(super) generated_at: chrono::DateTime<chrono::Utc>,
    pub(super) sessions_dir: PathBuf,
    pub(super) scan_limit: usize,
    pub(super) include_old_saved_sessions: bool,
    /// Part of the cache key for the same reason as
    /// `SessionListCacheEntry::external_sessions`. Defaulted so an older cache
    /// file stays readable (it was written with externals on).
    #[serde(default = "crate::tui::session_picker::loading::default_true")]
    pub(super) external_sessions: bool,
    pub(super) server_groups: Groups,
    pub(super) orphan_sessions: Orphans,
}

pub(crate) fn default_true() -> bool {
    true
}

fn session_list_disk_cache_path() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("cache/session-picker-list-v2.json"))
}

pub(super) fn session_list_disk_cache_is_usable(
    cache: &GroupedSessionListDiskCache,
    sessions_dir: &Path,
    scan_limit: usize,
    want_external: bool,
) -> bool {
    cache.version == SESSION_LIST_DISK_CACHE_VERSION
        && cache.sessions_dir == sessions_dir
        && cache.scan_limit == scan_limit
        && cache.include_old_saved_sessions == include_old_saved_sessions_on_initial_load()
        && cache.external_sessions == want_external
        && chrono::Utc::now()
            .signed_duration_since(cache.generated_at)
            .num_seconds()
            <= SESSION_LIST_DISK_CACHE_MAX_AGE_SECONDS
}

/// Borrow the inventories while writing. Cloning them here duplicates every
/// search index and loaded transcript solely for the duration of serialization.
pub(super) fn grouped_session_list_disk_cache<'a>(
    sessions_dir: &Path,
    scan_limit: usize,
    server_groups: &'a [ServerGroup],
    orphan_sessions: &'a [SessionInfo],
) -> GroupedSessionListDiskCache<&'a [ServerGroup], &'a [SessionInfo]> {
    GroupedSessionListDiskCache {
        version: SESSION_LIST_DISK_CACHE_VERSION,
        generated_at: chrono::Utc::now(),
        sessions_dir: sessions_dir.to_path_buf(),
        scan_limit,
        include_old_saved_sessions: include_old_saved_sessions_on_initial_load(),
        external_sessions: include_external_sessions(),
        server_groups,
        orphan_sessions,
    }
}

pub(super) fn write_grouped_session_list_disk_cache(
    sessions_dir: &Path,
    scan_limit: usize,
    server_groups: &[ServerGroup],
    orphan_sessions: &[SessionInfo],
) {
    let Ok(path) = session_list_disk_cache_path() else {
        return;
    };
    let cache =
        grouped_session_list_disk_cache(sessions_dir, scan_limit, server_groups, orphan_sessions);
    if let Err(err) = storage::write_json_fast(&path, &cache) {
        crate::logging::debug(&format!(
            "failed to write session picker disk cache {}: {}",
            path.display(),
            err
        ));
    }
}

pub fn load_cached_sessions_grouped() -> Option<(Vec<ServerGroup>, Vec<SessionInfo>)> {
    let sessions_dir = storage::jcode_dir().ok()?.join("sessions");
    let scan_limit = session_scan_limit();
    let path = session_list_disk_cache_path().ok()?;
    let cache: GroupedSessionListDiskCache = storage::read_json(&path).ok()?;
    if !session_list_disk_cache_is_usable(
        &cache,
        &sessions_dir,
        scan_limit,
        include_external_sessions(),
    ) {
        return None;
    }
    let mut groups = cache.server_groups;
    let mut orphans = cache.orphan_sessions;
    freshen_cached_sessions(&sessions_dir, cache.generated_at, &mut groups, &mut orphans);
    Some((groups, orphans))
}

/// The disk snapshot is only rewritten by a full picker scan, so sessions that
/// changed since then (new turns, renames, status changes, brand new sessions)
/// would render stale until the slow refresh lands. Re-parse just the files
/// touched after the snapshot so the first frame is already current.
fn freshen_cached_sessions(
    sessions_dir: &Path,
    generated_at: chrono::DateTime<chrono::Utc>,
    groups: &mut [ServerGroup],
    orphans: &mut Vec<SessionInfo>,
) {
    let Some(since) = generated_at
        .timestamp_nanos_opt()
        .and_then(|n| u128::try_from(n).ok())
    else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(sessions_dir) else {
        return;
    };
    let mut raw: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some((stem, _)) = session_file_stem_for_candidate(file_name) else {
            continue;
        };
        if stem.starts_with("imported_") {
            continue;
        }
        raw.push((stem.to_string(), entry.path()));
    }
    let changed: HashSet<String> = parallel_map(raw, |(stem, path)| {
        (path_modified_sort_key(&path) > since).then_some(stem)
    })
    .into_iter()
    .flatten()
    .collect();
    if changed.is_empty() {
        return;
    }
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    let fresh: HashMap<String, SessionInfo> = parallel_map(changed.into_iter().collect(), |stem| {
        parse_jcode_session_info(sessions_dir, &stem, &catchup)
    })
    .into_iter()
    .flatten()
    .map(|info| (info.id.clone(), info))
    .collect();
    let mut fresh = fresh;
    for session in groups
        .iter_mut()
        .flat_map(|g| g.sessions.iter_mut())
        .chain(orphans.iter_mut())
    {
        if let Some(info) = fresh.remove(&session.id) {
            *session = info;
        }
    }
    orphans.extend(fresh.into_values());
}
