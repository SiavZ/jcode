// Purpose: Scan snapshot, journal and todo revisions and upload changed sessions in dirty-first order.
// Invariants: Scope progress to the destination and generation. Fence each chunk, retain retry hints and commit only successful progress.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/host.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync/state.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// ├── crates/jcode-base/src/mobile_sync_incremental_cache.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: sha2 [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/background.rs
// ├── crates/jcode-base/src/mobile_sync_backoff_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/bounded_wire_tests.rs
// ├── crates/jcode-base/src/mobile_sync_tests/images.rs
// ├── crates/jcode-base/src/mobile_sync_tests/notifications.rs
// ├── crates/jcode-base/src/mobile_sync_tests/structured.rs
// └── crates/jcode-base/src/mobile_sync_tests_additional_tests.rs
use super::*;

/// Read the edit counter sidecar written by the harness. Bounded and lenient.
pub(super) fn local_edit_stats(session_path: &Path, id: &str) -> Option<serde_json::Value> {
    let path = session_path
        .parent()?
        .join("edit-stats")
        .join(format!("{id}.json"));
    if std::fs::metadata(&path)
        .map_or_else(
            |error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    crate::logging::warn(&format!("Edit counter metadata unavailable: {error}"));
                }
                None
            },
            Some,
        )?
        .len()
        > 4096
    {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path).map_or_else(
        |error| {
            if error.kind() != std::io::ErrorKind::NotFound {
                crate::logging::warn(&format!("Edit counter read failed: {error}"));
            }
            None
        },
        Some,
    )?)
    .map_or_else(
        |error| {
            crate::logging::warn(&format!("Edit counter data malformed: {error}"));
            None
        },
        Some,
    )?;
    let added = value.get("added")?.as_u64()?;
    let removed = value.get("removed")?.as_u64()?;
    let approximate = value
        .get("approximate")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(serde_json::json!({ "added": added, "removed": removed, "approximate": approximate }))
}

#[cfg(test)]
pub(super) fn incremental_messages(
    session: &Session,
    progress: &SessionProgress,
) -> (Vec<WireMessage>, u64) {
    let rendered = incremental_cache::render(session, progress);
    (rendered.messages, rendered.wire.finish())
}

pub(super) fn session_revision(snapshot: &Path) -> Result<SessionRevision> {
    fn stamp(path: &Path, optional: bool) -> std::io::Result<(u64, u64)> {
        let meta = match std::fs::metadata(path) {
            Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
            result => result?,
        };
        let modified = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos().min(u64::MAX as u128) as u64);
        Ok((modified, meta.len()))
    }
    let id = snapshot
        .file_stem()
        .and_then(|s| s.to_str())
        .context("invalid session path")?;
    let (snapshot_time, snapshot_len) = stamp(snapshot, false)?;
    let (journal_time, journal_len) = stamp(
        &crate::session::session_journal_path_from_snapshot(snapshot),
        true,
    )?;
    let (todo_time, todo_len) = stamp(&crate::todo::todo_path(id)?, true)?;
    let (plan_time, plan_len) = stamp(&crate::todo::plan_path(id)?, true)?;
    let todos = [todo_time, todo_len, plan_time, plan_len];
    Ok(SessionRevision {
        transcript: [
            snapshot_time,
            snapshot_len ^ SNAPSHOT_EPOCH,
            journal_time,
            journal_len,
        ],
        todos: (todos != [0; 4]).then_some(todos),
    })
}

/// Keep unreadable entries visible in the report alongside successful uploads.
pub(super) fn candidate_sessions(
    since_ms: u64,
    pending: &mut BTreeSet<String>,
    report: &mut SyncReport,
) -> Result<Vec<(String, PathBuf, SessionRevision)>> {
    let dir = storage::jcode_dir()?.join("sessions");
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        result => result?,
    };
    for entry in entries {
        let Ok(entry) = entry else {
            report.errors += 1;
            continue;
        };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|id| valid_session_id(id))
        else {
            continue;
        };
        let requested = pending.remove(id);
        match session_revision(&path) {
            Ok(revision) if requested || revision.mtime_ms() >= since_ms => {
                out.push((id.to_owned(), path, revision))
            }
            Ok(_) => {}
            Err(_) => report.errors += 1,
        }
    }
    out.sort_by_key(|(_, _, revision)| std::cmp::Reverse(revision.mtime_ms()));
    Ok(out)
}

/// One incremental sync pass. Safe to call repeatedly.
pub async fn sync_once(client: &reqwest::Client) -> Result<SyncReport> {
    sync_pass(client, true).await
}

