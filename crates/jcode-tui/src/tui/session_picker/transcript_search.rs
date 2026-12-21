// Purpose: Share unchanged corpus entries across edits and combine literal, phrase, intent and fuzzy metadata evidence.
// Invariants: Cancel superseded workers, preserve prior results during refresh and prefetch only a bounded recent subset.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-fuzzy/src/search_scores.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/warmup.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/queued_submission_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/typing_bench.rs
// └── crates/jcode-tui/src/tui/session_picker_tests.rs
//! Incremental fuzzy and full-transcript search without typing delays.
//! All matching, including literal metadata and identity fields, runs on
//! cancellable workers. The UI only consumes bounded batches of rank evidence.
use source::search_query_tokens;
#[path = "transcript_search_shard_search.rs"]
mod shard_search;

use super::{ResumeTarget, SessionInfo};
use serde::de::DeserializeSeed;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

mod opencode;
mod text_cache;
mod word_scores;
use word_scores::WordScores;
pub(super) mod source;
mod token_cache;
mod warmup;
use source::Source;
mod entry;
use entry::{Candidate, Entry, build_candidates};

mod paths;
mod scan;
#[cfg(test)]
use entry::normalized_equals;
use entry::transcript_paths;
use paths::*;
use scan::*;
pub(super) use source::lowercase_field;

#[cfg(test)]
const IMMEDIATE_METADATA_BYTES: usize = 1024 * 1024;

/// Keep a retyped user message separate from generated summaries. A title
/// must never satisfy or suppress the follow-up prompt search.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct SearchRank {
    opening_prompt: usize,
    summary_phrase: usize,
    /// Sum of per-token origin weights scaled by word rarity: user prompts
    /// beat replies, which beat tool calls, tool output, and reasoning, and a
    /// rare word outweighs ones found in most sessions. Ranked above literal
    /// so a single typo cannot sink a session with strong, distinctive hits.
    source_weight: u32,
    literal: bool,
    exact_field: bool,
    intent_terms: usize,
    /// Bounded topical evidence from indexed user text, not titles or
    /// agent/tool chatter. Repeated mentions beat a one-off incidental hit.
    user_mentions: usize,
    metadata_terms: usize,
    whole_terms: usize,
    score: i64,
}

pub(super) fn literal_metadata_rank(index: &str, tokens: &[String]) -> SearchRank {
    let mut metadata_terms = 0;
    let mut whole_terms = 0;
    for token in tokens {
        let mut matches = index.match_indices(token.as_str()).peekable();
        if matches.peek().is_none() {
            continue;
        }
        metadata_terms += 1;
        // Search only occurrences, rather than splitting the entire index
        // again for each query term. Boundaries retain Unicode word semantics.
        if token.chars().all(char::is_alphanumeric)
            && matches.any(|(start, matched)| {
                let end = start + matched.len();
                !index[..start]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
                    && !index[end..]
                        .chars()
                        .next()
                        .is_some_and(char::is_alphanumeric)
            })
        {
            whole_terms += 1;
        }
    }
    SearchRank {
        opening_prompt: 0,
        summary_phrase: 0,
        source_weight: 0,
        literal: metadata_terms == tokens.len(),
        user_mentions: source::user_mentions(index, tokens),
        intent_terms: 0,
        exact_field: false,
        metadata_terms,
        whole_terms,
        score: 0,
    }
}

impl SearchRank {
    pub(super) fn with_source_weight(mut self, weight: u32) -> Self {
        self.source_weight = weight;
        self
    }

    pub(super) fn with_exact_field(mut self, exact: bool) -> Self {
        self.exact_field = exact;
        self
    }
}

#[cfg(test)]
fn fuzzy_metadata_rank(index: &str, tokens: &[String]) -> SearchRank {
    fuzzy_metadata_rank_with_scores(index, tokens, &mut WordScores::default())
}

fn fuzzy_metadata_rank_with_scores(
    index: &str,
    tokens: &[String],
    scores: &mut WordScores,
) -> SearchRank {
    let mut rank = literal_metadata_rank(index, tokens);
    // Score every term, including terms already matched literally. Scoring
    // only the missing terms perversely rewarded candidates with fewer hits.
    rank.score = tokens
        .iter()
        .filter_map(|token| scores.best_score(token, index, false).map(i64::from))
        .sum();
    rank
}

/// Rank in memory before publishing results or opening transcripts. Keep this
/// on the background worker, not the render thread. Stable sorting preserves
/// the incoming order for equally promising candidates.
fn prioritize_candidates(
    candidates: Vec<Candidate>,
    phrase: &Option<PhraseQuery>,
    tokens: &[String],
    idf: &[u32],
    cancel: &AtomicBool,
) -> Vec<(Candidate, SearchRank)> {
    let phrase = phrase.as_ref();
    let mut ranked = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if cancel.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let mut rank = literal_metadata_rank(&candidate.search_index, tokens)
            .with_exact_field(candidate.exact_field);
        if let Some(phrase) = phrase {
            rank.opening_prompt = phrase.prompt_rank(&candidate.opening_prompt);
            rank.summary_phrase = phrase
                .rank(&candidate.user_intention)
                .max(phrase.rank(&candidate.title));
        }
        let intent = lowercase_field(&candidate.intent_text);
        rank.intent_terms = tokens
            .iter()
            .filter(|token| intent.contains(token.as_str()))
            .count();
        let opening = lowercase_field(&candidate.opening_prompt);
        let mut prior = source::metadata_sources(&[&opening], &candidate.search_index, tokens);
        for (origin, token) in prior.iter_mut().zip(tokens) {
            if intent.contains(token.as_str()) {
                *origin = source::stronger(*origin, Some(Source::Intent));
            }
        }
        drop(intent);
        let mut candidate = candidate;
        candidate.prior = prior;
        rank.source_weight = source::weighted_source_weight(&candidate.prior, idf);
        ranked.push((candidate, rank));
    }
    ranked.sort_by_key(|(_, rank)| std::cmp::Reverse(*rank));
    ranked
}

