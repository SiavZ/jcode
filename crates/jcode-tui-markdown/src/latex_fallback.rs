// Purpose: Render inline and framed math as raw source, Unicode or deferred image placeholders.
// Invariants: Keep source mappings for Unicode math and show the missing-toolchain hint at most once per pass.
// Outbound module/file tree:
// crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-render-core/src/math.rs
// ├── crates/jcode-tui-markdown/src/latex_dispatch.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image.rs
// ├── crates/jcode-tui-markdown/src/markdown_math_copy.rs
// ├── crates/jcode-tui-markdown/src/markdown_mermaid_fallback.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-markdown/src/latex_fallback.rs
// ├── crates/jcode-tui-markdown/src/lib.rs
// ├── crates/jcode-tui-markdown/src/markdown_latex_image_tests.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/latex_streaming.rs
// ├── crates/jcode-tui-markdown/src/markdown_tests/cases/rendering.rs
// └── crates/jcode-tui-markdown/src/render_state/inline.rs
use super::*;

fn latex_install_hint_line() -> Line<'static> {
    Line::from(vec![
        Span::styled("  ⓘ ", Style::default().fg(rgb(100, 100, 100))),
        Span::styled(
            LATEX_INSTALL_HINT_TEXT,
            Style::default()
                .fg(rgb(140, 170, 200))
                .add_modifier(Modifier::DIM | Modifier::ITALIC),
        ),
    ])
}

/// Push the install hint after a Unicode fallback when the TeX toolchain is
/// missing, at most once per render pass.
pub(super) fn push_latex_install_hint_if_needed(lines: &mut Vec<Line<'static>>, shown: &mut bool) {
    if !*shown && mermaid::image_protocol_available() && crate::latex_toolchain::toolchain_missing()
    {
        lines.push(latex_install_hint_line());
        *shown = true;
    }
}

pub(super) fn latex_image_lines(
    math: &str,
    display: bool,
    max_width: Option<usize>,
) -> Option<Vec<Line<'static>>> {
    if math.trim().is_empty() {
        return None;
    }
    if let Some(lines) = latex_image::render_handterm_native_latex(math, display, max_width) {
        return Some(lines);
    }
    match latex_image::render_latex_image(math, display, max_width) {
        latex_image::LatexImageOutcome::Ready(lines) => Some(lines),
        latex_image::LatexImageOutcome::Pending => Some(vec![mermaid_sidebar_placeholder(
            MATH_PENDING_PLACEHOLDER_TEXT,
        )]),
        latex_image::LatexImageOutcome::Failed(error) => {
            latex_image::report_error(&error);
            None
        }
    }
}

pub(super) fn math_inline_span(math: &str) -> Span<'static> {
    let rendered = jcode_render_core::render_inline_latex(math);
    math_copy::register_inline_math(&rendered, math);
    Span::styled(rendered, Style::default().fg(math_inline_fg()))
}

pub(super) fn raw_math_inline_span(math: &str) -> Span<'static> {
    Span::styled(format!("${math}$"), Style::default().fg(math_inline_fg()))
}

pub(super) fn math_display_lines(math: &str) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let dim = Style::default().fg(md_dim_color());
    out.push(Line::from(Span::styled("┌─ math ", dim)).left_aligned());
    let rendered = jcode_render_core::render_display_latex(math);
    math_copy::register_display_math(&rendered, math);
    for line in rendered {
        out.push(
            Line::from(vec![
                Span::styled("│ ", dim),
                Span::styled(line, Style::default().fg(math_fg())),
            ])
            .left_aligned(),
        );
    }
    out.push(Line::from(Span::styled("└─", dim)).left_aligned());
    out
}

pub(super) fn raw_math_display_lines(math: &str) -> Vec<Line<'static>> {
    let dim = Style::default().fg(md_dim_color());
    let mut out = vec![Line::from(Span::styled("┌─ math (raw) ", dim)).left_aligned()];
    out.push(Line::from(vec![
        Span::styled("│ ", dim),
        Span::styled("$$", Style::default().fg(math_fg())),
    ]));
    out.extend(math.lines().map(|line| {
        Line::from(vec![
            Span::styled("│ ", dim),
            Span::styled(line.to_string(), Style::default().fg(math_fg())),
        ])
        .left_aligned()
    }));
    out.push(Line::from(vec![
        Span::styled("│ ", dim),
        Span::styled("$$", Style::default().fg(math_fg())),
    ]));
    out.push(Line::from(Span::styled("└─", dim)).left_aligned());
    out
}
