// Purpose: Check cell wrapping, CJK alignment, math containers and diagram fallback behavior.
// Invariants: Enforce cell widths and retain readable Mermaid source without native graphics.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/markdown_tests/cases/tables_and_diagrams.rs
// ├── crates/jcode-tui-markdown/src/markdown_context.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_full.rs
// ├── crates/jcode-tui-markdown/src/markdown_render_lazy.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/mod.rs
// ├── crates/jcode-tui-markdown/src/markdown_types.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// └── external: unicode-width [test]
use super::*;

#[test]
fn test_table_render_basic() {
    let md = "| A | B |\n| - | - |\n| 1 | 2 |";
    let lines = render_markdown(md);
    let rendered: Vec<String> = lines.iter().map(line_to_string).collect();

    assert!(
        rendered
            .iter()
            .any(|l| l.contains('│') && l.contains('A') && l.contains('B'))
    );
    assert!(rendered.iter().any(|l| l.contains('─') && l.contains('┼')));
}

#[test]
fn test_table_columns_follow_the_declared_alignment() {
    // The delimiter row is the author saying how to read each column, and it is
    // the one piece of table structure that cannot be recovered from the cells.
    let md = "| left | right |\n|:--|--:|\n| a | 1 |\n| bbbb | 1000 |";
    let rendered: Vec<String> = render_markdown(md).iter().map(line_to_string).collect();
    let short = rendered
        .iter()
        .find(|line| line.contains(" a ") || line.starts_with('a'))
        .expect("no short row");
    let (left, right) = short.split_once('│').expect("no column separator");
    assert!(
        left.trim_end().ends_with('a'),
        "left-aligned cell was padded on the right side of its text: {short:?}"
    );
    assert!(
        right.trim_end().ends_with('1') && right.starts_with(' '),
        "right-aligned cell was not padded on the left: {short:?}"
    );
}

#[test]
fn test_lazy_renderer_also_follows_table_alignment() {
    // The lazy renderer is what a long streamed reply goes through, so it has
    // its own copy of the table path and can drift from the full one.
    let md = "| left | right |\n|:--|--:|\n| a | 1 |\n| bbbb | 1000 |";
    let rendered: Vec<String> = crate::render_markdown_lazy(md, None, 0..100)
        .iter()
        .map(line_to_string)
        .collect();
    let short = rendered
        .iter()
        .find(|line| line.contains('a') && line.contains('1') && !line.contains('┼'))
        .expect("no short row");
    let (_, right) = short.split_once('│').expect("no column separator");
    assert!(
        right.trim_end().ends_with('1') && right.starts_with(' '),
        "lazy renderer ignored the right alignment: {short:?}"
    );
}

#[test]
fn test_table_width_wraps_without_truncation() {
    let md = "| Column | Value |\n| - | - |\n| very_long_cell_value | 1234567890 |";
    let lines = render_markdown_with_width(md, Some(20));
    let rendered: Vec<String> = lines.iter().map(line_to_string).collect();

    assert!(!rendered.iter().any(|l| l.contains('…')), "{rendered:?}");
    assert!(
        rendered.iter().any(|l| l.contains("very_long")),
        "{rendered:?}"
    );
    assert!(
        rendered.iter().any(|l| l.contains("_cell_val")),
        "{rendered:?}"
    );
    assert!(rendered.iter().any(|l| l.contains("ue")), "{rendered:?}");
    let max_len = rendered
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0);
    assert!(max_len <= 20);
}

#[test]
fn test_table_width_wrapping_with_three_columns_stays_within_limit() {
    let md =
        "| # | Principle | Story Ready |\n| - | - | - |\n| 1 | Customer Obsession | unchecked |";
    let lines = render_markdown_with_width(md, Some(24));
    let rendered: Vec<String> = lines.iter().map(line_to_string).collect();

    assert!(
        rendered.iter().any(|line| line.contains("─┼─")),
        "expected table separator line: {:?}",
        rendered
    );

    let max_width = rendered.iter().map(|line| line.width()).max().unwrap_or(0);
    assert!(
        max_width <= 24,
        "expected all rendered table lines to fit width 24, got {} in {:?}",
        max_width,
        rendered
    );
}

#[test]
fn test_math_in_table_stays_within_constrained_width() {
    let md = "| Formula | Result |\n| - | - |\n| $\\frac{x+1}{y}$ | $\\alpha_2 + x^2$ |";
    let rendered: Vec<String> = render_markdown_with_width(md, Some(24))
        .iter()
        .map(line_to_string)
        .collect();

    assert!(
        rendered.iter().any(|line| line.contains("x+1")),
        "{rendered:?}"
    );
    assert!(
        rendered.iter().any(|line| line.contains("α₂")),
        "{rendered:?}"
    );
    assert!(
        rendered.iter().map(|line| line.width()).max().unwrap_or(0) <= 24,
        "table math exceeded width: {rendered:?}"
    );
}

