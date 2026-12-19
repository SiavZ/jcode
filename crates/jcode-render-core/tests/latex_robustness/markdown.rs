// Purpose: Verify fence spellings, environment nesting, delimiter escapes and math roles inside Markdown containers.
// Invariants: Keep code literal, reject unbalanced transformations and retain math source and surrounding prose.
// Outbound module/file tree:
// crates/jcode-render-core/tests/latex_robustness/markdown.rs
// ├── crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-render-core/src/markdown.rs
// ├── crates/jcode-render-core/src/model.rs
// └── crates/jcode-render-core/src/preprocess.rs
use jcode_render_core::{BlockKind, StyleRole, normalize_latex_math, parse_markdown};

#[test]
fn normalizes_every_supported_math_fence_spelling() {
    for info in [
        "math",
        "MATH",
        "latex",
        "LaTeX",
        "tex",
        "TEX",
        "katex",
        "KaTeX",
        "{.math}",
        "{latex}",
        "math title=demo",
    ] {
        let source = format!("```{info}\n\\alpha_2\n```");
        assert_eq!(normalize_latex_math(&source), "$$\n\\alpha_2\n$$", "{info}");
    }
    assert_eq!(
        normalize_latex_math("  ~~~~latex\n\\[x^2\\]\n  ~~~~~"),
        "  $$\nx^2\n  $$"
    );
}

#[test]
fn normalization_protects_all_literal_code_forms() {
    let cases = [
        r"`\(x\)`",
        r"``code ` and \[x\]``",
        "```rust\n\\(x\\)\n```",
        "~~~text\n\\begin{matrix}x\\end{matrix}\n~~~",
        "    \\[indented code\\]",
        "\t\\(tab-indented code\\)",
    ];
    for source in cases {
        assert_eq!(normalize_latex_math(source), source, "{source:?}");
    }
}

#[test]
fn fence_like_content_does_not_end_a_generic_code_fence() {
    for source in [
        "```text\n```not a closing fence\n\\(literal\\)\n```",
        "~~~~text\n~~~~still content\n\\[literal\\]\n~~~~",
        "````rust\n``` shorter fence\n\\begin{matrix}x\\end{matrix}\n````",
    ] {
        assert_eq!(normalize_latex_math(source), source, "{source:?}");
    }

    assert_eq!(
        normalize_latex_math("```text\n\\(literal\\)\n```\n\n\\(x^2 + y\\)"),
        "```text\n\\(literal\\)\n```\n\n$x^2 + y$"
    );
}

#[test]
fn normalizes_delimiters_only_when_balanced_and_unescaped() {
    let cases = [
        (r"before \(x^2\) after", r"before $x^2$ after"),
        (r"before \[x^2\] after", r"before $$x^2$$ after"),
        (r"\\(literal\\)", r"\\(literal\\)"),
        (r"\(missing", r"\(missing"),
        (r"missing\)", r"missing\)"),
        (r"\[label\](url)", r"\[label\](url)"),
        (r"$x + \(y\)$", r"$x + \(y\)$"),
        (r"$$x + \[y\]$$", r"$$x + \[y\]$$"),
    ];
    for (source, expected) in cases {
        assert_eq!(normalize_latex_math(source), expected, "{source}");
    }
}

#[test]
fn normalizes_all_standalone_display_environments() {
    let environments = [
        "equation",
        "equation*",
        "displaymath",
        "align",
        "align*",
        "aligned",
        "aligned*",
        "gather",
        "gather*",
        "gathered",
        "multline",
        "multline*",
        "split",
        "eqnarray",
        "eqnarray*",
        "matrix",
        "smallmatrix",
        "array",
        "pmatrix",
        "bmatrix",
        "Bmatrix",
        "vmatrix",
        "Vmatrix",
        "cases",
        "cases*",
    ];
    for environment in environments {
        let source = format!(r"prefix \begin{{{environment}}}x\end{{{environment}}} suffix");
        let normalized = normalize_latex_math(&source);
        assert!(normalized.contains("$$\n"), "{environment}: {normalized:?}");
        assert!(normalized.contains("\n$$"), "{environment}: {normalized:?}");
        assert!(normalized.contains(&format!(r"\begin{{{environment}}}x\end{{{environment}}}")));
    }
}

#[test]
fn environment_normalization_handles_nesting_and_mismatches() {
    let nested = r"\begin{align}a\begin{align}b\end{align}c\end{align}";
    let normalized = normalize_latex_math(nested);
    assert_eq!(normalized.matches("$$").count(), 2, "{normalized}");
    assert!(normalized.contains(nested));

    for source in [
        r"\begin{align}x",
        r"\begin{align}x\end{equation}",
        r"\begin{unknown}x\end{unknown}",
    ] {
        assert_eq!(normalize_latex_math(source), source, "{source}");
    }
}

#[test]
fn markdown_pipeline_preserves_structure_and_math_roles() {
    let markdown = concat!(
        "Price: $35.00 and inline \\(x_2 + \\alpha\\).\n\n",
        "\\[\\frac{x+1}{y}\\]\n\n",
        "```rust\nlet literal = r\"\\(x\\)\";\n```\n"
    );
    let doc = parse_markdown(markdown);
    assert!(
        doc.blocks
            .iter()
            .any(|block| block.kind == BlockKind::Paragraph)
    );
    let display = doc
        .blocks
        .iter()
        .find(|block| block.kind == BlockKind::MathDisplay)
        .expect("display math block");
    assert!(
        display
            .lines
            .iter()
            .all(|line| line.spans.iter().all(|span| span.role == StyleRole::Math))
    );
    assert!(
        display
            .lines
            .iter()
            .any(|line| line.plain_text().contains('─'))
    );

    let all_text = doc
        .blocks
        .iter()
        .flat_map(|block| &block.lines)
        .map(|line| line.plain_text())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_text.contains("$35.00"), "{all_text}");
    assert!(all_text.contains("x₂ + α"), "{all_text}");
    assert!(all_text.contains(r"\(x\)"), "{all_text}");
}

#[test]
fn markdown_container_matrix_has_backend_neutral_parity() {
    let containers = [
        r"Inline \(\alpha_2 + x^2\).",
        r"\[\frac{x+1}{y}\]",
        "```math\n\\frac{x+1}{y}\n```",
        "~~~latex\n\\begin{bmatrix}a & b \\\\ c & d\\end{bmatrix}\n~~~",
        r"\begin{align*}x &= 1 \\ y &= 2\end{align*}",
    ];
    for markdown in containers {
        let first = parse_markdown(markdown);
        let second = parse_markdown(markdown);
        assert_eq!(first, second, "{markdown}");
        assert!(
            first
                .blocks
                .iter()
                .flat_map(|block| &block.lines)
                .flat_map(|line| &line.spans)
                .any(|span| span.role == StyleRole::Math),
            "{markdown}: {first:?}"
        );
    }
}
