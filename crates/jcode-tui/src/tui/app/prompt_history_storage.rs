// Purpose: Read, lock, append, compact and backfill session-specific JSONL recall.
// Invariants: Keep SSH recall local to the attachment, recover missing primaries and bound stored count and encoded size.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage_tests.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: hex [runtime]
// ├── external: local filesystem [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/prompt_history_storage.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_cache_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_failed_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_order_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_peer.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_saved_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_storage_tests.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_writer.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_peer_owner.rs
// └── crates/jcode-tui/src/tui/app/tests/ssh_remote.rs
//! bound and serialize session prompt journals across attached clients.
/// Hard cap on persisted history entries (after dedupe, newest kept).
pub(crate) const MAX_PERSISTED_PROMPTS: usize = 1000;
/// Bound journal reads and retained recall while keeping full submitted prompts.
pub(super) const MAX_PERSISTED_BYTES: usize = 32 * 1024 * 1024;
use std::path::{Path, PathBuf};

pub(crate) fn history_file_path(session_id: &str) -> Option<PathBuf> {
    if crate::tui::is_ssh_remote() {
        // Keep recall in-memory for this attachment, not mixed with local hosts.
        return None;
    }
    match crate::storage::jcode_dir() {
        Ok(dir) => Some(
            dir.join("prompt-history")
                .join(format!("{}.jsonl", hex::encode(session_id))),
        ),
        Err(error) => {
            crate::logging::warn(&format!("Prompt journal directory unavailable: {error}"));
            None
        }
    }
}

/// Load persisted prompts (oldest to newest), deduped and capped.
pub(crate) fn load_from_path(path: &Path) -> Vec<String> {
    let Ok(entries) = read_history(path) else {
        return Vec::new();
    };
    entries
}

pub(super) fn read_history(path: &Path) -> std::io::Result<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::File::open(path.with_extension("bak"))?
        }
        Err(error) => return Err(error),
    };
    let start = file
        .metadata()?
        .len()
        .saturating_sub(MAX_PERSISTED_BYTES as u64);
    let prefix = u64::from(start > 0);
    file.seek(SeekFrom::Start(start - prefix))?;
    let mut bytes = Vec::new();
    file.take(MAX_PERSISTED_BYTES as u64 + prefix)
        .read_to_end(&mut bytes)?;
    // Include the preceding byte so an aligned complete line is not discarded.
    let offset = if start > 0 {
        bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |index| index + 1)
    } else {
        0
    };
    let content = std::str::from_utf8(&bytes[offset..])
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let mut invalid = 0;
    let entries = content
        .lines()
        .filter_map(|line| match serde_json::from_str::<String>(line) {
            Ok(entry) => Some(entry),
            Err(_) => {
                invalid += 1;
                None
            }
        })
        .filter(|entry| !entry.trim().is_empty())
        .collect();
    if invalid > 0 {
        crate::logging::warn(&format!("Skipped {invalid} invalid prompt journal entries"));
    }
    let mut entries = dedupe_keep_last(entries);
    cap_history(&mut entries);
    Ok(entries)
}

pub(super) fn lock_history(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Compaction replaces the journal inode, so lock a stable sibling instead.
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    // Recover before create/append can hide a staged-away journal.
    if !path.try_exists()? {
        match std::fs::rename(path.with_extension("bak"), path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(file)
}

/// Append an explicit submission under the same lock as historical backfills.
#[cfg(test)]
pub(crate) fn append_to_path(path: &Path, text: &str) {
    drop(append_submission_locked(path, text));
}

pub(super) fn append_submission_locked(path: &Path, text: &str) -> Option<std::fs::File> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lock = match lock_history(path) {
        Ok(lock) => lock,
        Err(error) => {
            crate::logging::warn(&format!(
                "prompt history: cannot lock {}: {error}",
                path.display()
            ));
            return None;
        }
    };
    if let Err(error) = append_locked(path, std::iter::once(text)) {
        crate::logging::warn(&format!("prompt history: append failed: {error}"));
        return None;
    }
    Some(lock)
}

/// Preserve disk recency when a client's cached historical snapshot is stale.
#[cfg(test)]
pub(in crate::tui::app) fn append_snapshot_to_path(path: &Path, entries: &[String]) {
    drop(append_snapshot_locked(path, entries));
}

pub(super) fn append_snapshot_locked(
    path: &Path,
    entries: &[String],
) -> Option<(std::fs::File, Vec<String>)> {
    let lock = match lock_history(path) {
        Ok(lock) => lock,
        Err(error) => {
            crate::logging::warn(&format!(
                "prompt history: cannot lock {}: {error}",
                path.display()
            ));
            return None;
        }
    };
    let latest = match read_history(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => {
            crate::logging::warn(&format!(
                "prompt history: cannot read {}: {error}",
                path.display()
            ));
            return None;
        }
    };
    let merged = backfill_history(&latest, entries.to_vec());
    if merged != latest
        && let Err(error) = rewrite_history(path, &merged)
    {
        crate::logging::warn(&format!("prompt history: backfill failed: {error}"));
        return None;
    }
    let saved = match read_history(path) {
        Ok(history) => history,
        Err(error) => {
            crate::logging::warn(&format!(
                "prompt history: cannot read saved journal: {error}"
            ));
            return None;
        }
    };
    Some((lock, saved))
}

fn append_locked<'a>(
    path: &Path,
    entries: impl IntoIterator<Item = &'a str>,
) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    for text in entries {
        let line = serde_json::to_string(text).map_err(std::io::Error::other)?;
        if line.len() >= MAX_PERSISTED_BYTES {
            crate::logging::warn("prompt history: skipping entry beyond journal byte limit");
            continue;
        }
        if maybe_compact(path)? {
            file = std::fs::OpenOptions::new().append(true).open(path)?;
        }
        writeln!(file, "{line}")?;
    }
    maybe_compact(path)?;
    Ok(())
}

