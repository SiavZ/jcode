// Purpose: Merge snapshot and journal modification times into a bounded heap and probe saved metadata in file tails.
// Invariants: Exclude imported and journal-only stems, preserve input order across worker chunks and bound historical reads.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_load_threads.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/loading/candidates.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/disk_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests_additional_tests.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
use super::*;

pub(super) fn session_candidate_window(scan_limit: usize) -> usize {
    scan_limit
        .saturating_mul(20)
        .clamp(scan_limit.max(1), 20_000)
}

pub(super) const SAVED_METADATA_TAIL_SCAN_BYTES: u64 = 64 * 1024;

/// Map `f` over `items` across a bounded scoped thread pool, preserving input
/// order in the returned vector. Falls back to a plain serial map when only one
/// worker is warranted. `f` must be `Sync` because every worker shares it.
pub(super) fn parallel_map<T, R, F>(items: Vec<T>, f: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(T) -> R + Sync,
{
    let thread_count = session_load_thread_count(items.len());
    if thread_count <= 1 {
        return items.into_iter().map(f).collect();
    }

    // Partition the work into `thread_count` owned chunks so each worker can
    // take its inputs by value (no clone, no shared mutation). We remember the
    // starting offset of each chunk to stitch results back into input order.
    let chunk_size = items.len().div_ceil(thread_count);
    let mut chunks: Vec<(usize, Vec<T>)> = Vec::with_capacity(thread_count);
    let mut offset = 0usize;
    let mut remaining = items;
    while !remaining.is_empty() {
        let take = chunk_size.min(remaining.len());
        let rest = remaining.split_off(take);
        chunks.push((offset, remaining));
        offset += take;
        remaining = rest;
    }

    let f = &f;
    let mut results: Vec<(usize, Vec<R>)> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(chunks.len());
        for (start, chunk) in chunks {
            handles
                .push(scope.spawn(move || (start, chunk.into_iter().map(f).collect::<Vec<R>>())));
        }
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });

    results.sort_by_key(|(start, _)| *start);
    let total: usize = results.iter().map(|(_, chunk)| chunk.len()).sum();
    let mut out = Vec::with_capacity(total);
    for (_, chunk) in results {
        out.extend(chunk);
    }
    out
}

fn session_sort_key(stem: &str) -> u64 {
    for part in stem.split('_') {
        if part.len() == 13
            && part.as_bytes().iter().all(|b| b.is_ascii_digit())
            && let Ok(ts) = part.parse::<u64>()
        {
            return ts;
        }
    }

    stem.split('_')
        .rev()
        .find_map(|part| part.parse::<u64>().ok())
        .unwrap_or(0)
}

