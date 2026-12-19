// Purpose: Protect currency amounts and orchestrate math normalization before Markdown tokenization.
// Invariants: Preserve literal code and escaped dollars and promote standalone delimiters before stabilizing display bodies.
// Outbound module/file tree:
// crates/jcode-render-core/src/preprocess.rs
// ├── crates/jcode-render-core/src/preprocess/delimiters.rs
// └── crates/jcode-render-core/src/preprocess/display.rs
// Inbound consuming file tree:
// crates/jcode-render-core/src/preprocess.rs
// ├── crates/jcode-render-core/src/lib.rs
// ├── crates/jcode-render-core/src/markdown.rs
// ├── crates/jcode-render-core/tests/latex_robustness/markdown.rs
// ├── crates/jcode-render-core/tests/latex_streaming_regressions.rs
// └── crates/jcode-tui-markdown/src/markdown_render_full.rs
//! Input preprocessing applied before markdown parsing.
//!
//! pulldown-cmark's math extension is aggressive: any `$`-delimited run can be
//! treated as inline math, so plain currency like `$5` or `$5x$` gets parsed as
//! math. The TUI renderer guards against this by escaping `$`-then-digit into
//! `\$` before parsing. We mirror that behavior here so the shared core matches
//! the authoritative renderer.

mod delimiters;
mod display;

use delimiters::normalize_latex_delimiters_and_environments;
use display::{normalize_math_fences, promote_standalone_inline_math, stabilize_display_math};

/// Normalize common LaTeX math containers into pulldown-cmark's `$` / `$$`
/// syntax before markdown parsing.
///
/// This recognizes `\(...\)`, `\[...\]`, standalone display-math
/// environments, and fenced `math`/`latex`/`tex`/`katex` blocks. Generic code
/// spans and code fences are intentionally left byte-for-byte unchanged.
pub fn normalize_latex_math(text: &str) -> String {
    // Every pass below rewrites only around `$`, a backslash command or a
    // fenced math block. Plain prose (most streamed text) has none, and the
    // four passes otherwise copy it four times per render.
    if !text.contains(['$', '\\']) && !text.contains("```") && !text.contains("~~~") {
        return text.to_string();
    }
    let fenced = normalize_math_fences(text);
    let normalized = normalize_latex_delimiters_and_environments(&fenced);
    let promoted = promote_standalone_inline_math(&normalized);
    stabilize_display_math(&promoted)
}

