// Purpose: Classify sources, normalize queries and retain UTF-8 head and tail samples within per-source budgets.
// Invariants: Preserve marked source boundaries, cap repeated user mentions and weight rarer terms against the full corpus.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/tests.rs
// └── crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── crates/jcode-tui/src/tui/session_picker/identity_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/claude_codex.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/cursor.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/native.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/opencode_db.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/pi_sessions.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/tests/external.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_load.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/prompt_relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/relevance_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_speed_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/entry.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/opencode.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/paths.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/scan.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source/walk.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/text_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/token_cache/tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/word_scores.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_shard_search.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search_tests.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/identity_search.rs
//! Classify transcript strings by origin while streaming JSON.
//!
//! A query word the user typed is much stronger evidence of the conversation
//! they want than the same word inside a tool dump or a reasoning trace. The
//! walker tracks the enclosing message role and content block type so every
//! decoded string carries the source it came from, across jcode, Claude Code,
//! Codex, and similar role/type tagged transcript formats.

mod walk;
pub(crate) use walk::Walk;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    ToolOutput,
    Thinking,
    ToolInput,
    /// Metadata, system reminders, and untagged strings.
    #[default]
    Other,
    /// Working directory and project name: a deliberate way to find a
    /// session, but weaker than words from the conversation itself.
    Project,
    Assistant,
    /// Tool-call intent labels: the agent's one-line statement of what it is
    /// doing, usually a close paraphrase of the user's request.
    Intent,
    User,
}

impl Source {
    /// Relative strength of a match found in this source.
    pub(crate) fn weight(self) -> u32 {
        match self {
            Source::User => 8,
            Source::Intent => 6,
            Source::Assistant => 4,
            Source::Project => 3,
            Source::Other | Source::ToolInput => 2,
            Source::Thinking | Source::ToolOutput => 1,
        }
    }

    fn is_low(self) -> bool {
        matches!(
            self,
            Source::ToolInput | Source::ToolOutput | Source::Thinking
        )
    }
}

/// Weight of the best source per token, summed across query tokens.
#[cfg(test)]
pub(crate) fn source_weight(best: &[Option<Source>]) -> u32 {
    best.iter().flatten().map(|source| source.weight()).sum()
}

/// Like [`source_weight`], but scaled by how rare each query word is, so a
/// distinctive word counts for much more than one found in most sessions.
pub(crate) fn weighted_source_weight(best: &[Option<Source>], idf: &[u32]) -> u32 {
    best.iter()
        .enumerate()
        .filter_map(|(index, source)| {
            source.map(|source| source.weight() * idf.get(index).copied().unwrap_or(UNIFORM_IDF))
        })
        .sum()
}

/// Weight used for every word before document frequencies are known.
pub(crate) const UNIFORM_IDF: u32 = 100;

/// Per-token rarity weights from how many sessions mention each token.
/// Words found nearly everywhere ("do", "that") keep a small floor so they
/// still break ties, while a word in a handful of sessions dominates.
pub(crate) fn idf_weights<'a>(
    tokens: &[String],
    indexes: impl Iterator<Item = &'a str>,
) -> Vec<u32> {
    let mut df = vec![0usize; tokens.len()];
    let mut total = 0usize;
    for index in indexes {
        total += 1;
        for (count, token) in df.iter_mut().zip(tokens) {
            if index.contains(token.as_str()) {
                *count += 1;
            }
        }
    }
    df.into_iter()
        .map(|count| {
            let idf = ((total as f64 + 1.0) / (count as f64 + 1.0)).ln();
            10 + (idf * 100.0).round() as u32
        })
        .collect()
}

