// Purpose: Identify recent groups of crashed sessions and recreate selected conversations as recovery sessions.
// Invariants: Exclude already recovered parents, retain the relevant time group and copy only text blocks into recovery history.
// Outbound module/file tree:
// crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests.rs
// ├── crates/jcode-base/src/session/crash/scan.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/lookup.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash/batch_crash_tests.rs
// ├── crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// └── crates/jcode-tui/src/tui/session_picker/loading/native.rs
use super::{Session, SessionStatus, active_pids_dir, session_exists};
use crate::message::{ContentBlock, Role};
use crate::storage;
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashSet;

mod scan;
#[cfg(test)]
use super::lookup::{
    find_session_by_metadata, find_session_by_metadata_impl, find_session_by_name_or_id,
};
pub use scan::find_recent_crashed_sessions;
#[cfg(test)]
use scan::had_streaming_marker;

const RELEVANT_CRASH_GROUP_WINDOW_SECS: i64 = 60;

/// Recover crashed sessions from the most relevant crash group (text-only).
/// Returns new recovery session IDs (most recent first).
pub fn recover_crashed_sessions() -> Result<Vec<String>> {
    recover_crashed_sessions_matching(None)
}

/// Recover the specific crashed sessions chosen by the picker.
///
/// This is intentionally stricter than `recover_crashed_sessions`: the picker has
/// already guessed the relevant crash group, so this avoids restoring stale
/// crashed sessions that happen to still exist on disk.
pub fn recover_crashed_sessions_by_ids(session_ids: &[String]) -> Result<Vec<String>> {
    if session_ids.is_empty() {
        return Ok(Vec::new());
    }
    let allowed: HashSet<String> = session_ids.iter().cloned().collect();
    recover_crashed_sessions_for_allowed_ids(&allowed)
}

fn recover_crashed_sessions_for_allowed_ids(allowed_ids: &HashSet<String>) -> Result<Vec<String>> {
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    if !sessions_dir.exists() {
        return Ok(Vec::new());
    }

    let mut recovered_parents: HashSet<String> = HashSet::new();
    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().map(|e| e == "json").unwrap_or(false)
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && stem.starts_with("session_recovery_")
            && let Ok(session) = Session::load_startup_stub(stem)
            && let Some(parent) = session.parent_id
        {
            recovered_parents.insert(parent);
        }
    }

    let mut crashed = Vec::with_capacity(allowed_ids.len());
    for session_id in allowed_ids {
        if recovered_parents.contains(session_id) || !session_exists(session_id) {
            continue;
        }
        let mut session = Session::load(session_id)?;
        if session.detect_crash() {
            let _ = session.save();
        }
        if matches!(session.status, SessionStatus::Crashed { .. }) {
            crashed.push(session);
        }
    }

    recover_loaded_crashed_sessions(crashed)
}

fn recover_crashed_sessions_matching(allowed_ids: Option<&HashSet<String>>) -> Result<Vec<String>> {
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    if !sessions_dir.exists() {
        return Ok(Vec::new());
    }

    let mut sessions: Vec<Session> = Vec::new();
    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().map(|e| e == "json").unwrap_or(false)
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && let Ok(mut session) = Session::load(stem)
        {
            if session.detect_crash() {
                let _ = session.save();
            }
            sessions.push(session);
        }
    }

    // Track existing recovery sessions to avoid duplicates
    let mut recovered_parents: HashSet<String> = HashSet::new();
    for s in &sessions {
        if s.id.starts_with("session_recovery_")
            && let Some(parent) = s.parent_id.as_ref()
        {
            recovered_parents.insert(parent.clone());
        }
    }

    let mut crashed: Vec<Session> = sessions
        .into_iter()
        .filter(|s| matches!(s.status, SessionStatus::Crashed { .. }))
        .filter(|s| !recovered_parents.contains(&s.id))
        .collect();

    if let Some(allowed_ids) = allowed_ids {
        crashed.retain(|s| allowed_ids.contains(&s.id));
    }

    if crashed.is_empty() {
        return Ok(Vec::new());
    }

    if allowed_ids.is_none() {
        retain_relevant_crash_group(&mut crashed);
    }

    recover_loaded_crashed_sessions(crashed)
}