pub(super) async fn sync_pass(client: &reqwest::Client, reconcile: bool) -> Result<SyncReport> {
    let mut queue = SyncTiming::new("queue_wait");
    let _pass = SYNC_PASS.lock().await;
    queue.outcome = "acquired";
    drop(queue);
    let mut timing = SyncTiming::new(if reconcile {
        "pass_reconcile"
    } else {
        "pass_incremental"
    });
    timing.outcome = "error";
    // Keep the parsed inventory shared across unchanged passes and fences.
    let mut state = load_state_snapshot();
    if !state.enabled {
        timing.outcome = "skipped_disabled";
        return Ok(SyncReport::default());
    }
    let api_key = crate::subscription_catalog::configured_api_key().with_context(|| {
        timing.outcome = "missing_account";
        "mobile sync needs a Jcode account: run `jcode account login`"
    })?;
    let api_base = subscription_api::configured_api_base();
    use sha2::{Digest, Sha256};
    let digest = Sha256::new()
        .chain_update(&api_base)
        .chain_update([0])
        .chain_update(&api_key)
        .finalize();
    let destination = format!("{digest:x}");
    if state.destination.as_ref() != Some(&destination) {
        // Fence in-flight commits from the old destination, including legacy unscoped progress.
        let _lock = state_lock()?;
        let mut current = load_state();
        if !current.enabled || current.generation != state.generation {
            timing.outcome = "skipped_disabled";
            return Ok(SyncReport::default());
        }
        current.generation = current.generation.wrapping_add(1);
        current.destination = Some(destination);
        current.sessions.clear();
        storage::write_json_secret(&state_path()?, &current)?;
        state = Arc::new(current);
    }
    let mut credential_hash = std::collections::hash_map::DefaultHasher::new();
    api_key.hash(&mut credential_hash);
    let scope = (
        storage::jcode_dir()?,
        state.generation,
        api_base.clone(),
        credential_hash.finish(),
    );
    let mut memory = SYNC_MEMORY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .filter(|cache| cache.scope == scope)
        .unwrap_or_else(|| SyncMemory {
            scope,
            ..Default::default()
        });
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let since = now_ms.saturating_sub(BACKFILL_WINDOW.as_millis() as u64);
    let mut report = SyncReport::default();
    let dirty = std::mem::take(&mut *DIRTY_SESSIONS.lock().unwrap_or_else(|e| e.into_inner()));
    let mut pending = dirty.clone();
    if reconcile {
        pending.extend(memory.failures.keys().cloned());
    }
    let mut candidates = if reconcile {
        candidate_sessions(since, &mut pending, &mut report).inspect_err(|_| {
            for id in &dirty {
                mark_dirty(id);
            }
        })?
    } else {
        Vec::new()
    };
    for id in pending {
        if !valid_session_id(&id) {
            continue;
        }
        let path = crate::session::session_path(&id)?;
        match session_revision(&path) {
            Ok(revision) => candidates.push((id, path, revision)),
            Err(_) => {
                memory.failures.remove(&id);
                report.errors += 1;
            }
        }
    }
    candidates.sort_by_key(|(id, _, revision)| {
        (!dirty.contains(id), std::cmp::Reverse(revision.mtime_ms()))
    });

    let target = scheduler::Target {
        client,
        api_base: &api_base,
        api_key: &api_key,
        generation: state.generation,
        source: session_source(),
        host: host_name()
            .as_deref()
            .map(bounded_metadata)
            .map(str::to_owned),
    };
    let result = scheduler::run(target, state, &mut memory, candidates, dirty, report).await;
    *SYNC_MEMORY.lock().unwrap_or_else(|e| e.into_inner()) = Some(memory);
    let report = result?;
    timing.outcome = if report.errors == 0 {
        "success"
    } else {
        "partial_failure"
    };
    Ok(report)
}

/// Match `RecentSessionMetadata::display_title` precedence:
/// custom_title -> saved save_label -> todo plan title -> generated/prompt title.
pub fn synced_session_title<'a>(
    session: &'a Session,
    todo_title: Option<&'a str>,
) -> Option<&'a str> {
    let non_empty = |value: &'a str| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    };
    session
        .custom_title
        .as_deref()
        .and_then(non_empty)
        .or_else(|| {
            session
                .saved
                .then(|| session.save_label.as_deref().and_then(non_empty))
                .flatten()
        })
        .or_else(|| todo_title.and_then(non_empty))
        .or_else(|| session.title.as_deref().and_then(non_empty))
}
