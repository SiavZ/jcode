// Purpose: Highlight fenced code and selected file lines and account for retained highlighted spans.
// Invariants: Key cached lines by language and content and release capacity without dropping syntax definitions or themes.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: syntect [runtime]
// └── external: two-face [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/list_spacing.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/wrapping_currency.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/tests/highlight_backend_probe.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// └── crates/jcode-tui/src/tui/ui/idle_caches.rs
use super::*;

// Syntax highlighting resources (loaded once)
static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);
static THEME_SET: LazyLock<ThemeSet> = LazyLock::new(ThemeSet::load_defaults);

// Syntax highlighting cache - keyed by (code content hash, language)
pub(super) static HIGHLIGHT_CACHE: LazyLock<Mutex<HighlightCache>> =
    LazyLock::new(|| Mutex::new(HighlightCache::new()));

/// Release derived syntax-highlighted lines. Syntax definitions and themes
/// remain available, so waking a view only needs to re-highlight its content.
pub fn clear_highlight_cache() {
    let mut cache = HIGHLIGHT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.release();
}

const HIGHLIGHT_CACHE_LIMIT: usize = 256;

#[derive(Debug, Clone, Default, Serialize)]
pub struct MarkdownDebugStats {
    pub total_renders: u64,
    pub last_render_ms: Option<f32>,
    pub last_text_len: Option<usize>,
    pub last_lines: Option<usize>,
    pub last_headings: usize,
    pub last_code_blocks: usize,
    pub last_mermaid_blocks: usize,
    pub last_tables: usize,
    pub last_list_items: usize,
    pub last_blockquotes: usize,
    pub highlight_cache_hits: u64,
    pub highlight_cache_misses: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MarkdownMemoryProfile {
    pub process_rss_bytes: Option<u64>,
    pub process_peak_rss_bytes: Option<u64>,
    pub process_virtual_bytes: Option<u64>,
    pub highlight_cache_entries: usize,
    pub highlight_cache_limit: usize,
    pub highlight_cache_lines: usize,
    pub highlight_cache_spans: usize,
    pub highlight_cache_text_bytes: usize,
    pub highlight_cache_estimate_bytes: usize,
}

#[derive(Debug, Clone, Default)]
pub(super) struct MarkdownDebugState {
    pub(super) stats: MarkdownDebugStats,
}

pub(super) static MARKDOWN_DEBUG: LazyLock<Mutex<MarkdownDebugState>> =
    LazyLock::new(|| Mutex::new(MarkdownDebugState::default()));

pub(super) struct HighlightCache {
    pub(super) entries: HashMap<u64, Vec<Line<'static>>>,
}

impl HighlightCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    fn get(&self, hash: u64) -> Option<Vec<Line<'static>>> {
        self.entries.get(&hash).cloned()
    }

    fn release(&mut self) {
        *self = Self::new();
    }

    fn insert(&mut self, hash: u64, lines: Vec<Line<'static>>) {
        // Evict if cache is too large
        if self.entries.len() >= HIGHLIGHT_CACHE_LIMIT {
            self.entries.clear();
        }
        self.entries.insert(hash, lines);
    }
}

#[cfg(test)]
#[test]
fn highlight_cache_release_drops_capacity_and_can_rebuild() {
    let mut cache = HighlightCache::new();
    cache.insert(1, vec![Line::from("highlighted text".repeat(100))]);
    let retained_lines = cache.get(1).unwrap();
    cache.release();
    assert!(cache.entries.is_empty());
    assert_eq!(cache.entries.capacity(), 0);
    assert!(cache.get(1).is_none());
    assert!(
        !retained_lines.is_empty(),
        "caller-owned lines remain valid"
    );
    cache.insert(2, vec![Line::from("rebuilt")]);
    assert_eq!(cache.get(2).unwrap()[0].to_string(), "rebuilt");
}

fn hash_code(code: &str, lang: Option<&str>) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    lang.hash(&mut hasher);
    hasher.finish()
}