/// Escape dollar signs that look like currency amounts (`$` immediately
/// followed by an ASCII digit) into `\$`, so the math extension does not treat
/// them as inline math. Dollars inside inline code spans and fenced code blocks
/// are left untouched, and already-escaped `\$` is preserved. Display-math
/// `$$` runs are passed through unchanged.
pub fn escape_currency_dollars(text: &str) -> String {
    if !text.contains('$') {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut code_fence: Option<(char, usize)> = None;
    let mut inline_code_len: usize = 0;
    let mut at_line_start = true;
    let mut leading_spaces = 0;

    let count_marker = |chars: &[char], start: usize, marker: char| {
        let mut j = start;
        while j < chars.len() && chars[j] == marker {
            j += 1;
        }
        j - start
    };

    let is_escaped = |chars: &[char], pos: usize| {
        let mut backslashes = 0usize;
        let mut j = pos;
        while j > 0 {
            if chars[j - 1] != '\\' {
                break;
            }
            backslashes += 1;
            j -= 1;
        }
        backslashes % 2 == 1
    };

    while i < len {
        let c = chars[i];

        if c == '\n' {
            at_line_start = true;
            leading_spaces = 0;
            out.push('\n');
            i += 1;
            continue;
        }

        if at_line_start && (c == ' ' || c == '\t') {
            leading_spaces += if c == '\t' { 4 } else { 1 };
            out.push(c);
            i += 1;
            continue;
        }

        let marker_run = if matches!(c, '`' | '~') {
            count_marker(&chars, i, c)
        } else {
            0
        };
        let maybe_fence = inline_code_len == 0 && marker_run >= 3;
        if maybe_fence && at_line_start && leading_spaces <= 3 {
            let run = marker_run;
            let line_end = chars[i + run..]
                .iter()
                .position(|ch| *ch == '\n')
                .map(|offset| i + run + offset)
                .unwrap_or(len);
            let trailing_is_blank = chars[i + run..line_end].iter().all(|ch| ch.is_whitespace());
            let is_close = code_fence.is_some_and(|(marker, minimum)| {
                marker == c && run >= minimum && trailing_is_blank
            });
            if code_fence.is_none() || is_close {
                code_fence = if is_close { None } else { Some((c, run)) };
            }
            for _ in 0..run {
                out.push(c);
            }
            i += run;
            at_line_start = false;
            leading_spaces = 0;
            continue;
        }

        if code_fence.is_some() {
            out.push(c);
            i += 1;
            at_line_start = false;
            leading_spaces = 0;
            continue;
        }

        if c == '`' {
            let run = count_marker(&chars, i, '`');
            if inline_code_len > 0 {
                if run == inline_code_len {
                    inline_code_len = 0;
                }
                for _ in 0..run {
                    out.push('`');
                }
                i += run;
                at_line_start = false;
                leading_spaces = 0;
                continue;
            }

            inline_code_len = run;
            for _ in 0..run {
                out.push('`');
            }
            i += run;
            at_line_start = false;
            leading_spaces = 0;
            continue;
        }

        if at_line_start {
            at_line_start = false;
        }

        if c == ' ' || c == '\t' {
            out.push(c);
            i += 1;
            continue;
        }

        if inline_code_len > 0 {
            out.push(c);
            i += 1;
            continue;
        }

        if c == '$' && i + 1 < len && chars[i + 1] == '$' {
            out.push_str("$$");
            i += 2;
            continue;
        }

        if c == '$' && i + 1 < len && chars[i + 1].is_ascii_digit() {
            if is_escaped(&chars, i) {
                out.push('$');
            } else {
                out.push_str("\\$");
            }
            i += 1;
            continue;
        }

        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{escape_currency_dollars, normalize_latex_math};

    #[test]
    fn escapes_currency() {
        assert_eq!(escape_currency_dollars("$5"), "\\$5");
        assert_eq!(escape_currency_dollars("$5x$"), "\\$5x$");
    }

    #[test]
    fn text_without_math_markers_is_returned_unchanged() {
        for text in [
            "",
            "Plain prose.\n\n- a list\n- of `code` items\n\n> quote\r\n\ttabbed\n",
            "trailing spaces  \nand a ~~strike~~ plus `` two ticks ``\n\n",
        ] {
            assert_eq!(normalize_latex_math(text), text);
            assert_eq!(escape_currency_dollars(text), text);
        }
    }

    #[test]
    fn leaves_real_math() {
        assert_eq!(escape_currency_dollars("$a+b$"), "$a+b$");
    }

    #[test]
    fn passes_through_display_math() {
        assert_eq!(escape_currency_dollars("$$x=5$$"), "$$x=5$$");
    }

    #[test]
    fn skips_inline_code() {
        assert_eq!(escape_currency_dollars("`$5`"), "`$5`");
    }

    #[test]
    fn skips_fenced_code() {
        let input = "```\n$5\n```";
        assert_eq!(escape_currency_dollars(input), input);
        let tilde = "~~~text\n$5\n~~~";
        assert_eq!(escape_currency_dollars(tilde), tilde);
        let longer = "````text\n``` is content and $5\n````";
        assert_eq!(escape_currency_dollars(longer), longer);
    }

    #[test]
    fn preserves_already_escaped() {
        assert_eq!(escape_currency_dollars("\\$5"), "\\$5");
    }

    #[test]
    fn normalizes_parenthesized_and_bracketed_math() {
        assert_eq!(
            normalize_latex_math(r"Inline \(x^2 + \alpha\) done."),
            r"Inline $x^2 + \alpha$ done."
        );
        assert_eq!(
            normalize_latex_math("\\[\n\\frac{x+1}{y}\n\\]"),
            "$$\n\\frac{x+1}{y}\n$$"
        );
    }

    #[test]
    fn normalizes_standalone_display_environments() {
        let input = "before\n\\begin{align*}\nx &= 1 \\\\\ny &= 2\n\\end{align*}\nafter";
        let normalized = normalize_latex_math(input);
        assert!(normalized.contains("$$\n\\begin{align*}"), "{normalized}");
        assert!(normalized.contains("\\end{align*}\n$$"), "{normalized}");

        let nested = r"\begin{matrix}\begin{matrix}a\end{matrix}\end{matrix}";
        assert_eq!(normalize_latex_math(nested), format!("$$\n{nested}\n$$"));

        let unmatched = r"\begin{matrix}\begin{matrix}a\end{matrix}";
        assert_eq!(normalize_latex_math(unmatched), unmatched);
    }

    #[test]
    fn normalizes_explicit_math_fences() {
        assert_eq!(
            normalize_latex_math("```math\n\\frac{a}{b}\n```"),
            "$$\n\\frac{a}{b}\n$$"
        );
        assert_eq!(
            normalize_latex_math("~~~latex\n\\[\nx^2\n\\]\n~~~"),
            "$$\nx^2\n$$"
        );
    }

    #[test]
    fn preserves_literal_code_and_malformed_delimiters() {
        let inline = r"Use `\(x^2\)` literally";
        let fenced = "```rust\nlet latex = r\"\\[x\\]\";\n```";
        let plain_fenced = "```\nlet x = 1;\n```";
        let escaped_link = r"a \[link\](https://example.com) reference";
        let malformed = r"unfinished \[x^2";
        assert_eq!(normalize_latex_math(inline), inline);
        assert_eq!(normalize_latex_math(fenced), fenced);
        assert_eq!(normalize_latex_math(plain_fenced), plain_fenced);
        assert_eq!(normalize_latex_math(escaped_link), escaped_link);
        assert_eq!(normalize_latex_math(malformed), malformed);
    }

    #[test]
    fn currency_does_not_hide_later_latex_math() {
        assert_eq!(
            normalize_latex_math(r"Costs $35. Then \[x^2\]."),
            r"Costs $35. Then $$x^2$$."
        );
    }

    #[test]
    fn escaped_bracketed_prose_is_not_math() {
        let bracketed = r#"fold in the adjacent "\[Attached image associated...\]" label text"#;
        assert_eq!(normalize_latex_math(bracketed), bracketed);
        let parenthesized = r"see \(the optional part\) here";
        assert_eq!(normalize_latex_math(parenthesized), parenthesized);
        assert_eq!(normalize_latex_math(r"\[a b\]"), r"$$a b$$");
        assert_eq!(
            normalize_latex_math(r"\[\text{area} = \pi r^2\]"),
            r"$$\text{area} = \pi r^2$$"
        );
        assert_eq!(normalize_latex_math(r"\(x\)"), r"$x$");
    }

    #[test]
    fn escaped_single_word_brackets_are_not_math() {
        for input in [
            r"the nested directory's own \[workspace\] declaration",
            r"even though I added \[workspace\] to make this a root",
            r"set \[package.metadata\] keys",
            r"see \(optional\) here",
            r"collapsed into a placeholder like \[pasted N lines\] by jcode",
            r"\[image 1\]",
        ] {
            assert_eq!(normalize_latex_math(input), input);
        }
        assert_eq!(normalize_latex_math(r"\[xy\]"), r"$$xy$$");
        assert_eq!(normalize_latex_math(r"\[x+y\]"), r"$$x+y$$");
        assert_eq!(normalize_latex_math(r"\[\alpha\]"), r"$$\alpha$$");
    }
}
