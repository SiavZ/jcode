// Purpose: Publish recently closed sessions, disk results and fresh groups while optional mobile discovery completes.
// Invariants: Respect receiver shutdown and retain local results on discovery failure and recently closed IDs across refreshes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/session/window_closures.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_helpers_01.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_load_threads.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/session_load.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// └── crates/jcode-tui/src/tui/session_picker/standalone.rs
use crate::collect_recent_files_recursive;
use crate::id::{extract_session_name, session_icon};
#[path = "loading_opencode.rs"]
mod opencode;

use crate::message::Role;
use crate::registry::{self, ServerInfo};
use crate::session::{self, CrashedSessionsInfo, Session, SessionStatus, StoredDisplayRole};
use crate::storage;
use anyhow::Result;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{
    DEFAULT_SESSION_SCAN_LIMIT, MAX_SESSION_SCAN_LIMIT, MIN_SESSION_SCAN_LIMIT, PreviewMessage,
    ResumeTarget, SEARCH_CONTENT_BUDGET_BYTES, ServerGroup, SessionInfo, SessionSource,
};

mod mobile_inventory;

#[cfg(test)]
const TRANSCRIPT_SEARCH_CHUNK_BYTES: usize = 64 * 1024;

#[path = "session_load_threads.rs"]
mod session_load_threads;
use session_load_threads::session_load_thread_count;

#[path = "loading_search_text.rs"]
mod search_text;
use super::transcript_search::source::{BucketSink, Source, Walk, message_role_source, push_mark};
pub(super) use super::transcript_search::source::{SourceBuckets, search_query_tokens};
use search_text::{MESSAGE_SEARCH_EXCERPT_BYTES, build_search_index_from_summary};
pub(super) use search_text::{
    build_classified_search_index, build_search_index, classified_search_excerpt,
    classify_json_into, raw_value_display_text,
};
mod candidates;
mod claude_codex;
mod cursor;
mod disk_cache;
mod external;
#[path = "loading_helpers_01.rs"]
mod grouped;
mod inventory;
mod messages;
mod native;
mod opencode_db;
mod pi_sessions;
#[cfg(test)]
pub(super) use candidates::collect_recent_session_stems;
use candidates::*;
pub(super) use claude_codex::{
    load_claude_code_external_preview, load_claude_code_external_preview_by_id,
    load_codex_external_preview, load_codex_external_preview_by_id,
};
#[cfg(test)]
pub(super) use claude_codex::{
    load_claude_code_preview, load_claude_code_preview_from_path, load_codex_preview_from_path,
};
use claude_codex::{load_external_claude_code_sessions, load_external_codex_sessions};
pub(super) use cursor::load_cursor_external_preview;
use cursor::load_external_cursor_sessions;
pub(crate) use disk_cache::default_true;
pub use disk_cache::load_cached_sessions_grouped;
#[cfg(test)]
use disk_cache::{
    GroupedSessionListDiskCache, SESSION_LIST_DISK_CACHE_VERSION, grouped_session_list_disk_cache,
    session_list_disk_cache_is_usable,
};
use disk_cache::{
    include_external_sessions, include_old_saved_sessions_on_initial_load, session_scan_limit,
    write_grouped_session_list_disk_cache,
};
use external::*;
pub(super) use external::{ExternalPreview, PREVIEW_MESSAGE_LIMIT};
#[cfg(test)]
pub(crate) use grouped::load_external_cli_sessions_grouped;
pub use grouped::{load_servers, load_sessions_grouped};
use inventory::load_sessions_inner;
#[cfg(test)]
use inventory::{
    cloud_session_stub, include_cloud_sessions, limit_sessions_by_recency,
    set_before_session_list_cache_publish_hook,
};
pub use inventory::{invalidate_session_list_cache, load_sessions};
use messages::*;
#[cfg(test)]
use native::load_session_summary;
use native::parse_jcode_session_info;
pub(super) use native::{
    build_messages_preview, build_messages_preview_with_offset, crashed_sessions_from_all_sessions,
};
use opencode::{load_legacy_opencode_sessions, load_opencode_session_info};
use opencode_db::load_external_opencode_sessions;
#[cfg(test)]
use opencode_db::load_opencode_db_preview;
pub(super) use opencode_db::load_opencode_external_preview;
#[cfg(test)]
pub(super) use opencode_db::load_opencode_preview_from_path;
use pi_sessions::load_external_pi_sessions;
pub(super) use pi_sessions::load_pi_external_preview;