pub(super) fn path_modified_sort_key(path: &Path) -> u128 {
    path.metadata()
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
struct SessionCandidateMeta {
    modified: u128,
    sort_key: u64,
    has_snapshot: bool,
}

impl SessionCandidateMeta {
    fn new(stem: &str) -> Self {
        Self {
            modified: 0,
            sort_key: session_sort_key(stem),
            has_snapshot: false,
        }
    }

    fn update(&mut self, modified: u128, has_snapshot: bool) {
        self.modified = self.modified.max(modified);
        self.has_snapshot |= has_snapshot;
    }
}

pub(super) fn session_file_stem_for_candidate(file_name: &str) -> Option<(&str, bool)> {
    if let Some(stem) = file_name.strip_suffix(".journal.jsonl") {
        return Some((stem, false));
    }

    let stem = file_name.strip_suffix(".json")?;
    if stem.ends_with(".journal") {
        return None;
    }
    Some((stem, true))
}

#[cfg(test)]
fn value_first_text(value: &serde_json::Value) -> Option<&str> {
    match value {
        serde_json::Value::String(text) => Some(text.as_str()),
        serde_json::Value::Array(items) => items.iter().find_map(value_first_text),
        serde_json::Value::Object(map) => map.get("text").and_then(|text| text.as_str()),
        _ => None,
    }
}

#[cfg(test)]
fn message_value_is_internal_system_reminder(message: &serde_json::Value) -> bool {
    message
        .get("content")
        .and_then(value_first_text)
        .is_some_and(|text| text.trim_start().starts_with("<system-reminder>"))
}

#[cfg(test)]
fn message_value_is_visible_conversation(message: &serde_json::Value) -> bool {
    let has_display_role = message
        .get("display_role")
        .is_some_and(|value| !value.is_null());
    !has_display_role && !message_value_is_internal_system_reminder(message)
}

#[cfg(test)]
fn snapshot_has_visible_conversation(path: &Path) -> Option<bool> {
    let content = std::fs::read_to_string(path).ok()?;
    let value = serde_json::from_str::<serde_json::Value>(&content).ok()?;
    let messages = value.get("messages")?.as_array()?;
    Some(messages.iter().any(message_value_is_visible_conversation))
}

#[cfg(test)]
pub(super) fn snapshot_bytes_look_trivial_hidden_only(bytes: &[u8]) -> bool {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    let Some(messages) = value
        .get("messages")
        .and_then(|messages| messages.as_array())
    else {
        return false;
    };
    !messages.is_empty() && !messages.iter().any(message_value_is_visible_conversation)
}

#[cfg(test)]
fn journal_has_visible_conversation(path: &Path) -> Option<bool> {
    let file = File::open(path).ok()?;
    let reader = BufReader::new(file);
    let mut saw_parseable_line = false;
    for line in reader.lines().map_while(|line| line.ok()) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        saw_parseable_line = true;
        let Some(messages) = value.get("append_messages").and_then(|v| v.as_array()) else {
            continue;
        };
        if messages.iter().any(message_value_is_visible_conversation) {
            return Some(true);
        }
    }
    saw_parseable_line.then_some(false)
}

#[cfg(test)]
fn is_empty_session_file(path: &Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return true;
    };
    let mut buf = [0u8; 300];
    let n = match file.take(300).read(&mut buf) {
        Ok(n) => n,
        Err(_) => return true,
    };
    let head = &buf[..n];
    head.windows(13).any(|w| w == b"\"messages\":[]")
        || head.windows(14).any(|w| w == b"\"messages\": []")
}

#[cfg(test)]
fn session_has_history(sessions_dir: &Path, stem: &str) -> bool {
    let snapshot_path = sessions_dir.join(format!("{stem}.json"));
    let journal_path = sessions_dir.join(format!("{stem}.journal.jsonl"));

    if journal_has_visible_conversation(&journal_path) == Some(true) {
        return true;
    }

    if let Some(has_visible) = snapshot_has_visible_conversation(&snapshot_path) {
        return has_visible;
    }

    if !is_empty_session_file(&snapshot_path) {
        return true;
    }

    journal_path
        .metadata()
        .map(|meta| meta.len() > 0)
        .unwrap_or(false)
}