#[test]
fn test_math_in_list_and_blockquote_wraps_without_losing_gutter() {
    let md = "- Compute $\\frac{x+1}{y}$ for the long explanatory value\n\n> Result is $\\alpha_2 + x^2$ with a quoted explanation";
    let rendered: Vec<String> = render_markdown_with_width(md, Some(24))
        .iter()
        .map(line_to_string)
        .filter(|line| !line.is_empty())
        .collect();

    assert!(
        rendered.iter().any(|line| line.contains("x+1")),
        "{rendered:?}"
    );
    assert!(
        rendered.iter().any(|line| line.contains("α₂")),
        "{rendered:?}"
    );
    assert!(
        rendered.iter().any(|line| line.starts_with("│ ")),
        "blockquote gutter was not preserved: {rendered:?}"
    );
    assert!(
        rendered.iter().map(|line| line.width()).max().unwrap_or(0) <= 48,
        "structured math grew unexpectedly wide: {rendered:?}"
    );
}

#[test]
fn test_table_width_wrap_keeps_apostrophe_words_intact_when_possible() {
    let md = "| Movie | Notes |\n| - | - |\n| Test | Anderson's thriller shouldn't truncate |";
    let lines = render_markdown_with_width(md, Some(32));
    let rendered: Vec<String> = lines.iter().map(line_to_string).collect();

    assert!(!rendered.iter().any(|l| l.contains('…')), "{rendered:?}");
    assert!(
        rendered.iter().any(|l| l.contains("Anderson’s")),
        "expected apostrophe word to remain intact when it fits: {rendered:?}"
    );

    let max_width = rendered.iter().map(|line| line.width()).max().unwrap_or(0);
    assert!(max_width <= 32, "{max_width}: {rendered:?}");
}

#[test]
fn test_table_cjk_alignment() {
    let md = "| Issue | You wrote |\n| - | - |\n| 政策 pronunciation | zhēn cí |";
    let lines = render_markdown(md);
    let rendered: Vec<String> = lines.iter().map(line_to_string).collect();

    let non_empty: Vec<&String> = rendered.iter().filter(|l| !l.is_empty()).collect();
    assert!(
        non_empty.len() >= 3,
        "Expected at least 3 non-empty lines, got {}: {:?}",
        non_empty.len(),
        non_empty
    );

    let header = non_empty[0];
    let separator = non_empty[1];
    let data_row = non_empty[2];

    let header_width = UnicodeWidthStr::width(header.as_str());
    let sep_width = UnicodeWidthStr::width(separator.as_str());
    let data_width = UnicodeWidthStr::width(data_row.as_str());

    assert_eq!(
        header_width, sep_width,
        "Header and separator should have same display width: header='{}' ({}) sep='{}' ({})",
        header, header_width, separator, sep_width
    );
    assert_eq!(
        header_width, data_width,
        "Header and data row should have same display width: header='{}' ({}) data='{}' ({})",
        header, header_width, data_row, data_width
    );
}

#[test]
fn test_mermaid_block_detection() {
    // Without a native image protocol, Mermaid fences stay useful as readable
    // source code instead of becoming a half-block image or a text stub.
    let md = "```mermaid\nflowchart LR\n    A --> B\n```";
    let lines = with_mermaid_rendering_override(Some(true), || {
        mermaid::with_image_protocol_override(Some(false), || render_markdown(md))
    });
    let text: String = lines
        .iter()
        .flat_map(|l| l.spans.iter().map(|s| s.content.as_ref()))
        .collect();

    assert!(
        text.contains("mermaid"),
        "Expected code block header: {text}"
    );
    assert!(
        text.contains("flowchart LR"),
        "Expected raw Mermaid source: {text}"
    );
    assert!(
        lines.iter().all(|line| {
            mermaid::parse_image_placeholder(line).is_none()
                && mermaid::parse_inline_image_placeholder(line).is_none()
        }),
        "Unsupported terminals must not receive a Mermaid image placeholder: {text}"
    );
}

#[cfg(feature = "mermaid-renderer")]
#[test]
fn lazy_mermaid_without_native_protocol_also_renders_source() {
    let md = "```mermaid\nflowchart TD\n    Start --> Finish\n```";
    let lines = with_mermaid_rendering_override(Some(true), || {
        mermaid::with_image_protocol_override(Some(false), || {
            render_markdown_lazy(md, Some(80), 0..usize::MAX)
        })
    });
    let text = lines_to_string(&lines);

    assert!(text.contains("┌─ mermaid"), "missing source header: {text}");
    assert!(text.contains("Start --> Finish"), "missing source: {text}");
    assert!(lines.iter().all(|line| {
        mermaid::parse_image_placeholder(line).is_none()
            && mermaid::parse_inline_image_placeholder(line).is_none()
    }));
}