/// Recover the exact recently closed sessions without enumerating historical
/// transcripts or waiting for the large search cache to deserialize.
fn load_recently_closed_sessions() -> Vec<SessionInfo> {
    let window = Duration::from_secs(crate::config::config().display.resume_recent_close_seconds);
    let closures = session::recent_window_closures(window);
    if closures.is_empty() {
        return Vec::new();
    }
    let Ok(home) = storage::jcode_dir() else {
        return Vec::new();
    };
    let sessions_dir = home.join("sessions");
    let catchup = crate::catchup::CatchupSeenSnapshot::load();
    let mut ids: Vec<_> = closures.into_iter().collect();
    ids.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    parallel_map(ids, |(id, _)| {
        parse_jcode_session_info(&sessions_dir, &id, &catchup)
    })
    .into_iter()
    .flatten()
    .collect()
}

/// Shared staged loader for the standalone and in-session pickers. A just-closed
/// session is actionable before loading either the cache or the historical list.
pub(crate) fn send_session_list_updates(sender: std::sync::mpsc::Sender<super::SessionListUpdate>) {
    send_session_list_updates_with_discovery(
        sender,
        mobile_inventory::available(),
        mobile_inventory::refresh,
    );
}

fn send_session_list_updates_with_discovery(
    sender: std::sync::mpsc::Sender<super::SessionListUpdate>,
    discovery_available: bool,
    refresh: impl FnOnce() -> Result<bool>,
) {
    let recent = load_recently_closed_sessions();
    if !recent.is_empty()
        && sender
            .send(super::SessionListUpdate::Cached((
                Vec::new(),
                recent.clone(),
            )))
            .is_err()
    {
        return;
    }
    if let Some((mut groups, mut orphans)) = load_cached_sessions_grouped() {
        // Do not let an older cached snapshot remove or roll back the recovered
        // session while the full refresh is still running.
        let ids: HashSet<_> = recent.iter().map(|s| s.id.as_str()).collect();
        for group in &mut groups {
            group.sessions.retain(|s| !ids.contains(s.id.as_str()));
        }
        orphans.retain(|s| !ids.contains(s.id.as_str()));
        orphans.extend(recent.iter().cloned());
        if sender
            .send(super::SessionListUpdate::Cached((groups, orphans)))
            .is_err()
        {
            return;
        }
    }
    let result = load_sessions_grouped().map(|(groups, mut orphans)| {
        // A long-idle transcript can fall outside the bounded historical scan.
        // Keep it recoverable after the full refresh too, without replacing a
        // newer snapshot when that scan did include it.
        let loaded: HashSet<_> = orphans
            .iter()
            .map(|s| s.id.clone())
            .chain(
                groups
                    .iter()
                    .flat_map(|g| g.sessions.iter().map(|s| s.id.clone())),
            )
            .collect();
        orphans.extend(recent.iter().filter(|s| !loaded.contains(&s.id)).cloned());
        (groups, orphans)
    });
    if !discovery_available {
        let _ = sender.send(super::SessionListUpdate::Fresh(result));
        return;
    }
    // Keep local results immediately usable while account/SSH discovery runs.
    let local = match result {
        Ok(result) => result,
        Err(error) => {
            let _ = sender.send(super::SessionListUpdate::Fresh(Err(error)));
            return;
        }
    };
    if sender
        .send(super::SessionListUpdate::Cached(local.clone()))
        .is_err()
    {
        return;
    }
    let result = match refresh() {
        Ok(true) => {
            invalidate_session_list_cache();
            load_sessions_grouped().map(|(groups, mut orphans)| {
                let loaded: HashSet<_> = orphans
                    .iter()
                    .map(|s| s.id.as_str())
                    .chain(
                        groups
                            .iter()
                            .flat_map(|g| g.sessions.iter().map(|s| s.id.as_str())),
                    )
                    .collect();
                let recovered: Vec<_> = recent
                    .into_iter()
                    .filter(|s| !loaded.contains(s.id.as_str()))
                    .collect();
                orphans.extend(recovered);
                (groups, orphans)
            })
        }
        Ok(false) => Ok(local),
        Err(error) => {
            crate::logging::debug(&format!("Mobile resume discovery unavailable: {error:#}"));
            let _ = sender.send(super::SessionListUpdate::CloudUnavailable(
                "Cloud sessions could not be refreshed. Reopen /resume to retry.".into(),
            ));
            Ok(local)
        }
    };
    let _ = sender.send(super::SessionListUpdate::Fresh(result));
}