pub(super) fn collect_recent_session_candidates(
    sessions_dir: &Path,
    candidate_limit: usize,
) -> Result<Vec<String>> {
    // Phase 1: a single cheap `readdir` pass to enumerate candidate files. We
    // defer the per-file `stat` (the expensive part on directories with 100k+
    // session files) to a parallel pass so it does not serialize startup.
    let mut raw: Vec<(String, bool, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(sessions_dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some((stem, has_snapshot)) = session_file_stem_for_candidate(file_name) else {
            continue;
        };
        if stem.starts_with("imported_") {
            continue;
        }
        raw.push((stem.to_string(), has_snapshot, entry.path()));
    }

    // Phase 2: stat each file's modification time in parallel.
    let stamped = parallel_map(raw, |(stem, has_snapshot, path)| {
        (stem, has_snapshot, path_modified_sort_key(&path))
    });

    // Phase 3: merge per-stem metadata (snapshot + newest journal/snapshot mtime).
    let mut by_stem: HashMap<String, SessionCandidateMeta> = HashMap::new();
    for (stem, has_snapshot, modified) in stamped {
        by_stem
            .entry(stem.clone())
            .or_insert_with(|| SessionCandidateMeta::new(&stem))
            .update(modified, has_snapshot);
    }

    let mut candidates: BinaryHeap<Reverse<(u128, u64, String)>> = BinaryHeap::new();
    for (stem, meta) in by_stem {
        if !meta.has_snapshot {
            continue;
        }
        let key = (meta.modified, meta.sort_key, stem);
        if candidates.len() < candidate_limit {
            candidates.push(Reverse(key));
            continue;
        }

        let should_replace = candidates
            .peek()
            .map(|smallest| key > smallest.0)
            .unwrap_or(true);
        if should_replace {
            candidates.pop();
            candidates.push(Reverse(key));
        }
    }

    let mut out: Vec<(u128, u64, String)> = candidates.into_iter().map(|entry| entry.0).collect();
    out.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
    Ok(out.into_iter().map(|(_, _, stem)| stem).collect())
}

fn json_bytes_saved_true(bytes: &[u8]) -> bool {
    let mut search_start = 0usize;
    while let Some(relative_idx) = bytes[search_start..]
        .windows(b"\"saved\"".len())
        .position(|window| window == b"\"saved\"")
    {
        let key_idx = search_start + relative_idx + b"\"saved\"".len();
        let mut idx = key_idx;
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if bytes.get(idx) != Some(&b':') {
            search_start = key_idx;
            continue;
        }
        idx += 1;
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if bytes[idx..].starts_with(b"true") {
            return true;
        }
        search_start = key_idx;
    }
    false
}

fn file_tail_contains_saved_true(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(len) = file.metadata().map(|meta| meta.len()) else {
        return false;
    };
    let read_len = len.min(SAVED_METADATA_TAIL_SCAN_BYTES);
    if file
        .seek(SeekFrom::Start(len.saturating_sub(read_len)))
        .is_err()
    {
        return false;
    }
    let mut bytes = Vec::with_capacity(read_len as usize);
    file.take(read_len).read_to_end(&mut bytes).is_ok() && json_bytes_saved_true(&bytes)
}

pub(super) fn session_snapshot_or_journal_has_saved_metadata(snapshot_path: &Path) -> bool {
    let journal_path = session::session_journal_path_from_snapshot(snapshot_path);

    // This runs across every historical session during cold `/resume` load, so
    // never parse whole journals here. Saved metadata is persisted in snapshots
    // and repeated in journal meta updates; a bounded tail scan is enough to
    // keep saved sessions discoverable without making old multi-MB journals
    // dominate startup. A later full summary load still computes the exact
    // saved state for candidates that make it into the list.
    file_tail_contains_saved_true(snapshot_path) || file_tail_contains_saved_true(&journal_path)
}

pub(super) fn collect_saved_session_candidates(sessions_dir: &Path) -> Result<Vec<String>> {
    let mut saved = Vec::new();
    for entry in std::fs::read_dir(sessions_dir)? {
        let entry = entry?;
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let Some((stem, has_snapshot)) = session_file_stem_for_candidate(file_name) else {
            continue;
        };
        if !has_snapshot || stem.starts_with("imported_") {
            continue;
        }
        let path = sessions_dir.join(format!("{stem}.json"));
        if session_snapshot_or_journal_has_saved_metadata(&path) {
            saved.push(stem.to_string());
        }
    }
    saved.sort();
    saved.dedup();
    Ok(saved)
}

#[cfg(test)]
pub(in super::super) fn collect_recent_session_stems(
    sessions_dir: &Path,
    scan_limit: usize,
) -> Result<Vec<String>> {
    let mut candidate_limit = session_candidate_window(scan_limit);

    loop {
        let candidates = collect_recent_session_candidates(sessions_dir, candidate_limit)?;
        let mut recent = Vec::with_capacity(scan_limit);
        for stem in candidates {
            if !session_has_history(sessions_dir, &stem) {
                continue;
            }
            recent.push(stem);
            if recent.len() >= scan_limit {
                break;
            }
        }

        if recent.len() >= scan_limit || candidate_limit >= MAX_SESSION_SCAN_LIMIT {
            return Ok(recent);
        }

        candidate_limit = candidate_limit
            .saturating_mul(2)
            .min(MAX_SESSION_SCAN_LIMIT);
    }
}
