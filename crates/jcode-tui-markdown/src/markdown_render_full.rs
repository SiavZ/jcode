// Purpose: Normalize Markdown, dispatch parser events and finish full renders with statistics and math copy records.
// Invariants: Use the same parser options in both modes and reserve streaming completion and accounting for full renders.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-render-core/src/preprocess.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_link_url_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_math_copy.rs
// ├── crates/jcode-tui-markdown/src/markdown_text_preprocess.rs
// ├── crates/jcode-tui-markdown/src/render_state.rs
// ├── crates/jcode-tui-markdown/src/render_state/blocks.rs
// ├── crates/jcode-tui-markdown/src/render_state/code.rs
// ├── external: pulldown-cmark [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/adapter_parity_tests.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_link_url_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/list_spacing.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering_reasoning_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/streaming_cache.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/structured_alignment.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/wrapping_currency.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/render_core_adapter_tests.rs
// ├── crates/jcode-tui-markdown/tests/color_dump.rs
// ├── crates/jcode-tui-markdown/tests/latex_deferred_resolution.rs
// ├── crates/jcode-tui-markdown/tests/prose_color.rs
// ├── crates/jcode-tui/src/tui/app/tests/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/session_picker/session_view.rs
// ├── crates/jcode-tui/src/tui/ui/copy_selection/tests.rs
// └── crates/jcode-tui/src/tui/ui_tests/test_state.rs
use super::*;

thread_local! {
    /// Renders performed by THIS thread. `MarkdownDebugStats::total_renders`
    /// is process-global, so tests that assert "no extra render happened
    /// between two calls" race concurrent renders on other test threads;
    /// they should diff this counter instead (see `thread_render_count`).
    static THREAD_RENDER_COUNT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Number of full markdown renders performed by the current thread. Unlike
/// `debug_stats().total_renders`, this is immune to concurrent renders on
/// other threads, making it suitable for cache-behavior assertions in
/// parallel test runs.
pub fn thread_render_count() -> u64 {
    THREAD_RENDER_COUNT.with(|c| c.get())
}

pub fn render_markdown_with_width(text: &str, max_width: Option<usize>) -> Vec<Line<'static>> {
    render_document(
        text,
        max_width,
        config_snapshot().show_link_urls,
        None,
        None,
    )
}

/// Render markdown with a foreground override for prose only.
///
/// The override is local to this render. Code, links, images, and diagram
/// placeholders retain their semantic styles, while prose keeps its modifiers.
pub fn render_markdown_with_width_and_prose_color(
    text: &str,
    max_width: Option<usize>,
    prose_color: Color,
) -> Vec<Line<'static>> {
    render_document(
        text,
        max_width,
        config_snapshot().show_link_urls,
        Some(prose_color),
        None,
    )
}

#[cfg(test)]
fn render_markdown_with_link_urls(
    text: &str,
    max_width: Option<usize>,
    show_link_urls: bool,
) -> Vec<Line<'static>> {
    render_document(text, max_width, show_link_urls, None, None)
}

/// Render markdown text to styled ratatui Lines
pub fn render_markdown(text: &str) -> Vec<Line<'static>> {
    render_markdown_with_width(text, None)
}

pub(super) fn render_document(
    text: &str,
    max_width: Option<usize>,
    show_link_urls: bool,
    prose_color: Option<Color>,
    visible_range: Option<std::ops::Range<usize>>,
) -> Vec<Line<'static>> {
    let render_start = visible_range.is_none().then(Instant::now);
    let text = jcode_render_core::normalize_latex_math(text);
    let text = escape_currency_dollars(&text);
    let text = preserve_line_oriented_softbreaks(&text);
    let text = text.as_str();
    let mut render =
        render_state::RenderState::new(max_width, show_link_urls, prose_color, visible_range);
    // Enable table parsing
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_MATH);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_GFM);
    options.insert(Options::ENABLE_DEFINITION_LIST);
    options.insert(Options::ENABLE_SMART_PUNCTUATION);
    let parser = Parser::new_ext(text, options);

    for event in parser {
        render.handle_event(event);
    }
    if render_start.is_some() {
        render.finish_streaming_code();
    }
    render.finish();
    let Some(render_start) = render_start else {
        return render.lines;
    };
    THREAD_RENDER_COUNT.with(|c| c.set(c.get() + 1));
    if let Ok(mut state) = MARKDOWN_DEBUG.lock() {
        state.stats.total_renders += 1;
        state.stats.last_render_ms = Some(render_start.elapsed().as_secs_f32() * 1000.0);
        state.stats.last_text_len = Some(text.len());
        state.stats.last_lines = Some(render.lines.len());
        state.stats.last_headings = render.dbg_headings;
        state.stats.last_code_blocks = render.dbg_code_blocks;
        state.stats.last_mermaid_blocks = render.dbg_mermaid_blocks;
        state.stats.last_tables = render.dbg_tables;
        state.stats.last_list_items = render.dbg_list_items;
        state.stats.last_blockquotes = render.dbg_blockquotes;
    }

    for line in &render.lines {
        crate::math_copy::record_inline_math_for_line(line);
    }

    render.lines
}

#[cfg(test)]
use crate::markdown_links::resolve_local_markdown_image_path;

#[cfg(test)]
#[path = "markdown_link_url_tests.rs"]
mod link_url_tests;
