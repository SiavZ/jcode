// Purpose: Render a requested line range with the configured link destination policy.
// Invariants: Preserve off-screen code placeholders and avoid duplicate URLs on autolinks.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// └── crates/jcode-tui-markdown/src/markdown_tests/cases/wrapping_currency.rs
use super::*;

pub fn render_markdown_lazy(
    text: &str,
    max_width: Option<usize>,
    visible_range: std::ops::Range<usize>,
) -> Vec<Line<'static>> {
    render_markdown_lazy_with_link_urls(
        text,
        max_width,
        visible_range,
        config_snapshot().show_link_urls,
    )
}

fn render_markdown_lazy_with_link_urls(
    text: &str,
    max_width: Option<usize>,
    visible_range: std::ops::Range<usize>,
    show_link_urls: bool,
) -> Vec<Line<'static>> {
    render_full::render_document(text, max_width, show_link_urls, None, Some(visible_range))
}

#[cfg(test)]
mod link_url_tests {
    use super::*;

    #[test]
    fn lazy_link_urls_are_opt_in_and_preserve_labels() {
        let markdown = "[docs](https://example.com) and [empty]()";
        for enabled in [false, true] {
            let lines = render_markdown_lazy_with_link_urls(markdown, Some(120), 0..100, enabled);
            let text = lines
                .iter()
                .map(Line::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            let expected = if enabled {
                "docs (https://example.com) and empty"
            } else {
                "docs and empty"
            };
            assert_eq!(text.trim(), expected);
            assert!(lines.iter().flat_map(|line| &line.spans).any(|span| {
                span.content == "docs"
                    && span.style.fg == Some(link_fg())
                    && span.style.add_modifier.contains(Modifier::UNDERLINED)
            }));
            let autolink = render_markdown_lazy_with_link_urls(
                "<https://example.com>",
                Some(120),
                0..100,
                enabled,
            );
            assert_eq!(
                autolink
                    .iter()
                    .map(Line::to_string)
                    .collect::<String>()
                    .trim(),
                "https://example.com"
            );
        }
        let default_lines = render_markdown_lazy(markdown, Some(120), 0..100);
        assert!(
            !default_lines
                .iter()
                .any(|line| line.to_string().contains("https://"))
        );
    }
}
