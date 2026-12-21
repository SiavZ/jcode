// Purpose: Search ordered paths and user prompt windows through resident evidence or streaming JSON.
// Invariants: Distinguish a cold cache from a miss, preserve first-match fuzzy scores and skip malformed journal records independently.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
use super::*;

// A retyped request is stronger evidence than words scattered throughout a
// huge transcript. Compare contiguous word windows, allowing a few misspelled
// words without requiring every short function word to match literally.
#[cfg(test)]
pub(super) fn opening_prompt_rank(prompt: &str, query: &str) -> usize {
    PhraseQuery::new(query).map_or(0, |phrase| phrase.prompt_rank(prompt))
}

fn phrase_words(text: &str, limit: usize) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(limit)
        .map(str::to_lowercase)
        .collect()
}

/// A multiword query prepared once and compared against many user prompts.
pub(super) struct PhraseQuery {
    pub(super) words: Vec<String>,
    compact: String,
    prepared: Vec<jcode_fuzzy::PreparedTokenQuery>,
}

impl PhraseQuery {
    pub(super) fn new(query: &str) -> Option<Self> {
        let words = phrase_words(query, 256);
        if !(2..=64).contains(&words.len()) {
            return None;
        }
        Some(Self {
            compact: words.concat(),
            prepared: words
                .iter()
                .map(|word| jcode_fuzzy::PreparedTokenQuery::new(word))
                .collect(),
            words,
        })
    }

    pub(super) fn rank(&self, prompt: &str) -> usize {
        self.rank_text(prompt, false)
    }

    pub(super) fn prompt_rank(&self, prompt: &str) -> usize {
        self.rank_text(prompt, true)
    }

    fn rank_text(&self, prompt: &str, user: bool) -> usize {
        let prompt = phrase_words(prompt, 2048);
        let last_idx = self.words.len() - 1;
        let contains_keywords = |prompt: &[String]| {
            // Short keyword queries need all words in one user message, not
            // necessarily adjacent or in the order the user remembers them.
            // Allow prefix matching on the last token so mid-word typing keeps
            // the phrase rank stable.
            self.words.iter().enumerate().all(|(i, word)| {
                let needed = self.words[..=i].iter().filter(|w| *w == word).count();
                let is_last = i == last_idx;
                prompt
                    .iter()
                    .filter(|w| {
                        *w == word || (is_last && word.len() >= 2 && w.starts_with(word.as_str()))
                    })
                    .take(needed)
                    .count()
                    == needed
            })
        };
        if self.words.len() < 4 {
            return if contains_keywords(&prompt) {
                self.words.len()
            } else {
                0
            };
        }
        if prompt.len() + 1 < self.words.len() * 4 / 5 {
            return 0;
        }
        // Missing spaces ("ofhow") should not hide an otherwise exact request.
        if self.compact.chars().count() >= 16 && prompt.concat().contains(&self.compact) {
            return self.words.len();
        }
        let contiguous = prompt
            .windows(self.words.len())
            .filter_map(|window| {
                let matched = self
                    .words
                    .iter()
                    .zip(&self.prepared)
                    .zip(window)
                    .enumerate()
                    .filter(|(i, ((word, prepared), candidate))| {
                        word == candidate
                            || (*i == last_idx
                                && word.len() >= 2
                                && candidate.starts_with(word.as_str()))
                            || (word.len() >= 4
                                && candidate.len() <= 128
                                && prepared.matches_search_text(candidate))
                    })
                    .count();
                (matched * 5 >= self.words.len() * 4).then_some(matched)
            })
            .max()
            .unwrap_or(0);
        // A remembered cluster of keywords in one real message is still
        // stronger than a generated title, but weaker than a retyped phrase.
        if contiguous == 0
            && user
            && self.words.len() <= 8
            && contains_keywords(&prompt)
            && prompt
                .windows(prompt.len().min(self.words.len() + 2))
                .any(contains_keywords)
        {
            return 1;
        }
        contiguous
    }
}