fn recover_loaded_crashed_sessions(mut crashed: Vec<Session>) -> Result<Vec<String>> {
    crashed.sort_by_key(|session| std::cmp::Reverse(crash_timestamp(session)));

    let mut new_ids = Vec::new();
    for mut old in crashed {
        let new_id = format!("session_recovery_{}", crate::id::new_id("rec"));
        let mut new_session =
            Session::create_with_id(new_id.clone(), Some(old.id.clone()), old.title.clone());
        new_session.custom_title = old.custom_title.clone();
        new_session.working_dir = old.working_dir.clone();
        new_session.provider_key = old.provider_key.clone();
        new_session.route_api_method = old.route_api_method.clone();
        new_session.model = old.model.clone();
        new_session.improve_mode = old.improve_mode;
        new_session.is_canary = old.is_canary;
        new_session.is_debug = old.is_debug;
        new_session.testing_build = old.testing_build.clone();
        new_session.runtime = old.runtime.clone();
        new_session.saved = old.saved;
        new_session.save_label = old.save_label.clone();
        new_session.provider_session_id = None;
        new_session.status = SessionStatus::Closed;

        // Add a recovery header
        new_session.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!(
                    "Recovered from crashed session `{}` ({})",
                    old.id,
                    old.display_name()
                ),
                cache_control: None,
            }],
        );

        for msg in old.messages.drain(..) {
            let kept_blocks: Vec<ContentBlock> = msg
                .content
                .into_iter()
                .filter(|block| matches!(block, ContentBlock::Text { .. }))
                .collect();
            if kept_blocks.is_empty() {
                continue;
            }
            new_session.add_message(msg.role, kept_blocks);
        }

        new_session.save()?;
        new_ids.push(new_id);
    }

    Ok(new_ids)
}

fn crash_timestamp(session: &Session) -> DateTime<Utc> {
    session.last_active_at.unwrap_or(session.updated_at)
}

fn retain_relevant_crash_group(crashed: &mut Vec<Session>) -> Option<DateTime<Utc>> {
    let most_recent = crashed.iter().map(crash_timestamp).max()?;
    let crash_window = Duration::seconds(RELEVANT_CRASH_GROUP_WINDOW_SECS);
    crashed.retain(|s| {
        let delta = most_recent.signed_duration_since(crash_timestamp(s));
        delta >= Duration::zero() && delta <= crash_window
    });
    Some(most_recent)
}

/// Info about crashed sessions pending batch restore
#[derive(Debug, Clone)]
pub struct CrashedSessionsInfo {
    /// Session IDs in the guessed relevant restore group.
    pub session_ids: Vec<String>,
    /// Display names of sessions in the guessed relevant restore group.
    pub display_names: Vec<String>,
    /// When the most recent crash occurred
    pub most_recent_crash: DateTime<Utc>,
    /// Crashed sessions excluded because they were outside the relevant group.
    pub omitted_crashed_count: usize,
}

/// Detect crashed sessions that can be batch restored.
/// Returns info about crashed sessions within the crash window (60 seconds),
/// excluding any that have already been recovered.
pub fn detect_crashed_sessions() -> Result<Option<CrashedSessionsInfo>> {
    let sessions_dir = storage::jcode_dir()?.join("sessions");
    if !sessions_dir.exists() {
        return Ok(None);
    }

    let mut sessions: Vec<Session> = Vec::new();
    for entry in std::fs::read_dir(&sessions_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().map(|e| e == "json").unwrap_or(false)
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && let Ok(mut session) = Session::load(stem)
        {
            if session.detect_crash() {
                let _ = session.save();
            }
            sessions.push(session);
        }
    }

    // Track existing recovery sessions to avoid showing already-recovered crashes
    let mut recovered_parents: HashSet<String> = HashSet::new();
    for s in &sessions {
        if s.id.starts_with("session_recovery_")
            && let Some(parent) = s.parent_id.as_ref()
        {
            recovered_parents.insert(parent.clone());
        }
    }

    // Filter to crashed sessions that haven't been recovered
    let mut crashed: Vec<Session> = sessions
        .into_iter()
        .filter(|s| matches!(s.status, SessionStatus::Crashed { .. }))
        .filter(|s| !recovered_parents.contains(&s.id))
        .collect();

    if crashed.is_empty() {
        return Ok(None);
    }

    let total_unrecovered_crashed = crashed.len();
    let most_recent = retain_relevant_crash_group(&mut crashed).unwrap_or_else(Utc::now);

    if crashed.is_empty() {
        return Ok(None);
    }

    // Sort by most recent first
    crashed.sort_by_key(|session| std::cmp::Reverse(crash_timestamp(session)));

    let session_ids: Vec<String> = crashed.iter().map(|s| s.id.clone()).collect();
    let display_names: Vec<String> = crashed
        .iter()
        .map(|s| s.display_name().to_string())
        .collect();

    Ok(Some(CrashedSessionsInfo {
        session_ids,
        display_names,
        most_recent_crash: most_recent,
        omitted_crashed_count: total_unrecovered_crashed.saturating_sub(crashed.len()),
    }))
}

#[cfg(test)]
mod batch_crash_tests;
