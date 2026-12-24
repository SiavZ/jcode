// Purpose: Create bounded checkpoints, journal tracked mutations, restore files and collect unreachable blobs.
// Invariants: Check external changes before replacement, keep rollback evidence through failure and collect only unreferenced data.
// Outbound module/file tree:
// crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history_acl_tests.rs
// ├── crates/jcode-base/src/file_history_assistant_tests.rs
// ├── crates/jcode-base/src/file_history_link_count.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// ├── crates/jcode-base/src/file_history_tests/permissions.rs
// ├── crates/jcode-base/src/file_history_tests/recovery.rs
// ├── crates/jcode-base/src/file_history_tests/transcript.rs
// └── crates/jcode-base/src/file_history_windows_owner_tests.rs
use super::*;

fn note_external(history: &mut History, path: &Path, actual: &FileState) {
    if history
        .expected
        .get(path)
        .is_some_and(|expected| !expected.matches(actual))
    {
        for checkpoint in &mut history.checkpoints {
            checkpoint.blocked.insert(path.to_owned());
        }
    }
}

pub fn checkpoint(
    session_id: &str,
    message_index: usize,
    prompt: &str,
) -> Result<RewindCheckpoint> {
    checkpoint_with_anchor(session_id, message_index, prompt, None)
}

pub(super) fn checkpoint_with_anchor(
    session_id: &str,
    message_index: usize,
    prompt: &str,
    boundary_message_id: Option<String>,
) -> Result<RewindCheckpoint> {
    let lock = history_lock(session_id);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let dir = directory(session_id)?;
    let mut history = load(&dir)?;
    let mut before = BTreeMap::new();
    for path in history.expected.keys().cloned().collect::<Vec<_>>() {
        let actual = match state(&dir, &path) {
            Ok(actual) => actual,
            Err(error) => {
                for checkpoint in &mut history.checkpoints {
                    checkpoint.blocked.insert(path.clone());
                }
                history.expected.remove(&path);
                crate::logging::warn(&format!(
                    "File checkpoints disabled for {}: {error:#}",
                    path.display()
                ));
                continue;
            }
        };
        note_external(&mut history, &path, &actual);
        history.expected.insert(path.clone(), actual.clone());
        before.insert(path, actual);
    }
    let info = RewindCheckpoint {
        target_kind: jcode_session_types::RewindTargetKind::UserPrompt,
        id: uuid::Uuid::new_v4().to_string(),
        message_index,
        prompt: prompt.to_owned(),
        timestamp: Some(chrono::Utc::now().to_rfc3339()),
        can_restore_files: true,
        changed_file_count: 0,
    };
    history.checkpoints.push(Checkpoint {
        info: info.clone(),
        before,
        blocked: BTreeSet::new(),
        boundary_message_id,
        input_message_id: None,
    });
    let evicted = history.checkpoints.len() > MAX_CHECKPOINTS;
    if evicted {
        let checkpoint = history.checkpoints.remove(0);
        // Also migrate older sidecars that predate independent boundaries.
        if let Some(input_id) = checkpoint.input_message_id {
            history
                .conversation_boundaries
                .entry(input_id)
                .or_insert(ConversationBoundary {
                    message_index: checkpoint.info.message_index,
                    boundary_message_id: checkpoint.boundary_message_id,
                });
        }
    }
    save(&dir, &history)?;
    if evicted {
        collect_blobs_best_effort(&dir, &history);
    }
    Ok(info)
}

pub fn checkpoints(session_id: &str) -> Result<Vec<RewindCheckpoint>> {
    let lock = history_lock(session_id);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let dir = directory(session_id)?;
    let history = load(&dir)?;
    Ok(history
        .checkpoints
        .iter()
        .map(|checkpoint| conversation::checkpoint_info(&history, checkpoint))
        .collect())
}

/// Paths are exposed for the caller to take the same locks as editing tools.
/// Restore still performs a complete fresh preflight under the history lock.
pub fn restore_paths(session_id: &str, checkpoint_id: &str) -> Result<Vec<PathBuf>> {
    let lock = history_lock(session_id);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let history = load(&directory(session_id)?)?;
    let checkpoint = history
        .checkpoints
        .iter()
        .find(|checkpoint| checkpoint.info.id == checkpoint_id)
        .context("Checkpoint not found")?;
    Ok(checkpoint.before.keys().cloned().collect())
}