#[cfg(test)]
pub(super) fn session_matches_query(session: &SessionInfo, query: &str) -> bool {
    let normalized = query.trim().to_lowercase();
    if normalized.is_empty() {
        return true;
    }

    if session.search_index.contains(&normalized) {
        return true;
    }

    session_transcript_contains_query(session, &normalized)
}

/// Fast in-memory matcher for interactive picker filtering.
///
/// Splits the query into whitespace-separated tokens and requires *every* token
/// to appear somewhere in the session's search index (logical AND, order
/// independent). This is far more forgiving than a single contiguous substring
/// match - `api deploy` now matches a session mentioning "deploy ... api" - while
/// staying cheap: it runs on every keystroke and only does N case-insensitive
/// substring scans over an already-lowercased index.
///
/// This intentionally avoids transcript file I/O. Transcript-backed content can
/// still become searchable after preview load because the picker refreshes the
/// session's cached `search_index` from the loaded preview.
#[cfg(test)]
pub(super) fn session_matches_picker_query(session: &SessionInfo, query: &str) -> bool {
    let tokens = search_query_tokens(query);
    tokens.is_empty()
        || tokens
            .iter()
            .all(|token| session.search_index.contains(token))
}

#[cfg(test)]
fn session_transcript_contains_query(session: &SessionInfo, query_lower: &str) -> bool {
    transcript_paths_for_session(session)
        .into_iter()
        .any(|path| file_contains_case_insensitive_query(&path, query_lower))
}

#[cfg(test)]
fn transcript_paths_for_session(session: &SessionInfo) -> Vec<PathBuf> {
    match &session.resume_target {
        ResumeTarget::JcodeSession { session_id } => {
            let Ok(sessions_dir) = storage::jcode_dir().map(|dir| dir.join("sessions")) else {
                return Vec::new();
            };
            vec![
                sessions_dir.join(format!("{session_id}.json")),
                sessions_dir.join(format!("{session_id}.journal.jsonl")),
            ]
        }
        ResumeTarget::ClaudeCodeSession { session_path, .. }
        | ResumeTarget::CodexSession { session_path, .. }
        | ResumeTarget::PiSession { session_path }
        | ResumeTarget::OpenCodeSession { session_path, .. }
        | ResumeTarget::CursorSession { session_path, .. } => {
            vec![PathBuf::from(session_path)]
        }
    }
}

#[cfg(test)]
fn file_contains_case_insensitive_query(path: &Path, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if !path.exists() {
        return false;
    }

    if query_lower.is_ascii() {
        return file_contains_ascii_case_insensitive(path, query_lower.as_bytes());
    }

    std::fs::read_to_string(path)
        .ok()
        .map(|content| content.to_lowercase().contains(query_lower))
        .unwrap_or(false)
}

#[cfg(test)]
fn file_contains_ascii_case_insensitive(path: &Path, needle_lower: &[u8]) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut reader = BufReader::new(file);
    let overlap = needle_lower.len().saturating_sub(1);
    let mut carry = Vec::with_capacity(overlap);
    let mut buf = vec![0u8; TRANSCRIPT_SEARCH_CHUNK_BYTES];

    loop {
        let read = match reader.read(&mut buf) {
            Ok(0) => return false,
            Ok(read) => read,
            Err(_) => return false,
        };

        let mut window = Vec::with_capacity(carry.len() + read);
        window.extend_from_slice(&carry);
        window.extend_from_slice(&buf[..read]);

        if contains_ascii_case_insensitive_bytes(&window, needle_lower) {
            return true;
        }

        carry.clear();
        let keep = overlap.min(window.len());
        carry.extend_from_slice(&window[window.len().saturating_sub(keep)..]);
    }
}

#[cfg(test)]
fn contains_ascii_case_insensitive_bytes(haystack: &[u8], needle_lower: &[u8]) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if needle_lower.len() > haystack.len() {
        return false;
    }

    haystack.windows(needle_lower.len()).any(|window| {
        window
            .iter()
            .zip(needle_lower.iter())
            .all(|(&hay, &needle)| hay.to_ascii_lowercase() == needle)
    })
}

#[cfg(test)]
#[path = "loading_tests.rs"]
mod tests;

#[cfg(test)]
use search_text::raw_value_search_excerpt;