#[test]
fn streaming_mermaid_without_native_protocol_keeps_source_visible() {
    let md = "```mermaid\nflowchart TD\n    Stream --> Source\n```";
    let lines = with_mermaid_rendering_override(Some(true), || {
        mermaid::with_image_protocol_override(Some(false), || {
            with_streaming_render_context(|| render_markdown_with_width(md, Some(80)))
        })
    });
    let text = lines_to_string(&lines);

    assert!(text.contains("┌─ mermaid"), "missing source header: {text}");
    assert!(text.contains("Stream --> Source"), "missing source: {text}");
    assert!(!text.contains("rendering mermaid diagram"), "{text}");
    assert!(lines.iter().all(|line| {
        mermaid::parse_image_placeholder(line).is_none()
            && mermaid::parse_inline_image_placeholder(line).is_none()
    }));
}

#[cfg(feature = "mermaid-renderer")]
#[test]
fn mermaid_gate_accepts_native_protocol_and_rejects_halfblock_fallback() {
    with_mermaid_rendering_override(Some(true), || {
        mermaid::with_image_protocol_override(Some(false), || {
            assert!(!should_render_mermaid_block(Some("mermaid")));
        });
        mermaid::with_image_protocol_override(Some(true), || {
            assert!(should_render_mermaid_block(Some("mermaid")));
        });
    });
}

#[test]
fn test_mixed_code_and_mermaid() {
    // Mixed content should render both correctly
    let md = "```rust\nfn main() {}\n```\n\n```mermaid\nflowchart TD\n    A\n```\n\n```python\nprint('hi')\n```";
    let lines = render_markdown(md);

    // Should have output for all blocks
    assert!(
        lines.len() >= 3,
        "Expected multiple lines for mixed content"
    );
}

#[cfg(feature = "mermaid-renderer")]
#[test]
fn test_mermaid_renders_inline_even_in_pinned_diagram_mode() {
    // Regression: pinned/margin diagram modes must not replace the inline
    // diagram with a "see sidebar" text stub. The transcript always renders
    // the diagram (or its placeholder) inline; pinned mode only *adds* the
    // dedicated pane.
    let md = "```mermaid\nflowchart LR\n    A --> B\n```";
    set_diagram_mode_override(Some(DiagramDisplayMode::Pinned));
    let lines = render_markdown(md);
    set_diagram_mode_override(None);
    let text = lines_to_string(&lines);

    assert!(
        !text.contains("sidebar"),
        "Pinned mode must not emit a sidebar-only stub in the transcript: {text}"
    );
}

#[test]
fn test_inline_math_render() {
    let lines = render_markdown(r"Area is $\pi a^2$.");
    let rendered = lines_to_string(&lines);
    // 0716055ae deliberately preserves the separator after word commands, so
    // `\pi a^2` reads as `π a²` rather than `πa²`.
    assert!(rendered.contains("π a²"), "{rendered}");
    assert!(!rendered.contains(r"\pi"), "{rendered}");
}

#[test]
fn test_display_math_render() {
    let lines = render_markdown("$$\nE = mc^2\n$$");
    let rendered = lines_to_string(&lines);
    assert!(rendered.contains("┌─ math"));
    assert!(rendered.contains("E = mc²"), "{rendered}");
    assert!(rendered.contains("└─"));
}

#[test]
fn test_display_math_renders_fraction_and_matrix_layouts() {
    let fraction = lines_to_string(&render_markdown(r"$$\frac{x+1}{y}$$"));
    assert!(fraction.contains("x+1"), "{fraction}");
    assert!(fraction.contains("─────"), "{fraction}");
    assert!(fraction.contains(" y "), "{fraction}");

    let matrix = lines_to_string(&render_markdown(
        r"$$\begin{bmatrix}a & b \\ c & d\end{bmatrix}$$",
    ));
    assert!(matrix.contains("⎡ a  b ⎤"), "{matrix}");
    assert!(matrix.contains("⎣ c  d ⎦"), "{matrix}");
}

#[test]
fn test_unknown_latex_command_remains_visible() {
    let rendered = lines_to_string(&render_markdown(r"Value: $\custom{x}$"));
    assert!(rendered.contains(r"\customx"), "{rendered}");
}

#[test]
fn test_inline_math_renders_inside_table_cells() {
    let rendered = lines_to_string(&render_markdown(
        "| Formula | Value |\n| - | - |\n| `$x$` | $\\alpha_2$ |",
    ));
    assert!(
        rendered.contains("$x$"),
        "code span must remain literal: {rendered}"
    );
    assert!(rendered.contains("α₂"), "math cell must render: {rendered}");
}
