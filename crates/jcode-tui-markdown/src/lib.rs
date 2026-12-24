// Purpose: Expose Markdown rendering and copy APIs, snapshot hooks, palette and shared block primitives.
// Invariants: Keep configuration defaults available without hooks and recognize deferred math and diagram rows after truncation.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-render-core/src/reasoning.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_math_copy.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/markdown_text_preprocess.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-markdown/src/markdown_wrap.rs
// ├── crates/jcode-tui-markdown/src/render_core_adapter.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-workspace/src/lib.rs
// ├── external: pulldown-cmark [runtime]
// ├── external: ratatui [runtime]
// ├── external: serde [runtime]
// ├── external: syntect [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/alignment.rs
// ├── crates/jcode-tui-markdown/src/checkpoint_tests.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/markdown_link_url_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_math_copy.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering_reasoning_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/streaming_cache.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/structured_alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_text_preprocess.rs
// ├── crates/jcode-tui-markdown/src/render_core_adapter.rs
// ├── crates/jcode-tui-markdown/src/render_core_adapter_tests.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── crates/jcode-tui-markdown/src/render_state/inline.rs
// ├── crates/jcode-tui-markdown/src/spacing.rs
// ├── crates/jcode-tui-markdown/tests/color_dump.rs
// ├── crates/jcode-tui-markdown/tests/highlight_backend_probe.rs
// ├── crates/jcode-tui-markdown/tests/latex_deferred_resolution.rs
// ├── crates/jcode-tui-markdown/tests/latex_draw_path_latency.rs
// ├── crates/jcode-tui-markdown/tests/prose_color.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_transcript.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_header/header_tests.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_incremental.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/mermaid_pending.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic/body_cache/incremental_prepare.rs
// └── crates/jcode-tui/src/tui/ui_tests/prepare/thinking.rs
#![deny(unsafe_code)]
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ratatui::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Style as SynStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use unicode_width::UnicodeWidthStr;

#[cfg(feature = "mermaid-renderer")]
use jcode_tui_mermaid as mermaid;

#[cfg(not(feature = "mermaid-renderer"))]
#[path = "markdown_mermaid_fallback.rs"]
mod mermaid;

#[path = "markdown_types.rs"]
mod types;

pub use types::{
    CopyTargetKind, DiagramDisplayMode, LatexRenderingMode, MarkdownSpacingMode, RawCopyTarget,
};

#[derive(Debug, Clone, Copy)]
pub struct MarkdownConfigSnapshot {
    pub diagram_mode: DiagramDisplayMode,
    pub markdown_spacing: MarkdownSpacingMode,
    /// Append link destinations after labels. Disabled by default.
    pub show_link_urls: bool,
    pub mermaid_enabled: bool,
    pub latex_rendering: LatexRenderingMode,
}

