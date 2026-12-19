// Purpose: Read optional and required sidecars and recover interrupted writes and restores.
// Invariants: Compare disk state against both recorded sides and avoid overwriting unrelated changes during rollback.
// Outbound module/file tree:
// crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history_apply.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/file_history_load.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/file_history/rewind.rs
// ├── crates/jcode-base/src/file_history/transactions.rs
// ├── crates/jcode-base/src/file_history_conversation.rs
// ├── crates/jcode-base/src/file_history_listing_tests.rs
// ├── crates/jcode-base/src/file_history_tests.rs
// ├── crates/jcode-base/src/file_history_tests/attributes.rs
// └── crates/jcode-base/src/file_history_tests/recovery.rs
use super::*;

fn read_history(dir: &Path) -> Result<History> {
    match fs::read(dir.join("history.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).context("Invalid file checkpoint history"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(History::default()),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn load(dir: &Path) -> Result<History> {
    recover_history(dir, read_history(dir)?)
}

pub(super) fn load_optional(dir: &Path) -> Result<Option<History>> {
    match read_history(dir) {
        Ok(history) => recover_history(dir, history).map(Some),
        Err(error) => {
            crate::logging::warn(&format!(
                "File checkpoints unavailable for {}: {error:#}",
                dir.display()
            ));
            Ok(None)
        }
    }
}

fn recover_history(dir: &Path, mut history: History) -> Result<History> {
    if let Some(pending) = history.pending.take() {
        match state(dir, &pending.path) {
            Ok(actual) => {
                let completed_new_file =
                    pending.before.blob.is_none() && actual.blob == pending.after.blob;
                if !(pending.before.matches(&actual)
                    || pending.after.matches(&actual)
                    || completed_new_file)
                {
                    // Edited externally after an interrupted mutation: keep the
                    // user's file and stop offering to rewind it, as mutate() does.
                    crate::logging::warn(&format!(
                        "Interrupted file mutation conflicts with external changes; file checkpoints disabled for {}",
                        pending.path.display()
                    ));
                    for checkpoint in &mut history.checkpoints {
                        checkpoint.blocked.insert(pending.path.clone());
                    }
                }
                history.expected.insert(pending.path, actual);
            }
            // Replaced by a symlink or directory, or unreadable: stop tracking
            // the path, as checkpoint_with_anchor() does.
            Err(error) => {
                crate::logging::warn(&format!(
                    "File checkpoints disabled for {}: {error:#}",
                    pending.path.display()
                ));
                for checkpoint in &mut history.checkpoints {
                    checkpoint.blocked.insert(pending.path.clone());
                }
                history.expected.remove(&pending.path);
            }
        }
        save(dir, &history)?;
    }
    if !history.restoring.is_empty() {
        if history
            .conversation_commit
            .as_ref()
            .is_some_and(conversation_saved)
        {
            for change in &history.restoring {
                ensure!(
                    change.after.matches(&state(dir, &change.path)?),
                    "Committed rewind conflicts with external changes: {}",
                    change.path.display()
                );
                history
                    .expected
                    .insert(change.path.clone(), change.after.clone());
            }
            history.restoring.clear();
            if let Some(commit) = &history.conversation_commit {
                let boundary = commit.message_index;
                retain_before(&mut history, boundary);
            }
            history.conversation_commit = None;
            save(dir, &history)?;
            return Ok(history);
        }
        // Crash recovery rolls files back to the pre-restore state. Transcript
        // persistence is owned by Agent and must not observe half a restore.
        for change in history.restoring.iter().rev() {
            let actual = state(dir, &change.path)?;
            if change.before.matches(&actual) {
                continue;
            }
            ensure!(
                change.after.matches(&actual),
                "Interrupted restore conflicts with external changes: {}",
                change.path.display()
            );
            apply(dir, change, true)?;
        }
        history.restoring.clear();
        history.conversation_commit = None;
        save(dir, &history)?;
    }
    Ok(history)
}
