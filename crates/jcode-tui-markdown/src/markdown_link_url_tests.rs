// Purpose: Check full-render URL suffixes and local image eligibility.
// Invariants: Keep autolinks single, reject remote image paths and preserve link styling.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_link_url_tests.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_links.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── external: ratatui [test]
// └── external: tempfile [test]
//! Validate optional Markdown URL suffixes without duplicating autolinks.
use super::*;

#[test]
fn full_link_urls_are_opt_in_and_preserve_labels() {
    let markdown = "[docs](https://example.com) and [empty]()";
    for enabled in [false, true] {
        let lines = render_markdown_with_link_urls(markdown, Some(120), enabled);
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
        let autolink = render_markdown_with_link_urls("<https://example.com>", Some(120), enabled);
        assert_eq!(
            autolink
                .iter()
                .map(Line::to_string)
                .collect::<String>()
                .trim(),
            "https://example.com"
        );
    }
    assert!(!MarkdownConfigSnapshot::default().show_link_urls);
    let default_lines = render_markdown_with_width(markdown, Some(120));
    assert!(
        !default_lines
            .iter()
            .any(|line| line.to_string().contains("https://"))
    );
}

#[test]
fn resolve_local_markdown_image_path_filters_remote_and_non_image_urls() {
    assert!(resolve_local_markdown_image_path("https://example.com/a.png").is_none());
    assert!(resolve_local_markdown_image_path("http://example.com/a.png").is_none());
    assert!(resolve_local_markdown_image_path("data:image/png;base64,AAAA").is_none());
    assert!(resolve_local_markdown_image_path("/nonexistent/path/image.png").is_none());
    assert!(resolve_local_markdown_image_path("").is_none());
}

#[cfg(feature = "mermaid-renderer")]
#[test]
fn local_markdown_image_renders_inline_placeholder_when_protocol_available() {
    // Minimal valid 1x1 PNG
    const PNG_1X1: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let dir = tempfile::tempdir().expect("tempdir");
    let img_path = dir.path().join("sample.png");
    std::fs::write(&img_path, PNG_1X1).expect("write png");

    let md = format!("![Before / After]({})", img_path.display());
    let lines = mermaid::with_image_protocol_override(Some(true), || {
        render_markdown_with_width(&md, Some(80))
    });
    assert!(
        lines
            .iter()
            .any(|line| mermaid::parse_inline_image_placeholder(line).is_some()),
        "expected inline image placeholder for local PNG"
    );
    assert!(
        lines
            .iter()
            .any(|line| line.to_string().contains("Before / After")),
        "expected alt caption below inline image"
    );
}