pub fn restore(session_id: &str, checkpoint_id: &str) -> Result<usize> {
    restore_with_commit(session_id, checkpoint_id, None, || Ok(()))
}

pub(super) fn restore_with_commit(
    session_id: &str,
    checkpoint_id: &str,
    conversation_commit: Option<ConversationCommit>,
    commit: impl FnOnce() -> Result<()>,
) -> Result<usize> {
    let lock = history_lock(session_id);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let dir = directory(session_id)?;
    let mut history = load(&dir)?;
    let checkpoint = history
        .checkpoints
        .iter()
        .find(|checkpoint| checkpoint.info.id == checkpoint_id)
        .context("Checkpoint not found")?;
    ensure!(
        checkpoint.blocked.is_empty(),
        "Checkpoint conflicts with external changes: {}",
        checkpoint
            .blocked
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut changes = Vec::new();
    for (path, desired) in &checkpoint.before {
        let actual = state(&dir, path)?;
        if desired.matches(&actual) {
            continue;
        }
        ensure!(
            history
                .expected
                .get(path)
                .is_some_and(|expected| expected.matches(&actual)),
            "File changed outside tracked tools: {}",
            path.display()
        );
        // Validate every backup before touching any file.
        bytes(&dir, desired)?;
        let mut after = desired.clone();
        if after.blob.is_some() && after.metadata.is_none() {
            // Persist the live metadata in the transaction too, so recovery and
            // subsequent conflict checks know what the legacy restore retained.
            after.metadata = actual.metadata.clone();
        }
        changes.push(Change {
            path: path.clone(),
            before: actual,
            after,
        });
    }
    history.restoring = changes.clone();
    history.conversation_commit = conversation_commit;
    save(&dir, &history)?;
    for change in &changes {
        if let Err(error) = apply(&dir, change, false) {
            // load() performs conflict-checked rollback, retaining the transaction
            // on disk if an external writer prevents safe recovery.
            let rollback = load(&dir);
            return match rollback {
                Ok(_) => Err(error),
                Err(rollback) => {
                    Err(error.context(format!("Restore rollback requires attention: {rollback:#}")))
                }
            };
        }
    }
    if let Err(error) = commit() {
        if history
            .conversation_commit
            .as_ref()
            .is_some_and(conversation_saved)
        {
            // Completing the pending transcript marker can recover a transient
            // snapshot/journal write failure. Finalize the same durable commit.
            load(&dir)?;
            return Ok(changes.len());
        }
        if history.conversation_commit.as_ref().is_some_and(|commit| {
            crate::session::Session::pending_rewind_exists(&commit.session_id)
        }) {
            return Err(error
                .context("Rewind commit is durable but requires recovery before further changes"));
        }
        // A failed save must not make recovery infer a successful transcript
        // commit from an earlier, coincidentally identical boundary.
        history.conversation_commit = None;
        save(&dir, &history)?;
        let rollback = load(&dir);
        return match rollback {
            Ok(_) => Err(error),
            Err(rollback) => {
                Err(error.context(format!("Restore rollback requires attention: {rollback:#}")))
            }
        };
    }
    for change in &changes {
        history
            .expected
            .insert(change.path.clone(), change.after.clone());
    }
    if let Some(commit) = &history.conversation_commit {
        let boundary = commit.message_index;
        retain_before(&mut history, boundary);
    }
    history.restoring.clear();
    history.conversation_commit = None;
    save(&dir, &history)?;
    Ok(changes.len())
}

pub(super) fn mutate(session_id: &str, path: &Path, content: Option<&[u8]>) -> Result<()> {
    let lock = history_lock(session_id);
    let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
    let dir = directory(session_id)?;
    let mut history = load(&dir)?;
    if history.checkpoints.is_empty() {
        return match content {
            Some(bytes) => fs::write(path, bytes).map_err(Into::into),
            None => fs::remove_file(path).map_err(Into::into),
        };
    }
    if aliased_target(path) {
        return apply_file::unrestorable(&dir, &mut history, path, content);
    }
    let path = safe_path(path)?;
    let before = match state(&dir, &path) {
        Ok(before) => before,
        // A writable but unreadable file (mode 0200) has no capturable before-image.
        Err(error) if apply_file::permission_denied(&error) => {
            return apply_file::unrestorable(&dir, &mut history, &path, content);
        }
        Err(error) => return Err(error),
    };
    // Atomic rename must not grant editing rights that an ordinary write-open
    // would deny (read-only mode, ACLs). This open never truncates or writes.
    if content.is_some() && before.blob.is_some() {
        OpenOptions::new().write(true).open(&path)?;
    }
    // New files leave mode and metadata unset: the kernel assigns them on
    // creation, and imposing ours would strip inherited default ACLs.
    let after = FileState {
        blob: content.map(|bytes| store_blob(&dir, bytes)).transpose()?,
        mode: content.and(before.mode),
        metadata: content.and(before.metadata.clone()),
    };
    note_external(&mut history, &path, &before);
    for checkpoint in &mut history.checkpoints {
        checkpoint
            .before
            .entry(path.clone())
            .or_insert_with(|| before.clone());
    }
    let change = Change {
        path: path.clone(),
        before,
        after,
    };
    history.pending = Some(change.clone());
    save(&dir, &history)?;
    // Prepared regular-file writes replace atomically: death during staging
    // leaves the original intact, never a torn in-place truncation.
    let result = apply(&dir, &change, false);
    // A writable existing file may live in a directory where creating the
    // rewind staging sibling is forbidden. Preserve the ordinary write
    // contract and make this path unavailable for future file restoration.
    let result = match (result, content) {
        (Err(error), Some(bytes)) if apply_file::permission_denied(&error) => {
            match fs::write(&path, bytes) {
                Ok(()) => {
                    for checkpoint in &mut history.checkpoints {
                        checkpoint.blocked.insert(path.clone());
                    }
                    Ok(())
                }
                Err(write_error) => Err(write_error.into()),
            }
        }
        (result, _) => result,
    };
    let actual = state(&dir, &path)?;
    if (result.is_ok() && !change.after.matches(&actual))
        || (!change.before.matches(&actual) && !change.after.matches(&actual))
    {
        for checkpoint in &mut history.checkpoints {
            checkpoint.blocked.insert(path.clone());
        }
    }
    history.expected.insert(path, actual);
    history.pending = None;
    save(&dir, &history)?;
    collect_blobs_best_effort(&dir, &history);
    result.map_err(Into::into)
}

fn collect_blobs_best_effort(dir: &Path, history: &History) {
    if let Err(error) = collect_blobs(dir, history) {
        crate::logging::warn(&format!("Checkpoint blob cleanup failed: {error:#}"));
    }
}

fn collect_blobs(dir: &Path, history: &History) -> Result<()> {
    let mut used = BTreeSet::new();
    for state in history.expected.values().chain(
        history
            .checkpoints
            .iter()
            .flat_map(|checkpoint| checkpoint.before.values()),
    ) {
        if let Some(blob) = &state.blob {
            used.insert(blob.clone());
        }
    }
    for change in history.pending.iter().chain(history.restoring.iter()) {
        used.extend(
            change
                .before
                .blob
                .iter()
                .chain(change.after.blob.iter())
                .cloned(),
        );
    }
    let entries = match fs::read_dir(dir.join("blobs")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !used.contains(&entry.file_name().to_string_lossy().into_owned())
            && entry.file_type()?.is_file()
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

pub async fn tracked_write(session_id: &str, path: &Path, content: &[u8]) -> Result<()> {
    let (session_id, path, content) = (session_id.to_owned(), path.to_owned(), content.to_owned());
    tokio::task::spawn_blocking(move || mutate(&session_id, &path, Some(&content))).await?
}

pub async fn tracked_remove(session_id: &str, path: &Path) -> Result<()> {
    let (session_id, path) = (session_id.to_owned(), path.to_owned());
    tokio::task::spawn_blocking(move || mutate(&session_id, &path, None)).await?
}
