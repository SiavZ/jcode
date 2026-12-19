// Purpose: Verify styled prose, math source recovery, copy regions and link rendering.
// Invariants: Keep literal code intact, separate quote and code targets and preserve formula delimiters.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// ├── crates/jcode-tui-markdown/src/display_helpers.rs
// ├── crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_incremental.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/markdown_math_copy.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_support.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// └── external: ratatui [test]
#[test]
fn test_simple_markdown() {
    let lines = render_markdown("Hello **world**");
    assert!(!lines.is_empty());
}

#[test]
fn test_h1_h2_headings_render_bold_and_underlined() {
    let lines = render_markdown("# Title\n\n## Section\n\n### Sub\n\nbody");
    let heading_mods = |needle: &str| {
        lines
            .iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.contains(needle))
            .map(|s| s.style.add_modifier)
            .unwrap_or_else(|| panic!("missing heading span {needle}"))
    };
    for needle in ["Title", "Section"] {
        let mods = heading_mods(needle);
        assert!(mods.contains(Modifier::BOLD), "{needle} should be bold");
        assert!(
            mods.contains(Modifier::UNDERLINED),
            "{needle} should be underlined"
        );
    }
    let sub = heading_mods("Sub");
    assert!(sub.contains(Modifier::BOLD), "h3 stays bold");
    assert!(
        !sub.contains(Modifier::UNDERLINED),
        "h3 should not be underlined"
    );
}

#[test]
fn test_latex_none_mode_helpers_preserve_source_and_delimiters() {
    assert_eq!(
        line_to_string(&Line::from(raw_math_inline_span(r"x^2 + \alpha"))),
        "$x^2 + \\alpha$"
    );
    let display: Vec<String> = raw_math_display_lines(r"\frac{x}{y}")
        .iter()
        .map(line_to_string)
        .collect();
    assert_eq!(display[1], "│ $$");
    assert_eq!(display[2], "│ \\frac{x}{y}");
    assert_eq!(display[3], "│ $$");
}

#[test]
fn test_latex_unicode_mode_helpers_convert_supported_notation() {
    assert_eq!(
        line_to_string(&Line::from(math_inline_span(r"x^2 + \alpha"))),
        "x² + α"
    );
    let display: Vec<String> = math_display_lines(r"\frac{x+1}{y}")
        .iter()
        .map(line_to_string)
        .collect();
    assert!(display.iter().any(|line| line.contains("x+1")));
    assert!(display.iter().any(|line| line.contains('─')));
}

#[test]
fn test_code_block() {
    let lines = render_markdown("```rust\nfn main() {}\n```");
    assert!(!lines.is_empty());
}

#[test]
fn unicode_display_math_copy_target_yields_latex_source() {
    let lines = math_display_lines(r"\frac{\partial L}{\partial \theta_{17}}");
    let targets = crate::extract_copy_targets_from_rendered_lines(&lines);
    assert_eq!(targets.len(), 1);
    assert_eq!(
        targets[0].kind,
        crate::CopyTargetKind::Math { display: true }
    );
    assert_eq!(
        targets[0].content,
        "$$\n\\frac{\\partial L}{\\partial \\theta_{17}}\n$$"
    );
}

#[test]
fn unicode_inline_math_spans_map_back_to_latex_source() {
    let lines = render_markdown_with_width(r"Euler: $e^{i\pi_{93}} + 1 = 0$ ok", Some(80));
    let line = lines
        .iter()
        .find(|line| line_to_string(line).starts_with("Euler"))
        .expect("prose line");
    let plain = line_to_string(line);
    let spans = crate::inline_math_spans_for_plain_line(&plain).expect("recorded spans");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].source, r"e^{i\pi_{93}} + 1 = 0");
    assert_eq!(spans[0].start_col, "Euler: ".len());
}

#[test]
fn missing_tex_toolchain_shows_install_hint_once_in_image_mode() {
    let md = "$$\n\\frac{a_{41}}{b}\n$$\n\ntext\n\n$$\n\\sqrt{c_{41}}\n$$";
    let render = |missing| {
        crate::latex_toolchain::with_toolchain_missing_override(missing, || {
            mermaid::with_image_protocol_override(Some(true), || {
                lines_to_string(&render_markdown_with_width(md, Some(80)))
            })
        })
    };
    let missing = render(true);
    assert_eq!(
        missing.matches(crate::LATEX_INSTALL_HINT_TEXT).count(),
        1,
        "{missing}"
    );
    let lazy = crate::latex_toolchain::with_toolchain_missing_override(true, || {
        mermaid::with_image_protocol_override(Some(true), || {
            lines_to_string(&render_markdown_lazy(md, Some(80), 0..100))
        })
    });
    assert_eq!(
        lazy.matches(crate::LATEX_INSTALL_HINT_TEXT).count(),
        1,
        "{lazy}"
    );
    // Without an image-capable terminal the hint would be misleading.
    let no_protocol = crate::latex_toolchain::with_toolchain_missing_override(true, || {
        mermaid::with_image_protocol_override(Some(false), || {
            lines_to_string(&render_markdown_with_width(md, Some(80)))
        })
    });
    assert!(!no_protocol.contains(crate::LATEX_INSTALL_HINT_TEXT));
}

