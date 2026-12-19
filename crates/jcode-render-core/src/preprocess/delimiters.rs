// Purpose: Convert balanced LaTeX markers and supported standalone environments to dollar syntax.
// Invariants: Respect escapes, code spans, literal fences, existing math and bracketed prose when scanning for delimiters.
// Outbound module/file tree:
// crates/jcode-render-core/src/preprocess/delimiters.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-render-core/src/preprocess/delimiters.rs
// └── crates/jcode-render-core/src/preprocess.rs
const DISPLAY_MATH_ENVIRONMENTS: &[&str] = &[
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum MathDelimiter {
    DollarInline,
    DollarDisplay,
    LatexInline,
    LatexDisplay,
}

pub(super) fn normalize_latex_delimiters_and_environments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut inline_ticks = 0usize;
    let mut fence: Option<(char, usize)> = None;
    let mut line_start = true;
    let mut leading_columns = 0usize;
    let mut math_delimiter = None;
    let mut wrapped_environment: Option<(String, usize)> = None;
    let mut literal_environment: Option<(String, usize)> = None;

    while let Some(ch) = text[index..].chars().next() {
        let rest = &text[index..];

        if ch == '\n' {
            out.push(ch);
            index += 1;
            line_start = true;
            leading_columns = 0;
            continue;
        }

        if line_start && matches!(ch, ' ' | '\t') {
            leading_columns += if ch == '\t' { 4 } else { 1 };
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        if inline_ticks == 0
            && math_delimiter.is_none()
            && line_start
            && leading_columns <= 3
            && matches!(ch, '`' | '~')
        {
            let run = rest
                .chars()
                .take_while(|candidate| *candidate == ch)
                .count();
            if run >= 3 {
                let current_line = rest.split_once('\n').map_or(rest, |(line, _)| line);
                let trailing = &current_line[run * ch.len_utf8()..];
                let is_close = fence.is_some_and(|(marker, len)| {
                    marker == ch && run >= len && trailing.trim().is_empty()
                });
                if fence.is_none() || is_close {
                    fence = if is_close { None } else { Some((ch, run)) };
                }
                out.push_str(&rest[..run * ch.len_utf8()]);
                index += run * ch.len_utf8();
                line_start = false;
                continue;
            }
        }
        line_start = false;

        // Four-space and tab-indented Markdown code is literal just like fenced
        // and inline code. Keep the whole logical line byte-for-byte unchanged.
        if leading_columns >= 4 {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        if fence.is_some() {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        if ch == '`' && math_delimiter.is_none() {
            let run = rest
                .chars()
                .take_while(|candidate| *candidate == '`')
                .count();
            if inline_ticks == 0 {
                inline_ticks = run;
            } else if inline_ticks == run {
                inline_ticks = 0;
            }
            out.push_str(&rest[..run]);
            index += run;
            continue;
        }
        if inline_ticks > 0 {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        if let Some((name, depth)) = literal_environment.as_mut() {
            if let Some((begin_name, marker_len)) = environment_marker(rest, "begin")
                && begin_name == name
            {
                *depth += 1;
                out.push_str(&rest[..marker_len]);
                index += marker_len;
                continue;
            }
            if let Some((end_name, marker_len)) = environment_marker(rest, "end")
                && end_name == name
            {
                *depth -= 1;
                out.push_str(&rest[..marker_len]);
                index += marker_len;
                if *depth == 0 {
                    literal_environment = None;
                }
                continue;
            }
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }

        if ch == '$' && !is_escaped_at(text, index) {
            let run = rest
                .chars()
                .take_while(|candidate| *candidate == '$')
                .count()
                .min(2);
            let looks_like_currency = run == 1
                && rest[1..]
                    .chars()
                    .next()
                    .is_some_and(|next| next.is_ascii_digit());
            if !looks_like_currency {
                math_delimiter = match (math_delimiter, run) {
                    (Some(MathDelimiter::DollarInline), 1)
                    | (Some(MathDelimiter::DollarDisplay), 2) => None,
                    (None, 1) => Some(MathDelimiter::DollarInline),
                    (None, 2) => Some(MathDelimiter::DollarDisplay),
                    (current, _) => current,
                };
            }
            out.push_str(&rest[..run]);
            index += run;
            continue;
        }

        if math_delimiter.is_none()
            && rest.starts_with("\\(")
            && !is_escaped_at(text, index)
            && has_unescaped_delimiter(&rest[2..], "\\)")
            && !delimited_content_looks_like_prose(rest, "\\)")
        {
            out.push('$');
            math_delimiter = Some(MathDelimiter::LatexInline);
            index += 2;
            continue;
        }
        if math_delimiter == Some(MathDelimiter::LatexInline)
            && rest.starts_with("\\)")
            && !is_escaped_at(text, index)
        {
            out.push('$');
            math_delimiter = None;
            index += 2;
            continue;
        }
        if math_delimiter.is_none()
            && rest.starts_with("\\[")
            && !is_escaped_at(text, index)
            && has_unescaped_delimiter(&rest[2..], "\\]")
            && !looks_like_escaped_markdown_link(rest)
            && !delimited_content_looks_like_prose(rest, "\\]")
        {
            out.push_str("$$");
            math_delimiter = Some(MathDelimiter::LatexDisplay);
            index += 2;
            continue;
        }
        if math_delimiter == Some(MathDelimiter::LatexDisplay)
            && rest.starts_with("\\]")
            && !is_escaped_at(text, index)
        {
            out.push_str("$$");
            math_delimiter = None;
            index += 2;
            continue;
        }

        if ch == '\\'
            && math_delimiter.is_none()
            && wrapped_environment.is_none()
            && let Some((name, marker_len)) = environment_marker(rest, "begin")
            && DISPLAY_MATH_ENVIRONMENTS.contains(&name)
        {
            if has_matching_environment_end(rest, name) {
                out.push_str("$$\n");
                out.push_str(&rest[..marker_len]);
                wrapped_environment = Some((name.to_string(), 1));
            } else {
                out.push_str(&rest[..marker_len]);
                literal_environment = Some((name.to_string(), 1));
            }
            index += marker_len;
            continue;
        }

        if let Some((name, depth)) = wrapped_environment.as_mut() {
            if let Some((begin_name, marker_len)) = environment_marker(rest, "begin")
                && begin_name == name
            {
                *depth += 1;
                out.push_str(&rest[..marker_len]);
                index += marker_len;
                continue;
            }
            if let Some((end_name, marker_len)) = environment_marker(rest, "end")
                && end_name == name
            {
                *depth -= 1;
                out.push_str(&rest[..marker_len]);
                index += marker_len;
                if *depth == 0 {
                    out.push_str("\n$$");
                    wrapped_environment = None;
                }
                continue;
            }
        }

        out.push(ch);
        index += ch.len_utf8();
    }

    out
}

fn environment_marker<'a>(rest: &'a str, command: &str) -> Option<(&'a str, usize)> {
    let prefix = format!("\\{command}{{");
    let after_prefix = rest.strip_prefix(&prefix)?;
    let close = after_prefix.find('}')?;
    let name = &after_prefix[..close];
    Some((name, prefix.len() + close + 1))
}

fn has_matching_environment_end(source: &str, name: &str) -> bool {
    let begin_marker = format!("\\begin{{{name}}}");
    let end_marker = format!("\\end{{{name}}}");
    let mut search = begin_marker.len();
    let mut depth = 1usize;
    while search < source.len() {
        let next_begin = source[search..]
            .find(&begin_marker)
            .map(|offset| search + offset);
        let next_end = source[search..]
            .find(&end_marker)
            .map(|offset| search + offset);
        match (next_begin, next_end) {
            (_, None) => return false,
            (Some(begin), Some(end)) if begin < end => {
                depth += 1;
                search = begin + begin_marker.len();
            }
            (_, Some(end)) => {
                depth -= 1;
                if depth == 0 {
                    return true;
                }
                search = end + end_marker.len();
            }
        }
    }
    false
}

fn is_escaped_at(text: &str, index: usize) -> bool {
    let preceding = text[..index]
        .chars()
        .rev()
        .take_while(|ch| *ch == '\\')
        .count();
    preceding % 2 == 1
}

fn has_unescaped_delimiter(text: &str, delimiter: &str) -> bool {
    find_unescaped_delimiter(text, delimiter).is_some()
}

fn find_unescaped_delimiter(text: &str, delimiter: &str) -> Option<usize> {
    let mut search_from = 0usize;
    while let Some(offset) = text[search_from..].find(delimiter) {
        let index = search_from + offset;
        if !is_escaped_at(text, index) {
            return Some(index);
        }
        search_from = index + delimiter.len();
    }
    None
}

fn looks_like_escaped_markdown_link(rest: &str) -> bool {
    let Some(close) = find_unescaped_delimiter(&rest[2..], "\\]") else {
        return false;
    };
    rest[2 + close + 2..].starts_with('(')
}

/// Models often escape literal brackets in prose, e.g.
/// `\[Attached image associated with ...\]`. That is Markdown punctuation, not
/// LaTeX. Treat the delimited body as prose when it has no math signal at all
/// and reads like a sequence of words.
fn delimited_content_looks_like_prose(rest: &str, close_delimiter: &str) -> bool {
    let Some(close) = find_unescaped_delimiter(&rest[2..], close_delimiter) else {
        return false;
    };
    let body = &rest[2..2 + close];
    if body.chars().any(|ch| {
        matches!(
            ch,
            '\\' | '^' | '_' | '=' | '{' | '}' | '+' | '<' | '>' | '|' | '&'
        )
    }) {
        return false;
    }
    // A single-line body with any run of four or more letters and no LaTeX
    // command or operator is escaped Markdown brackets around words, e.g. a
    // TOML table header like `\[workspace\]`, or a placeholder like
    // `\[pasted N lines\]`. Real math would typeset that as an italic product
    // of variables. Multiline `\[ ... \]` blocks stay math.
    if !body.contains('\n')
        && body
            .split(|ch: char| !ch.is_alphabetic())
            .any(|run| run.chars().count() >= 4)
    {
        return true;
    }
    // Short prose lists like `\[old, new\]` have no four-letter word.
    // Preserve them without changing mathematical tuples like `\[x, y\]`.
    if !body.contains('\n')
        && body.contains(',')
        && body
            .split(',')
            .filter(|entry| {
                let entry = entry.trim();
                entry.chars().count() >= 3 && entry.chars().all(char::is_alphabetic)
            })
            .count()
            >= 2
    {
        return true;
    }
    body.split_whitespace()
        .filter(|word| word.chars().filter(|ch| ch.is_alphabetic()).count() >= 2)
        .count()
        >= 3
}