/// Best retyped-request match across every user prompt in a transcript, not
/// only the opening one. Later follow-ups ("okay lets do that") are what
/// people remember and retype just as often.
pub(super) fn user_prompt_phrase_rank(
    paths: &[PathBuf],
    phrase: &PhraseQuery,
    cancel: &AtomicBool,
) -> usize {
    let mut sink = PhraseSink {
        phrase,
        best: 0,
        cancel,
    };
    for path in paths {
        if cancel.load(Ordering::Relaxed) || sink.best == phrase.words.len() {
            break;
        }
        if let Some(segments) = text_cache::segments(path, cancel) {
            for (text, source) in segments.iter() {
                if cancel.load(Ordering::Relaxed) {
                    return 0;
                }
                if source == Source::User {
                    sink.best = sink.best.max(phrase.prompt_rank(text));
                    if sink.best == phrase.words.len() {
                        return sink.best;
                    }
                }
            }
            continue;
        }
        stream_file(path, &mut sink, cancel);
    }
    sink.best
}

pub(super) struct PhraseSink<'a> {
    pub(super) phrase: &'a PhraseQuery,
    pub(super) best: usize,
    pub(super) cancel: &'a AtomicBool,
}

impl source::Sink for PhraseSink<'_> {
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("search cancelled");
        }
        if source == Source::User {
            self.best = self.best.max(self.phrase.prompt_rank(text));
            if self.best == self.phrase.words.len() {
                return Err("search complete");
            }
        }
        Ok(())
    }
}

/// Stream a transcript too large for the text cache through a sink.
fn stream_file<S: source::Sink>(path: &Path, sink: &mut S, cancel: &AtomicBool) {
    let Ok(file) = std::fs::File::open(path) else {
        return;
    };
    let mut reader = BufReader::with_capacity(
        64 * 1024,
        CancellableReader {
            reader: file,
            cancel,
        },
    );
    if path.extension().is_some_and(|ext| ext == "jsonl") {
        let mut line = Vec::new();
        while !cancel.load(Ordering::Relaxed) {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if let Err(error) = source::Walk::new(&mut *sink)
                        .deserialize(&mut serde_json::Deserializer::from_slice(&line))
                    {
                        crate::logging::debug(&format!(
                            "Skipping invalid transcript search record: {error}"
                        ));
                    }
                }
            }
        }
        return;
    }
    let mut deserializer = serde_json::Deserializer::from_reader(reader);
    while source::Walk::new(&mut *sink)
        .deserialize(&mut deserializer)
        .is_ok()
    {}
}

#[cfg(test)]
pub(super) fn paths_match(paths: &[PathBuf], tokens: &[String], cancel: &AtomicBool) -> bool {
    paths_match_mode(paths, tokens, cancel, true)
}

#[cfg(test)]
pub(super) fn paths_match_scored(
    paths: &[PathBuf],
    tokens: &[String],
    cancel: &AtomicBool,
) -> Option<i64> {
    scan_paths(paths, tokens, cancel, true)
}

#[cfg(test)]
pub(super) fn paths_match_mode(
    paths: &[PathBuf],
    tokens: &[String],
    cancel: &AtomicBool,
    fuzzy: bool,
) -> bool {
    scan_paths(paths, tokens, cancel, fuzzy).is_some()
}

#[cfg(test)]
pub(super) fn mode(fuzzy: bool) -> ScanMode {
    if fuzzy {
        ScanMode::Fuzzy
    } else {
        ScanMode::Literal
    }
}

#[cfg(test)]
pub(super) fn scan_paths(
    paths: &[PathBuf],
    tokens: &[String],
    cancel: &AtomicBool,
    fuzzy: bool,
) -> Option<i64> {
    scan_paths_with_scores(
        paths,
        tokens,
        &[],
        cancel,
        mode(fuzzy),
        &mut WordScores::default(),
    )
    .map(|evidence| evidence.score)
}

pub(super) fn scan_paths_with_scores(
    paths: &[PathBuf],
    tokens: &[String],
    prior: &[Option<Source>],
    cancel: &AtomicBool,
    mode: ScanMode,
    scores: &mut WordScores,
) -> Option<Evidence> {
    let mut scan = Scan::new(tokens, prior, cancel, mode, scores);
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if scan.complete() {
            break;
        }
        scan_file(path, &mut scan);
    }
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    scan.evidence()
}

fn apply_token_matches(scan: &mut Scan<'_>, matches: Vec<Option<token_cache::Hit>>) {
    for ((found, best), hit) in scan
        .found
        .iter_mut()
        .zip(scan.sources.iter_mut())
        .zip(matches)
    {
        let Some(hit) = hit else { continue };
        if !*found {
            *found = true;
            scan.score += hit.score;
        }
        *best = source::stronger(*best, Some(hit.source));
    }
}