pub(super) fn maybe_compact(path: &Path) -> std::io::Result<bool> {
    if std::fs::metadata(path)?.len() <= MAX_PERSISTED_BYTES as u64 {
        return Ok(false);
    }
    let entries = read_history(path)?;
    rewrite_history(path, &entries)?;
    Ok(true)
}

fn rewrite_history(path: &Path, entries: &[String]) -> std::io::Result<()> {
    let mut lines = Vec::new();
    for entry in entries {
        let mut line = serde_json::to_string(entry).map_err(std::io::Error::other)?;
        if line.len() >= MAX_PERSISTED_BYTES {
            crate::logging::warn("prompt history: skipping entry beyond journal byte limit");
            continue;
        }
        line.push('\n');
        lines.push(line);
    }
    cap_history(&mut lines);
    crate::storage::write_text_secret(path, &lines.concat()).map_err(std::io::Error::other)
}

pub(super) fn cap_history(entries: &mut Vec<String>) {
    entries.retain(|entry| entry.len() <= MAX_PERSISTED_BYTES);
    let (mut bytes, mut keep) = (0, 0);
    for entry in entries.iter().rev().take(MAX_PERSISTED_PROMPTS) {
        if entry.len() > MAX_PERSISTED_BYTES - bytes {
            break;
        }
        bytes += entry.len();
        keep += 1;
    }
    entries.drain(..entries.len() - keep);
}

/// Dedupe keeping the last occurrence of each entry, preserving order.
pub(super) fn dedupe_keep_last(entries: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut reversed: Vec<String> = Vec::with_capacity(entries.len());
    for entry in entries.into_iter().rev() {
        if !crate::provider_catalog::is_standalone_api_key(&entry) && seen.insert(entry.clone()) {
            reversed.push(entry);
        }
    }
    reversed.reverse();
    reversed
}

/// Seed a restored transcript without treating reconstructed historical text
/// as newly submitted. Known journal entries keep their submission recency;
/// unknown runs are placed beside their chronological transcript anchors.
pub(super) fn backfill_history(history: &[String], transcript: Vec<String>) -> Vec<String> {
    let positions: std::collections::HashMap<&str, usize> = history
        .iter()
        .enumerate()
        .map(|(index, prompt)| (prompt.as_str(), index))
        .collect();
    let mut insertions = vec![Vec::new(); history.len() + 1];
    let mut pending = Vec::new();
    let mut previous = None;
    for prompt in dedupe_keep_last(transcript) {
        if let Some(&index) = positions.get(prompt.as_str()) {
            insertions[index].append(&mut pending);
            previous = Some(index);
        } else {
            pending.push(prompt);
        }
    }
    // A shortened rewind snapshot may have no known anchor at all. Its
    // unknown text predates, rather than supersedes, submitted journal entries.
    insertions[previous.map_or(0, |index| index + 1)].append(&mut pending);
    let mut merged = Vec::new();
    for (index, entries) in insertions.into_iter().enumerate() {
        merged.extend(entries);
        if let Some(prompt) = history.get(index) {
            merged.push(prompt.clone());
        }
    }
    cap_history(&mut merged);
    merged
}

/// Collapse a prompt to a single display line for the search overlay.
pub(super) fn single_line_preview(text: &str) -> String {
    let mut line: String = text
        .split('\n')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ⏎ ");
    if line.chars().count() > 160 {
        line = line.chars().take(159).collect();
        line.push('…');
    }
    line
}

#[cfg(test)]
#[path = "prompt_history_storage_tests.rs"]
mod tests;