/// Highlight a code block with syntax highlighting (cached)
/// This is the primary entry point for code highlighting - uses a cache
/// to avoid re-highlighting the same code multiple times during streaming.
pub(super) fn highlight_code_cached(code: &str, lang: Option<&str>) -> Vec<Line<'static>> {
    let hash = hash_code(code, lang);

    // Check cache first
    if let Ok(cache) = HIGHLIGHT_CACHE.lock()
        && let Some(lines) = cache.get(hash)
    {
        if let Ok(mut state) = MARKDOWN_DEBUG.lock() {
            state.stats.highlight_cache_hits += 1;
        }
        return lines;
    }

    // Cache miss - do the highlighting
    if let Ok(mut state) = MARKDOWN_DEBUG.lock() {
        state.stats.highlight_cache_misses += 1;
    }
    let lines = highlight_code(code, lang);

    // Store in cache
    if let Ok(mut cache) = HIGHLIGHT_CACHE.lock() {
        cache.insert(hash, lines.clone());
    }

    lines
}

/// Highlight a code block with syntax highlighting
pub(super) fn highlight_code(code: &str, lang: Option<&str>) -> Vec<Line<'static>> {
    let mut lines = Vec::new();

    // Try to find syntax for the language
    let syntax = lang
        .and_then(|l| SYNTAX_SET.find_syntax_by_token(l))
        .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());

    let theme = &THEME_SET.themes["base16-ocean.dark"];
    let mut highlighter = HighlightLines::new(syntax, theme);

    for line in code.lines() {
        let highlighted = highlighter.highlight_line(line, &SYNTAX_SET);

        match highlighted {
            Ok(ranges) => {
                lines.push(Line::from(syntect_ranges_to_spans(ranges)));
            }
            Err(_) => {
                // Fallback to plain text
                lines.push(Line::from(Span::styled(
                    line.to_string(),
                    Style::default().fg(code_fg()),
                )));
            }
        }
    }

    lines
}

/// Convert syntect ranges to spans, merging neighbours whose terminal style is
/// identical. Syntect emits one range per scope token, so code lines produced
/// ~3 bytes per span; each `Span` is ~56 bytes, which made span structs the
/// dominant cost (20 MB of 26 MB) of a long session's prepared body cache.
fn syntect_ranges_to_spans(ranges: Vec<(SynStyle, &str)>) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(ranges.len().min(8));
    for (style, text) in ranges {
        let style = syntect_to_ratatui_style(style);
        if let Some(last) = spans.last_mut() {
            // Whitespace shows no foreground colour, so a whitespace run can
            // join either neighbour when background and modifiers match.
            let same_ink = last.style.bg == style.bg
                && last.style.add_modifier == style.add_modifier
                && last.style.sub_modifier == style.sub_modifier
                && last.style.underline_color == style.underline_color;
            if last.style == style || (same_ink && text.trim().is_empty()) {
                last.content.to_mut().push_str(text);
                continue;
            }
            if same_ink && last.content.trim().is_empty() {
                last.content.to_mut().push_str(text);
                last.style = style;
                continue;
            }
        }
        spans.push(Span::styled(text.to_string(), style));
    }
    spans.shrink_to_fit();
    spans
}

/// Convert syntect style to ratatui style
fn syntect_to_ratatui_style(style: SynStyle) -> Style {
    let fg = rgb(style.foreground.r, style.foreground.g, style.foreground.b);
    Style::default().fg(fg)
}

/// Highlight a single line of code (for diff display)
/// Returns styled spans for the line, or None if highlighting fails
/// `ext` is the file extension (e.g., "rs", "py", "js")
pub fn highlight_line(code: &str, ext: Option<&str>) -> Vec<Span<'static>> {
    let syntax = ext
        .and_then(|e| SYNTAX_SET.find_syntax_by_extension(e))
        .or_else(|| ext.and_then(|e| SYNTAX_SET.find_syntax_by_token(e)))
        .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());

    let theme = &THEME_SET.themes["base16-ocean.dark"];
    let mut highlighter = HighlightLines::new(syntax, theme);

    match highlighter.highlight_line(code, &SYNTAX_SET) {
        Ok(ranges) => syntect_ranges_to_spans(ranges),
        Err(_) => {
            vec![Span::raw(code.to_string())]
        }
    }
}