impl Default for MarkdownConfigSnapshot {
    fn default() -> Self {
        Self {
            diagram_mode: DiagramDisplayMode::default(),
            markdown_spacing: MarkdownSpacingMode::default(),
            show_link_urls: false,
            mermaid_enabled: true,
            latex_rendering: LatexRenderingMode::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessMemorySnapshot {
    pub rss_bytes: Option<u64>,
    pub peak_rss_bytes: Option<u64>,
    pub virtual_bytes: Option<u64>,
}

static CONFIG_SNAPSHOT_HOOK: LazyLock<Mutex<fn() -> MarkdownConfigSnapshot>> =
    LazyLock::new(|| Mutex::new(default_config_snapshot));
static MEMORY_SNAPSHOT_HOOK: LazyLock<Mutex<fn() -> ProcessMemorySnapshot>> =
    LazyLock::new(|| Mutex::new(default_memory_snapshot));

fn default_config_snapshot() -> MarkdownConfigSnapshot {
    MarkdownConfigSnapshot::default()
}

fn default_memory_snapshot() -> ProcessMemorySnapshot {
    ProcessMemorySnapshot::default()
}

pub fn set_config_snapshot_hook(hook: fn() -> MarkdownConfigSnapshot) {
    if let Ok(mut current) = CONFIG_SNAPSHOT_HOOK.lock() {
        *current = hook;
    }
}

pub fn set_memory_snapshot_hook(hook: fn() -> ProcessMemorySnapshot) {
    if let Ok(mut current) = MEMORY_SNAPSHOT_HOOK.lock() {
        *current = hook;
    }
}

/// Missing optional TeX tooling is configuration information, not a warning.
pub use latex_image::error_is_missing_toolchain as latex_error_is_missing_toolchain;

pub use latex_image::{
    HandtermNativeLatex, encode_handterm_latex_apc, handterm_native_latex_for_hash,
};

pub(crate) fn config_snapshot() -> MarkdownConfigSnapshot {
    CONFIG_SNAPSHOT_HOOK
        .lock()
        .map(|hook| hook())
        .unwrap_or_default()
}

pub(crate) fn process_memory_snapshot() -> ProcessMemorySnapshot {
    MEMORY_SNAPSHOT_HOOK
        .lock()
        .map(|hook| hook())
        .unwrap_or_default()
}

#[path = "markdown_context.rs"]
mod context;
#[path = "markdown_wrap.rs"]
mod wrap;

#[cfg(test)]
pub(crate) use context::with_markdown_spacing_mode_override;
pub use context::{
    center_code_blocks, get_diagram_mode_override, mermaid_rendering_enabled,
    set_center_code_blocks, set_diagram_mode_override, with_center_code_blocks,
    with_deferred_mermaid_render_context, with_diagram_mode_scope, with_mermaid_rendering_override,
};
use context::{
    deferred_mermaid_render_context_enabled, effective_markdown_spacing_mode,
    mermaid_should_register_active, should_render_mermaid_block, streaming_render_context_enabled,
    with_streaming_render_context,
};

#[path = "latex_dispatch.rs"]
mod latex_image;
#[path = "markdown_latex_image.rs"]
mod latex_toolchain;
#[path = "markdown_math_copy.rs"]
mod math_copy;
pub use math_copy::{
    InlineMathSpan, inline_math_spans, inline_math_spans_for_plain_line,
    record_inline_math_for_line,
};
#[path = "markdown_render_full.rs"]
mod render_full;
#[path = "markdown_render_lazy.rs"]
mod render_lazy;
#[path = "markdown_render_support.rs"]
mod render_support;

mod markdown_links;
pub use markdown_links::markdown_link_target;

mod render_core_adapter;
pub use render_core_adapter::{
    document_to_lines, render_markdown_via_core, render_markdown_via_core_wrapped,
    styled_line_to_line,
};

pub use render_full::{
    render_markdown_with_width, render_markdown_with_width_and_prose_color, thread_render_count,
};
pub use render_lazy::render_markdown_lazy;
pub use render_support::extract_copy_targets_from_rendered_lines;

/// Reasoning-line markdown formatters and the zero-width sentinel they use.
///
/// These pure-string helpers were moved to `jcode-render-core` so the
/// foundation/streaming layer can format reasoning without depending on any
/// `jcode-tui-*` crate. Re-exported here so existing
/// `jcode_tui_markdown::{reasoning_line_markup, reasoning_partial_markup,
/// REASONING_SENTINEL}` paths keep working.
pub use jcode_render_core::{REASONING_SENTINEL, reasoning_line_markup, reasoning_partial_markup};

/// One-line collapsed reasoning summary markup (e.g. `▸ thought (3 lines)`).
///
/// Moved to `jcode-render-core` (pure/backend-neutral) so the foundation/
/// streaming layer can format it without depending on any `jcode-tui-*` crate.
/// Re-exported here so the existing
/// `jcode_tui_markdown::reasoning_summary_line_markup` path keeps working.
pub use jcode_render_core::reasoning_summary_line_markup;

mod alignment;
mod highlight;
mod render_state;
mod spacing;
pub use alignment::recenter_structured_blocks_for_display;
use alignment::*;
#[cfg(test)]
use highlight::HIGHLIGHT_CACHE;
use highlight::{MARKDOWN_DEBUG, highlight_code_cached};
pub use highlight::{
    MarkdownDebugStats, MarkdownMemoryProfile, clear_highlight_cache, debug_memory_profile,
    debug_stats, debug_stats_json, highlight_file_lines, highlight_line, reset_debug_stats,
};
pub use latex_image::set_latex_log_hook;
pub use render_full::render_markdown;
pub use render_support::render_table_with_width;
use render_support::{
    line_plain_text, placeholder_code_block, ranges_overlap, render_table_aligned,
};
use spacing::*;

/// Incremental markdown renderer for streaming content
///
/// This renderer caches previously rendered lines and only re-renders
/// the portion of text that has changed, significantly improving
/// performance during LLM streaming.
#[path = "markdown_incremental.rs"]
mod incremental;

pub use incremental::IncrementalMarkdownRenderer;

// Colors matching ui.rs palette
use jcode_tui_workspace::color_support::rgb;
const MATH_FOREGROUND: (u8, u8, u8) = (255, 255, 255);
const MATH_INLINE_FOREGROUND: (u8, u8, u8) = (255, 255, 255);

fn code_bg() -> Color {
    rgb(45, 45, 45)
}
fn code_fg() -> Color {
    rgb(180, 180, 180)
}
fn math_fg() -> Color {
    rgb(MATH_FOREGROUND.0, MATH_FOREGROUND.1, MATH_FOREGROUND.2)
}
fn math_inline_fg() -> Color {
    rgb(
        MATH_INLINE_FOREGROUND.0,
        MATH_INLINE_FOREGROUND.1,
        MATH_INLINE_FOREGROUND.2,
    )
}
fn link_fg() -> Color {
    rgb(120, 180, 240)
}
fn html_fg() -> Color {
    rgb(140, 140, 150)
}
fn text_color() -> Color {
    rgb(200, 200, 195)
}
fn bold_color() -> Color {
    rgb(240, 240, 235)
}
fn heading_h1_color() -> Color {
    rgb(255, 215, 100)
}
fn heading_h2_color() -> Color {
    rgb(240, 190, 90)
}
fn heading_h3_color() -> Color {
    rgb(220, 170, 80)
}
fn heading_color() -> Color {
    rgb(200, 155, 75)
}
fn md_dim_color() -> Color {
    rgb(100, 100, 100)
}
const RULE_LEN: usize = 24;

#[derive(Debug, Clone)]
struct ListRenderState {
    ordered: bool,
    next_index: u64,
    item_line_starts: Vec<usize>,
    max_marker_digits: usize,
}

#[derive(Debug, Default)]
struct CenteredStructuredBlockState {
    depth: usize,
    start_line: Option<usize>,
    ranges: Vec<std::ops::Range<usize>>,
}

fn mermaid_sidebar_placeholder(text: &str) -> Line<'static> {
    Line::from(Span::styled(
        text.to_string(),
        Style::default().fg(md_dim_color()),
    ))
    .left_aligned()
}

/// Placeholder text emitted while a deferred mermaid render runs in the
/// background. Cache layers above the markdown renderer use
/// [`line_is_mermaid_pending_placeholder`] to detect prepared content that
/// must be re-rendered once the background render completes (the deferred
/// render epoch advances).
pub const MERMAID_PENDING_PLACEHOLDER_TEXT: &str = "↻ rendering mermaid diagram...";

/// Placeholder emitted while a deferred LaTeX image render runs in the
/// background. Shares the pending-detection prefix with the mermaid
/// placeholder so the same cache-invalidation path covers both.
pub const MATH_PENDING_PLACEHOLDER_TEXT: &str = "↻ rendering math...";

/// Prefix used to recognize the pending placeholder even when a narrow width
/// wraps its tail onto a following line.
const MERMAID_PENDING_MATCH_PREFIX: &str = "↻ rendering";

/// True when `line` is a deferred-render pending placeholder (mermaid or
/// math). Tolerates leading/trailing padding spans added by centered display
/// modes and the truncated tail produced when a narrow width wraps it.
///
/// Matches on the line's joined text rather than a single span: the wrapping
/// pass splits a line into one span per word, so a per-span test silently
/// stops recognizing placeholders once content reaches the wrapper. That made
/// prepared bodies miss their staleness stamp, leaving "rendering..." on
/// screen permanently because no cache layer knew to rebuild.
pub fn line_is_mermaid_pending_placeholder(line: &Line<'_>) -> bool {
    let joined: String = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    joined.trim().starts_with(MERMAID_PENDING_MATCH_PREFIX)
}

fn parse_opening_fence(line: &str) -> Option<(char, usize)> {
    let indent = line.chars().take_while(|c| *c == ' ').count();
    if indent > 3 {
        return None;
    }
    let trimmed = &line[indent..];
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }

    let fence_len = trimmed.chars().take_while(|c| *c == first).count();
    if fence_len < 3 {
        return None;
    }

    Some((first, fence_len))
}

fn is_closing_fence(line: &str, fence_char: char, min_len: usize) -> bool {
    let indent = line.chars().take_while(|c| *c == ' ').count();
    if indent > 3 {
        return false;
    }
    let trimmed = &line[indent..];

    let fence_len = trimmed.chars().take_while(|c| *c == fence_char).count();
    if fence_len < min_len {
        return false;
    }

    trimmed[fence_len..].trim().is_empty()
}

/// Shown once per rendered message when image mode had to fall back to the
/// Unicode approximation because no TeX toolchain is installed.
pub const LATEX_INSTALL_HINT_TEXT: &str = "LaTeX is not installed, so math is shown as a text approximation. Install TeX Live (latex + dvipng) for typeset math, or set display.latex_rendering = \"unicode\" to hide this.";

#[path = "latex_fallback.rs"]
mod latex_fallback;
use latex_fallback::{latex_image_lines, push_latex_install_hint_if_needed};

fn table_color() -> Color {
    rgb(150, 150, 150)
}

use latex_fallback::{
    math_display_lines, math_inline_span, raw_math_display_lines, raw_math_inline_span,
};

/// Escape dollar signs that look like currency amounts so the math parser
/// doesn't swallow them.  Currency: `$` followed by a digit (e.g. `$35`,
/// `$5.99`).  We turn those into `\$` which pulldown-cmark passes through
/// as literal text rather than starting an inline-math span.
///
/// We skip dollars inside code spans/fences and already-escaped `\$`.
#[path = "markdown_text_preprocess.rs"]
pub(crate) mod text_preprocess;
pub(crate) use text_preprocess::{escape_currency_dollars, preserve_line_oriented_softbreaks};

#[path = "display_helpers.rs"]
mod display_helpers;
pub use display_helpers::progress_bar;
pub use display_helpers::progress_line;
pub use display_helpers::wrap_line;
pub use display_helpers::wrap_lines;

#[cfg(test)]
#[path = "markdown_tests/mod.rs"]
mod tests;