#[test]
fn test_common_latex_containers_render_as_terminal_math() {
    let cases = [
        r"Inline \(\alpha_2 + x^2\).",
        r"\[\frac{x+1}{y}\]",
        "```math\n\\frac{x+1}{y}\n```",
        "```latex\n\\begin{bmatrix}a & b \\\\ c & d\\end{bmatrix}\n```",
        r"\begin{align*}x &= 1 \\ y &= 2\end{align*}",
    ];

    for markdown in cases {
        let full = lines_to_string(&render_markdown_with_width(markdown, Some(80)));
        let lazy = lines_to_string(&render_markdown_lazy(markdown, Some(80), 0..100));
        assert_eq!(lazy, full, "{markdown}");
        assert!(!full.contains("\\frac"), "{markdown}: {full}");
        assert!(!full.contains("\\begin"), "{markdown}: {full}");
        if !markdown.starts_with("Inline") {
            assert!(full.contains("┌─ math"), "{markdown}: {full}");
        }
    }
}

#[test]
fn test_latex_syntax_inside_generic_code_remains_literal() {
    let markdown = "Inline `\\(x^2\\)`\n\n```rust\nlet formula = r\"\\[x^2\\]\";\n```";
    let rendered = lines_to_string(&render_markdown(markdown));
    assert!(rendered.contains("\\(x^2\\)"), "{rendered}");
    assert!(rendered.contains("\\[x^2\\]"), "{rendered}");
    assert!(!rendered.contains("┌─ math"), "{rendered}");
}

#[test]
fn test_extract_copy_targets_from_rendered_lines_for_code_block() {
    let lines = render_markdown("before\n\n```rust\nfn main() {}\nprintln!(\"hi\");\n```\n\nafter");
    let targets = extract_copy_targets_from_rendered_lines(&lines);

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert_eq!(
        target.kind,
        CopyTargetKind::CodeBlock {
            language: Some("rust".to_string())
        }
    );
    assert_eq!(target.content, "fn main() {}\nprintln!(\"hi\");");
    assert_eq!(target.start_raw_line, target.badge_raw_line);
    assert!(target.end_raw_line > target.start_raw_line);
}

#[test]
fn test_extract_copy_targets_from_rendered_lines_for_blockquote() {
    let lines = render_markdown("before\n\n> quoted line\n> second line\n\nafter");
    let targets = extract_copy_targets_from_rendered_lines(&lines);

    assert_eq!(targets.len(), 1);
    let target = &targets[0];
    assert_eq!(target.kind, CopyTargetKind::Blockquote);
    assert_eq!(target.content, "quoted line\nsecond line");
    assert_eq!(target.start_raw_line, target.badge_raw_line);
    assert!(target.end_raw_line > target.start_raw_line);
}

#[test]
fn test_blockquote_blank_lines_keep_continuous_gutters() {
    let cases = [
        (
            "Before\n\n> Hello,\n>\n> A longer paragraph.\n>\n> Thanks,\n> Someone\n\nAfter",
            "Before\n\n│ Hello,\n│ \n│ A longer paragraph.\n│ \n│ Thanks,\n│ Someone\n\nAfter",
        ),
        (
            "> Outer\n>\n>> Inner one\n>>\n>> Inner two\n>\n> Outer again",
            "│ Outer\n│ \n│ │ Inner one\n│ │ \n│ │ Inner two\n│ \n│ Outer again",
        ),
        (
            "> First quote\n\n> Separate quote",
            "│ First quote\n\n│ Separate quote",
        ),
        ("> Single paragraph\n>\n", "│ Single paragraph"),
    ];
    for mode in [MarkdownSpacingMode::Compact, MarkdownSpacingMode::Document] {
        for (markdown, expected) in cases {
            with_markdown_spacing_mode_override(Some(mode), || {
                let full = render_markdown(markdown);
                assert_eq!(lines_to_string(&full), expected, "{markdown}");
                let lazy = render_markdown_lazy(markdown, None, 0..100);
                assert_eq!(lazy, full);
                assert_eq!(lines_to_string(&wrap_lines(full.clone(), 80)), expected);
                for line in full
                    .iter()
                    .filter(|line| line_to_string(line).trim() == "│")
                {
                    assert_eq!(line.spans[0].style.fg, Some(md_dim_color()));
                    assert_eq!(line.alignment, Some(Alignment::Left));
                }
            });
        }
    }
}

