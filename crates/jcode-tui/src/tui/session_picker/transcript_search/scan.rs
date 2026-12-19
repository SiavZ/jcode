// Purpose: Accumulate literal, fuzzy and source evidence across decoded transcript strings.
// Invariants: Count a token score only on first discovery and scan for stronger origins until the requested mode is satisfied.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-fuzzy/src/lib.rs
// ├── crates/jcode-fuzzy/src/search_scores.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
use super::*;

/// Transcript evidence: the first-match fuzzy score plus per-token origins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Evidence {
    pub(super) score: i64,
    pub(super) sources: Vec<Option<Source>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScanMode {
    /// Stop once every token is found.
    Literal,
    /// Typo-tolerant matching. Stop once every token is found.
    Fuzzy,
    /// Literal matching that keeps reading until every token was seen in a
    /// user prompt, so the rank reflects the strongest origin of each word.
    Classify,
}

pub(super) struct Scan<'a> {
    pub(super) tokens: &'a [String],
    pub(super) found: Vec<bool>,
    /// Strongest origin each token was seen in so far.
    pub(super) sources: Vec<Option<Source>>,
    pub(super) cancel: &'a AtomicBool,
    pub(super) fuzzy: bool,
    classify: bool,
    pub(super) score: i64,
    pub(super) scores: &'a mut WordScores,
}

impl<'a> Scan<'a> {
    /// `prior` marks tokens already satisfied by metadata and their origin.
    pub(super) fn new(
        tokens: &'a [String],
        prior: &[Option<Source>],
        cancel: &'a AtomicBool,
        mode: ScanMode,
        scores: &'a mut WordScores,
    ) -> Self {
        let sources: Vec<_> = (0..tokens.len())
            .map(|index| prior.get(index).copied().flatten())
            .collect();
        Self {
            tokens,
            found: sources.iter().map(Option::is_some).collect(),
            sources,
            cancel,
            fuzzy: mode == ScanMode::Fuzzy,
            classify: mode == ScanMode::Classify,
            score: 0,
            scores,
        }
    }

    pub(super) fn complete(&self) -> bool {
        if self.classify {
            self.sources
                .iter()
                .all(|source| *source == Some(Source::User))
        } else {
            self.found.iter().all(|found| *found)
        }
    }

    pub(super) fn all_found(&self) -> bool {
        self.found.iter().all(|found| *found)
    }

    pub(super) fn evidence(&self) -> Option<Evidence> {
        self.all_found().then(|| Evidence {
            score: self.score,
            sources: self.sources.clone(),
        })
    }

    pub(super) fn normalized_text<E: serde::de::Error>(
        &mut self,
        lower: &str,
        source: Source,
    ) -> Result<(), E> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(E::custom("search cancelled"));
        }
        for ((token, found), best) in self
            .tokens
            .iter()
            .zip(&mut self.found)
            .zip(&mut self.sources)
        {
            if *found {
                // Only a stronger origin can change the rank. Skipping weaker
                // segments keeps tool dumps cheap once a token is found.
                if best.is_none_or(|best| source.weight() > best.weight())
                    && lower.contains(token.as_str())
                {
                    *best = Some(source);
                }
                continue;
            }
            if lower.contains(token.as_str()) {
                *found = true;
                *best = Some(source);
                if self.fuzzy {
                    self.score += i64::from(jcode_fuzzy::fuzzy_score(token, token).unwrap_or(0));
                }
            } else if self.fuzzy
                && token.chars().count() >= 4
                && token.chars().all(char::is_alphabetic)
            {
                // Score the words that actually matched, not unrelated
                // metadata. Bound DP work for URLs and minified output.
                // Transcript evidence prefers the closest word length
                // over an incidental longer prefix or suffix match.
                if let Some(score) = self.scores.best_search_score(token, lower) {
                    *found = true;
                    *best = Some(source);
                    self.score += i64::from(score);
                }
            }
        }
        if self.complete() {
            return Err(E::custom("search complete"));
        }
        Ok(())
    }
}

// Decode one JSON string at a time, including escaped Unicode and newlines.
// Do not materialize a many-MB session or mistake JSON field names for prose.
impl source::Sink for Scan<'_> {
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err("search cancelled");
        }
        self.normalized_text::<serde::de::value::Error>(&text.to_lowercase(), source)
            .map_err(|_| {
                if self.cancel.load(Ordering::Relaxed) {
                    "search cancelled"
                } else {
                    "search complete"
                }
            })
    }
}

/// Tokens outside `missing` were already satisfied by metadata.
pub(super) fn fuzzy_prior(
    tokens: &[String],
    prior: &[Option<Source>],
    missing: &[String],
) -> Vec<Option<Source>> {
    tokens
        .iter()
        .enumerate()
        .map(|(index, token)| {
            if missing.contains(token) {
                None
            } else {
                prior
                    .get(index)
                    .copied()
                    .flatten()
                    .or(Some(Source::ToolOutput))
            }
        })
        .collect()
}

pub(super) struct CancellableReader<'a> {
    pub(super) reader: std::fs::File,
    pub(super) cancel: &'a AtomicBool,
}
impl Read for CancellableReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("search cancelled"));
        }
        self.reader.read(buf)
    }
}