/// Highlight a full file and return spans for specific line numbers (1-indexed)
/// Used for comparison logging with single-line approach
pub fn highlight_file_lines(
    content: &str,
    ext: Option<&str>,
    line_numbers: &[usize],
) -> Vec<(usize, Vec<Span<'static>>)> {
    let syntax = ext
        .and_then(|e| SYNTAX_SET.find_syntax_by_extension(e))
        .or_else(|| ext.and_then(|e| SYNTAX_SET.find_syntax_by_token(e)))
        .unwrap_or_else(|| SYNTAX_SET.find_syntax_plain_text());

    let theme = &THEME_SET.themes["base16-ocean.dark"];
    let mut highlighter = HighlightLines::new(syntax, theme);

    let mut results = Vec::new();
    let lines: Vec<&str> = content.lines().collect();

    for (i, line) in lines.iter().enumerate() {
        let line_num = i + 1; // 1-indexed
        if let Ok(ranges) = highlighter.highlight_line(line, &SYNTAX_SET)
            && line_numbers.contains(&line_num)
        {
            results.push((line_num, syntect_ranges_to_spans(ranges)));
        }
    }

    results
}

pub fn debug_stats() -> MarkdownDebugStats {
    if let Ok(state) = MARKDOWN_DEBUG.lock() {
        return state.stats.clone();
    }
    MarkdownDebugStats::default()
}

pub fn debug_memory_profile() -> MarkdownMemoryProfile {
    let process = crate::process_memory_snapshot();
    let mut profile = MarkdownMemoryProfile {
        process_rss_bytes: process.rss_bytes,
        process_peak_rss_bytes: process.peak_rss_bytes,
        process_virtual_bytes: process.virtual_bytes,
        highlight_cache_limit: HIGHLIGHT_CACHE_LIMIT,
        ..MarkdownMemoryProfile::default()
    };

    if let Ok(cache) = HIGHLIGHT_CACHE.lock() {
        profile.highlight_cache_entries = cache.entries.len();
        for lines in cache.entries.values() {
            profile.highlight_cache_lines += lines.len();
            profile.highlight_cache_estimate_bytes += estimate_lines_bytes(lines);
            for line in lines {
                profile.highlight_cache_spans += line.spans.len();
                profile.highlight_cache_text_bytes += line
                    .spans
                    .iter()
                    .map(|span| span.content.len())
                    .sum::<usize>();
            }
        }
    }

    profile
}

pub fn reset_debug_stats() {
    if let Ok(mut state) = MARKDOWN_DEBUG.lock() {
        state.stats = MarkdownDebugStats::default();
    }
}

pub(super) fn estimate_lines_bytes(lines: &[Line<'static>]) -> usize {
    lines
        .iter()
        .map(|line| {
            std::mem::size_of::<Line<'static>>()
                + line.spans.len() * std::mem::size_of::<Span<'static>>()
                + line
                    .spans
                    .iter()
                    .map(|span| span.content.len())
                    .sum::<usize>()
        })
        .sum()
}

pub fn debug_stats_json() -> Option<serde_json::Value> {
    let Ok(value) = serde_json::to_value(debug_stats()) else {
        return None;
    };
    Some(value)
}

#[cfg(test)]
mod lean_highlighting_tests {
    use super::*;

    #[test]
    fn lean_fences_and_file_lines_have_token_colors() {
        let code = "theorem identity (n : Nat) : n = n := by rfl";
        let block = highlight_code(code, Some("lean"));
        for spans in [&block[0].spans, &highlight_line(code, Some("lean"))] {
            assert_eq!(
                spans.iter().map(|s| s.content.as_ref()).collect::<String>(),
                code
            );
            assert!(spans.windows(2).any(|w| w[0].style.fg != w[1].style.fg));
        }
    }
}