/// Keep the stronger of two per-token observations.
pub(crate) fn stronger(a: Option<Source>, b: Option<Source>) -> Option<Source> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.weight() > a.weight() { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// Starts a section of the in-memory search index. The marker is a separate
/// whitespace-delimited word, so it never joins a query word, and a control
/// character, so a typed query never matches it.
const MARK: char = '\u{1f}';

/// Count mentions of each query term in explicitly tagged user text,
/// saturating at four per term. Untagged legacy indexes and generated titles
/// must not masquerade as repeated user requests.
pub(crate) fn user_mentions(index: &str, tokens: &[String]) -> usize {
    let mut counts = vec![0usize; tokens.len()];
    for section in index.split(MARK).skip(1) {
        let Some(text) = section.strip_prefix(Source::User.tag()) else {
            continue;
        };
        for (count, token) in counts.iter_mut().zip(tokens) {
            if !token.is_empty() && *count < 4 {
                *count += text.match_indices(token.as_str()).take(4 - *count).count();
            }
        }
    }
    counts.into_iter().sum()
}

impl Source {
    /// Ordered weakest to strongest, matching the tag digits.
    const ALL: [Source; 8] = [
        Source::ToolOutput,
        Source::Thinking,
        Source::ToolInput,
        Source::Other,
        Source::Project,
        Source::Assistant,
        Source::Intent,
        Source::User,
    ];

    // Control characters keep source markers out of literal search matches.
    fn tag(self) -> char {
        match self {
            Source::ToolOutput => '\u{10}',
            Source::Thinking => '\u{11}',
            Source::ToolInput => '\u{12}',
            Source::Other => '\u{13}',
            Source::Project => '\u{14}',
            Source::Assistant => '\u{15}',
            Source::Intent => '\u{16}',
            Source::User => '\u{17}',
        }
    }

    fn from_tag(tag: char) -> Option<Self> {
        Self::ALL.into_iter().find(|source| source.tag() == tag)
    }

    /// Index of this source in [`SourceBuckets`].
    fn slot(self) -> usize {
        self as usize
    }
}

/// Marks where the following search index text came from.
pub(crate) fn push_mark(index: &mut String, source: Source) {
    index.push(' ');
    index.push(MARK);
    index.push(source.tag());
    index.push(' ');
}

/// Origin of the index text at byte `pos`. Unmarked text, including indexes
/// built before sections existed, is treated as untagged metadata.
fn source_at(index: &str, pos: usize) -> Source {
    index[..pos]
        .rfind(MARK)
        .and_then(|at| index[at + MARK.len_utf8()..].chars().next())
        .and_then(Source::from_tag)
        .unwrap_or(Source::Other)
}

/// Bounds per-token work on the keystroke path for very common words.
const MAX_CLASSIFIED_MATCHES: usize = 64;

/// Best origin among a token's occurrences in a sectioned search index.
fn best_index_source(index: &str, token: &str) -> Option<Source> {
    let mut best = None;
    for (pos, _) in index.match_indices(token).take(MAX_CLASSIFIED_MATCHES) {
        best = stronger(best, Some(source_at(index, pos)));
        if best == Some(Source::User) {
            break;
        }
    }
    best
}

/// Cheap per-token estimate from in-memory metadata, never transcript IO.
/// Only pass actual user prompts here, never generated summaries. Other hits
/// use the section they were indexed under, and a transcript classification
/// pass can still upgrade them.
pub(crate) fn metadata_sources(
    intent_fields: &[&str],
    index: &str,
    tokens: &[String],
) -> Vec<Option<Source>> {
    tokens
        .iter()
        .map(|token| {
            if intent_fields
                .iter()
                .any(|field| field.contains(token.as_str()))
            {
                Some(Source::User)
            } else {
                best_index_source(index, token)
            }
        })
        .collect()
}

/// Bounded per-source transcript samples. Sampling each source separately
/// keeps a flood of tool output from evicting the user's prompts.
#[derive(Clone, Debug, Default)]
pub(crate) struct SourceBuckets {
    text: [String; 8],
}

impl SourceBuckets {
    /// Byte budget for one source, out of `total` for all of them. User prompts
    /// and replies get most of it since they are the strongest evidence.
    fn budget(source: Source, total: usize) -> usize {
        match source {
            Source::User => total * 3 / 8,
            Source::Assistant => total / 4,
            _ => total / 16,
        }
    }

    pub(crate) fn push(&mut self, source: Source, text: &str, total: usize) {
        push_sampled_search_text(
            &mut self.text[source.slot()],
            text,
            Self::budget(source, total),
        );
    }

    pub(crate) fn merge(&mut self, other: &Self, total: usize) {
        for source in Source::ALL {
            self.push(source, &other.text[source.slot()], total);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.text.iter().all(String::is_empty)
    }

    /// Appends every non-empty sample under its section marker, strongest first.
    pub(crate) fn render(&self, index: &mut String) {
        for source in Source::ALL.into_iter().rev() {
            let text = self.text[source.slot()].trim();
            if !text.is_empty() {
                push_mark(index, source);
                index.push_str(text);
            }
        }
    }
}

/// Collects decoded transcript strings into per-source samples.
pub(crate) struct BucketSink<'a> {
    pub(crate) buckets: &'a mut SourceBuckets,
    pub(crate) total: usize,
}

impl Sink for BucketSink<'_> {
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str> {
        let text = text.trim();
        if !text.is_empty() {
            self.buckets.push(source, text, self.total);
        }
        Ok(())
    }
}

