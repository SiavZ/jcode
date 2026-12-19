// Purpose: Read journal bytes, recover glued JSON records and report skipped and salvaged entries.
// Invariants: Treat an absent journal as empty, propagate I/O errors and continue past malformed lines without losing the valid tail.
// Outbound module/file tree:
// crates/jcode-base/src/session/persistence/load/replay.rs
// ├── crates/jcode-base/src/logging.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/session/persistence/load/replay.rs
// └── crates/jcode-base/src/session/persistence/load.rs
use anyhow::Result;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// Outcome of replaying one session journal file.
#[derive(Debug, Default)]
pub(super) struct JournalReplayStats {
    pub(super) entries: usize,
    skipped_lines: usize,
    salvaged_entries: usize,
}

impl JournalReplayStats {
    pub(super) fn is_corrupt(&self) -> bool {
        self.skipped_lines > 0
    }
}

/// Attempt to recover complete entries from a journal line that failed the
/// strict one-entry-per-line parse.
///
/// If a writer died mid-append (torn line without a trailing newline), the
/// next successful append starts writing on the same line, producing
/// `<torn json><complete entry json>\n` or `<entry json><entry json>\n`.
/// Serialized entries always begin with `{"meta":` (struct field order), so
/// scan for candidate starts and stream-parse consecutive complete entries.
fn salvage_glued_journal_entries<T: serde::de::DeserializeOwned>(
    mut line: &[u8],
    mut apply: impl FnMut(T),
) -> usize {
    const ENTRY_START: &[u8] = b"{\"meta\":";
    let mut salvaged = 0usize;
    while let Some(start) = line
        .windows(ENTRY_START.len())
        .position(|window| window == ENTRY_START)
    {
        let mut stream = serde_json::Deserializer::from_slice(&line[start..]).into_iter::<T>();
        while let Some(Ok(entry)) = stream.next() {
            apply(entry);
            salvaged += 1;
        }
        // A torn candidate can fail before the stream consumes any bytes.
        line = &line[start + stream.byte_offset().max(ENTRY_START.len())..];
    }
    salvaged
}

/// Replay every parseable entry from a session journal, tolerating corrupt
/// lines instead of truncating the transcript at the first bad byte.
///
/// Journals are append-only JSONL written by `append_json_line_fast`. A crash,
/// full disk, or (historically) interleaved multi-write appends can leave a
/// torn or glued line behind. The old replay loop stopped at the first parse
/// failure, silently dropping every later entry, which surfaced as "my last
/// prompt is missing" after resuming a long session. Skipping only the bad
/// line preserves the rest of the transcript; per-entry `meta` snapshots make
/// later entries self-sufficient for metadata, and appended messages after a
/// gap are far better than losing the whole tail.
pub(super) fn replay_journal_lines<T: serde::de::DeserializeOwned>(
    journal_path: &Path,
    mut apply: impl FnMut(T),
) -> Result<JournalReplayStats> {
    let mut stats = JournalReplayStats::default();
    let file = match std::fs::File::open(journal_path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(stats),
        Err(err) => return Err(err.into()),
    };
    let reader = BufReader::new(file);
    // A torn multibyte character must reach JSON salvage, not abort the reader.
    for (line_idx, line) in reader.split(b'\n').enumerate() {
        let line = line?;
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_slice::<T>(trimmed) {
            Ok(entry) => {
                stats.entries += 1;
                apply(entry);
            }
            Err(err) => {
                stats.skipped_lines += 1;
                let salvaged = salvage_glued_journal_entries(trimmed, &mut apply);
                stats.entries += salvaged;
                stats.salvaged_entries += salvaged;
                crate::logging::warn(&format!(
                    "Session journal parse failed at {} line {} ({}); salvaged {} glued entr{} and continuing replay",
                    journal_path.display(),
                    line_idx + 1,
                    err,
                    salvaged,
                    if salvaged == 1 { "y" } else { "ies" }
                ));
            }
        }
    }

    if stats.is_corrupt() {
        crate::logging::event_warn(
            "SESSION_PERSISTENCE",
            vec![
                ("phase", "journal_replay_corruption".to_string()),
                ("path", journal_path.display().to_string()),
                ("entries_replayed", stats.entries.to_string()),
                ("lines_skipped", stats.skipped_lines.to_string()),
                ("entries_salvaged", stats.salvaged_entries.to_string()),
            ],
        );
    }

    Ok(stats)
}