/// Outer None means at least one file needs cold work. Inner None is a
/// definitive resident nonmatch. Literal evidence can succeed on a subset,
/// but fuzzy scores require all earlier paths to preserve first-match scoring.
#[cfg(test)]
pub(super) fn cached_paths_scan(
    paths: &[PathBuf],
    tokens: &[String],
    cancel: &AtomicBool,
    fuzzy: bool,
) -> Option<Option<i64>> {
    cached_paths_scan_with_scores(
        paths,
        tokens,
        &[],
        cancel,
        fuzzy,
        &mut WordScores::default(),
    )
    .map(|evidence| evidence.map(|evidence| evidence.score))
}

pub(super) fn cached_paths_scan_with_scores(
    paths: &[PathBuf],
    tokens: &[String],
    prior: &[Option<Source>],
    cancel: &AtomicBool,
    fuzzy: bool,
    scores: &mut WordScores,
) -> Option<Option<Evidence>> {
    let mode = if fuzzy {
        ScanMode::Fuzzy
    } else {
        ScanMode::Literal
    };
    let mut scan = Scan::new(tokens, prior, cancel, mode, scores);
    let mut all_resident = true;
    for path in paths {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(matches) =
            token_cache::matches_cached_with_scores(path, tokens, cancel, fuzzy, scan.scores)
        {
            apply_token_matches(&mut scan, matches);
            if scan.complete() && (!fuzzy || all_resident) {
                return Some(scan.evidence());
            }
        } else if !std::fs::metadata(path)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            // Missing journal/snapshot alternatives need no cold read. Other
            // errors and existing uncached files still require normal fallback.
            all_resident = false;
        }
    }
    if cancel.load(Ordering::Relaxed) || !all_resident {
        None
    } else {
        Some(scan.evidence())
    }
}

fn scan_file(path: &Path, scan: &mut Scan<'_>) {
    if let Some(matches) =
        token_cache::matches_with_scores(path, scan.tokens, scan.cancel, scan.fuzzy, scan.scores)
    {
        apply_token_matches(scan, matches);
        return;
    }
    scan_file_streaming(path, scan);
}

pub(super) fn scan_file_streaming(path: &Path, scan: &mut Scan<'_>) {
    if scan.cancel.load(Ordering::Relaxed) {
        return;
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        // Snapshot and journal paths are alternatives and may not both exist.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            crate::logging::debug(&format!(
                "Cannot open transcript {}: {error}",
                path.display()
            ));
            return;
        }
    };
    let mut reader = BufReader::with_capacity(
        64 * 1024,
        CancellableReader {
            reader: file,
            cancel: scan.cancel,
        },
    );
    if path.extension().is_some_and(|ext| ext == "jsonl") {
        // Parse records independently: a partial or corrupt record must not
        // hide later valid messages. from_slice is also much faster here than
        // serde's byte-at-a-time reader adapter.
        let mut line = Vec::new();
        let mut record = 0;
        while !scan.cancel.load(Ordering::Relaxed) {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => break,
                Err(error) => {
                    if !scan.cancel.load(Ordering::Relaxed) {
                        crate::logging::debug(&format!(
                            "Cannot read transcript {}: {error}",
                            path.display()
                        ));
                    }
                    break;
                }
                Ok(_) => {
                    record += 1;
                    if let Err(error) = source::Walk::new(&mut *scan)
                        .deserialize(&mut serde_json::Deserializer::from_slice(&line))
                    {
                        log_scan_error(path, Some(record), scan, &error);
                    }
                    if scan.complete() {
                        break;
                    }
                }
            }
        }
        return;
    }
    let mut deserializer = serde_json::Deserializer::from_reader(reader);
    // The stream can be one snapshot or multiple JSONL records.
    loop {
        match source::Walk::new(&mut *scan).deserialize(&mut deserializer) {
            Ok(()) => {}
            Err(error) => {
                // EOF is normal between values or in a live, partially written record.
                if !error.is_eof() {
                    log_scan_error(path, None, scan, &error);
                }
                break;
            }
        }
    }
}

fn log_scan_error(path: &Path, record: Option<usize>, scan: &Scan<'_>, error: &serde_json::Error) {
    // The visitor uses errors for successful early exit and cancellation.
    if scan.complete() || scan.cancel.load(Ordering::Relaxed) {
        return;
    }
    crate::logging::debug(&format!(
        "Cannot decode transcript {} (record {record:?}): {error}",
        path.display()
    ));
}