/// Source of a preview or stored message role, such as `user` or `tool`.
pub(crate) fn message_role_source(role: &str) -> Source {
    role_source(role).unwrap_or(Source::Other)
}

pub(crate) trait Sink {
    /// Receives each decoded string. An error stops traversal.
    fn text(&mut self, text: &str, source: Source) -> Result<(), &'static str>;
}

fn role_source(role: &str) -> Option<Source> {
    Some(match role.to_ascii_lowercase().as_str() {
        "user" | "human" => Source::User,
        "assistant" | "model" | "ai" => Source::Assistant,
        "tool" | "function" | "toolresult" | "tool_result" => Source::ToolOutput,
        "system" | "developer" => Source::Other,
        _ => return None,
    })
}

/// Split a raw query into normalized (lowercased, whitespace-trimmed) search
/// tokens. Empty/whitespace-only queries yield no tokens (match everything).
pub(in super::super) fn search_query_tokens(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|token| token.to_lowercase())
        .collect()
}

pub(in super::super) fn lowercase_field(field: &str) -> std::borrow::Cow<'_, str> {
    if field.is_ascii() && !field.bytes().any(|byte| byte.is_ascii_uppercase()) {
        std::borrow::Cow::Borrowed(field)
    } else {
        std::borrow::Cow::Owned(field.to_lowercase())
    }
}

pub(crate) fn suffix_at_most(value: &str, max_bytes: usize) -> &str {
    let mut start = value.len().saturating_sub(max_bytes);
    while start < value.len() && !value.is_char_boundary(start) {
        start += 1;
    }
    &value[start..]
}

/// Keep a bounded sample from both ends of a growing transcript. Keeping only
/// the first 64 KiB made `/resume` search silently blind to every later turn in
/// a long session. The first half retains titles and early prompts while the
/// second half continuously follows the newest transcript content.
pub(crate) fn push_sampled_search_text(dst: &mut String, src: &str, limit: usize) {
    if src.is_empty() || limit == 0 {
        return;
    }
    if dst.len().saturating_add(1).saturating_add(src.len()) <= limit {
        dst.push(' ');
        dst.push_str(src);
        return;
    }

    // An oversized first message has no existing session head to preserve. Keep
    // both ends of that message instead of retaining only its suffix.
    if dst.is_empty() {
        let head_budget = limit / 2;
        let mut head_end = src.len().min(head_budget);
        while head_end > 0 && !src.is_char_boundary(head_end) {
            head_end -= 1;
        }
        dst.push_str(&src[..head_end]);
        dst.push_str(suffix_at_most(src, limit.saturating_sub(head_end)));
        return;
    }

    let head_budget = limit / 2;
    let mut head_end = dst.len().min(head_budget);
    while head_end > 0 && !dst.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let head = dst[..head_end].to_string();

    let tail_budget = limit.saturating_sub(head.len());
    let tail = if src.len().saturating_add(1) >= tail_budget {
        suffix_at_most(src, tail_budget).to_string()
    } else {
        let old_budget = tail_budget.saturating_sub(src.len() + 1);
        let old_tail = suffix_at_most(&dst[head_end..], old_budget);
        let mut tail = String::with_capacity(old_tail.len() + 1 + src.len());
        tail.push_str(old_tail);
        tail.push(' ');
        tail.push_str(src);
        tail
    };

    dst.clear();
    dst.push_str(&head);
    dst.push_str(&tail);
}

#[cfg(test)]
mod tests;