type IdentityRanks = HashMap<String, (bool, bool, bool)>;

#[derive(Default)]
pub(super) struct TranscriptSearch {
    query: String,
    /// One shared entry per session, reused across queries.
    corpus: Vec<Arc<Entry>>,
    candidates: Vec<Candidate>,
    started_at: Option<Instant>,
    receiver: Option<mpsc::Receiver<(String, SearchRank)>>,
    cancel: Arc<AtomicBool>,
    ranks: HashMap<String, SearchRank>,
    defer_metadata: bool,
    /// Per-token rarity weights, computed by the worker before any rank.
    idf: Arc<std::sync::OnceLock<Vec<u32>>>,
    identities: Arc<std::sync::OnceLock<IdentityRanks>>,
    /// Results of the same query against the previous session list. Shown
    /// until the restarted worker reports, so a background list refresh does
    /// not blank the results the user is already looking at.
    inherited: Option<Inherited>,
    inherited_identities: Option<IdentityRanks>,
}

struct Inherited {
    query: String,
    ranks: HashMap<String, SearchRank>,
    identities: Option<IdentityRanks>,
}

impl Drop for TranscriptSearch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl TranscriptSearch {
    /// Start over for a refreshed session list, keeping this query's results
    /// visible until the new search reports.
    pub(super) fn restart_for_refreshed_list(&mut self) {
        let previous = std::mem::take(self);
        if previous.query.is_empty() || previous.ranks.is_empty() {
            return;
        }
        let identities = previous
            .identities
            .get()
            .cloned()
            .or_else(|| previous.inherited_identities.clone());
        self.inherited = Some(Inherited {
            query: previous.query.clone(),
            ranks: previous.ranks.clone(),
            identities,
        });
    }

    pub(super) fn reset<'a>(
        &mut self,
        query: &str,
        sessions: impl Iterator<Item = &'a SessionInfo>,
    ) {
        if self.query == query {
            return;
        }
        let inherited = self
            .inherited
            .take()
            .filter(|inherited| inherited.query == query);
        // Reuse every unchanged entry. Only a new or refreshed session copies
        // its metadata index, so typing costs no per-keystroke megabytes.
        let mut previous = std::mem::take(&mut self.corpus).into_iter();
        let corpus: Vec<Arc<Entry>> = sessions
            .map(|session| match previous.next() {
                Some(entry) if entry.describes(session) => entry,
                _ => Arc::new(Entry::new(session)),
            })
            .collect();
        *self = Self::default();
        self.corpus = corpus;
        self.query = query.to_string();
        if let Some(inherited) = inherited {
            self.ranks = inherited.ranks;
            self.inherited_identities = inherited.identities;
        }
        if query.is_empty() {
            return;
        }
        self.defer_metadata = true;
        // Candidate selection touches every index and always belongs to the
        // worker, including tiny histories.
        if !self.corpus.is_empty() {
            self.started_at = Some(Instant::now());
        }
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.ranks.contains_key(id)
    }

    #[cfg(test)]
    pub(super) fn contains_literal(&self, id: &str) -> bool {
        self.ranks.get(id).is_some_and(|rank| rank.literal)
    }

    pub(super) fn rank(&self, id: &str) -> SearchRank {
        self.ranks
            .get(id)
            .map_or_else(SearchRank::default, |rank| *rank)
    }

    pub(super) fn identity_rank(&self, id: &str) -> (bool, bool, bool) {
        self.identities
            .get()
            .or(self.inherited_identities.as_ref())
            .and_then(|identities| identities.get(id).copied())
            .unwrap_or((false, false, false))
    }

    /// The worker reported at least one match for the current query.
    pub(super) fn has_results(&self) -> bool {
        !self.ranks.is_empty()
    }

    pub(super) fn defers_metadata(&self) -> bool {
        self.defer_metadata
    }

    pub(super) fn pending(&self) -> bool {
        self.started_at.is_some() || self.receiver.is_some()
    }
}

/// Parallel shards for one query. Bounded so search never starves the UI and
/// small session lists do not pay for idle threads.
fn search_workers(candidates: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    (cores / 2).clamp(1, 8).min(candidates.div_ceil(16).max(1))
}

/// Sessions decoded ahead of the first query, most recent first. Bounded so
/// prefetch stays well inside the text cache's entry and byte budgets.
const PREFETCH_SESSIONS: usize = 96;

/// Start decoding the most recent transcripts as soon as the picker has its
/// session list, so typing begins against a warm cache.
pub(super) fn prefetch_recent<'a>(sessions: impl Iterator<Item = &'a SessionInfo>) {
    if cfg!(test) {
        return;
    }
    let mut recent: Vec<&SessionInfo> = sessions.collect();
    recent.sort_by(|a, b| b.last_message_time.cmp(&a.last_message_time));
    let paths = recent
        .into_iter()
        .take(PREFETCH_SESSIONS)
        .flat_map(|session| transcript_paths(session).into_iter().take(1))
        .collect();
    warmup::prefetch(paths);
}

#[cfg(test)]
#[path = "transcript_search_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "relevance_tests.rs"]
mod relevance_tests;

#[cfg(test)]
#[path = "queued_submission_tests.rs"]
mod queued_submission_tests;

#[cfg(test)]
#[path = "search_speed_tests.rs"]
mod search_speed_tests;