#[test]
fn test_blockquote_copy_preserves_paragraph_breaks() {
    let lines = render_markdown("> Hello\n>\n> A paragraph\n>\n> Thanks");
    let targets = extract_copy_targets_from_rendered_lines(&lines);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].content, "Hello\n\nA paragraph\n\nThanks");
}

#[test]
fn test_blockquote_streaming_and_narrow_wrapping_keep_gutters() {
    let markdown =
        "> A long opening paragraph with several words.\n>\n> A second paragraph.\n>\n> Thanks";
    let mut incremental = IncrementalMarkdownRenderer::new(Some(16));
    for end in 1..=markdown.len() {
        let prefix = &markdown[..end];
        let full = render_markdown_with_width(prefix, Some(16));
        let streamed = incremental.update(prefix);
        assert_eq!(streamed, full, "prefix {prefix:?}");
        let wrapped = wrap_lines(full, 16);
        for line in wrapped {
            let text = line_to_string(&line);
            assert!(text.starts_with("│ "), "lost quote gutter: {text:?}");
            assert!(line.width() <= 16);
        }
    }
}

#[test]
fn test_extract_copy_targets_nested_blockquote_strips_all_gutters() {
    let lines = render_markdown("> outer\n>> inner");
    let targets = extract_copy_targets_from_rendered_lines(&lines);

    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].kind, CopyTargetKind::Blockquote);
    assert_eq!(targets[0].content, "outer\n\ninner");
}

#[test]
fn test_extract_copy_targets_blockquote_and_code_block_are_separate() {
    let lines = render_markdown("> quoted\n\n```rust\nfn main() {}\n```");
    let targets = extract_copy_targets_from_rendered_lines(&lines);

    assert_eq!(targets.len(), 2);
    assert_eq!(targets[0].kind, CopyTargetKind::Blockquote);
    assert_eq!(targets[0].content, "quoted");
    assert_eq!(
        targets[1].kind,
        CopyTargetKind::CodeBlock {
            language: Some("rust".to_string())
        }
    );
}

#[test]
fn test_extract_copy_targets_table_rows_are_not_blockquotes() {
    let lines = render_markdown("| A | B |\n| - | - |\n| 1 | 2 |");
    let targets = extract_copy_targets_from_rendered_lines(&lines);

    assert!(
        targets.iter().all(|t| t.kind != CopyTargetKind::Blockquote),
        "table separators must not be detected as blockquotes: {targets:?}"
    );
}

#[test]
fn test_progress_bar() {
    let bar = progress_bar(0.5, 10);
    assert_eq!(bar.chars().count(), 10);
}

#[test]
fn test_link_strike_and_image_render() {
    let md = "This is ~~old~~ and [docs](https://example.com).\n\n![chart](https://img.example/chart.png)";
    let lines = render_markdown(md);
    let rendered = lines_to_string(&lines);
    assert!(rendered.contains("old"));
    assert!(rendered.contains("docs"));
    assert!(!rendered.contains("https://example.com"));
    assert!(rendered.contains("[image: chart] (https://img.example/chart.png)"));
}

#[test]
fn native_search_source_links_render_in_full_and_lazy_paths() {
    let markdown =
        "许可 🦀. [macOS license](<https://www.apple.com/legal/sla/docs/macOSTahoe.pdf>)";
    let expected = "许可 🦀. macOS license";
    for lines in [
        render_markdown_with_width(markdown, Some(120)),
        render_markdown_lazy(markdown, Some(120), 0..100),
    ] {
        let text = lines_to_string(&lines);
        assert_eq!(text.trim(), expected);
        assert!(!text.contains('\u{e200}'));
        assert!(!text.contains("turn0search"));
    }
}

#[test]
fn test_ordered_and_task_list_render() {
    let md = "1. first\n2. second\n\n- [x] done\n- [ ] todo";
    let lines = render_markdown(md);
    let rendered = lines_to_string(&lines);
    assert!(rendered.contains("1. first"));
    assert!(rendered.contains("2. second"));
    assert!(rendered.contains("[x] done"));
    assert!(rendered.contains("[ ] todo"));
}

#[test]
fn test_blockquote_footnote_and_definition_list_render() {
    let md = "> quote line\n\nRef[^a]\n\n[^a]: footnote body\n\nTerm\n  : definition text";
    let lines = render_markdown(md);
    let rendered = lines_to_string(&lines);
    assert!(rendered.contains("│ quote line"));
    assert!(rendered.contains("[^a]"));
    assert!(rendered.contains("[^a]: footnote body"));
    assert!(rendered.contains("Term"));
    assert!(rendered.contains("definition text"));
}
