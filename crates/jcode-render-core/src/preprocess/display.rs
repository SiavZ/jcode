// Purpose: Convert explicit math fences and protect multiline equations from Markdown block boundaries.
// Invariants: Preserve quote and list prefixes, literal fences and line breaks while guarding interrupting body lines.
// Outbound module/file tree:
// crates/jcode-render-core/src/preprocess/display.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-render-core/src/preprocess/display.rs
// └── crates/jcode-render-core/src/preprocess.rs
/// A single-dollar or `\(`/`\)` pair placed on lines by itself is visibly a
/// block construct even though its delimiter spelling is inline. pulldown-cmark
/// does not tokenize inline math across physical newlines, so promote this
/// unambiguous line-oriented form to display math. Embedded multiline inline
/// delimiters keep Markdown's ordinary literal fallback behavior.
pub(super) fn promote_standalone_inline_math(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut fence: Option<(char, usize)> = None;

    while index < lines.len() {
        let line = lines[index];
        let logical = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');
        if let Some((marker, len)) = fence {
            out.push_str(line);
            if closing_fence(logical, marker, len) {
                fence = None;
            }
            index += 1;
            continue;
        }
        let Some((prefix, marker_start)) = math_line_prefix(logical, "$") else {
            if let Some((_, marker, len, _)) = opening_fence(logical) {
                fence = Some((marker, len));
            }
            out.push_str(line);
            index += 1;
            continue;
        };

        let Some((close_index, close_start)) =
            lines
                .iter()
                .enumerate()
                .skip(index + 1)
                .find_map(|(i, candidate)| {
                    let logical = candidate.trim_end_matches(['\r', '\n']);
                    let rest = prefix.strip_continuation(logical)?;
                    let (_, start) = math_line_prefix(rest, "$")?;
                    Some((i, logical.len() - rest.len() + start))
                })
        else {
            out.push_str(line);
            index += 1;
            continue;
        };
        out.push_str(&line[..marker_start]);
        out.push_str("$$");
        out.push_str(&line[marker_start + 1..]);
        for body_line in &lines[index + 1..close_index] {
            out.push_str(body_line);
        }
        let close = lines[close_index];
        out.push_str(&close[..close_start]);
        out.push_str("$$");
        out.push_str(&close[close_start + 1..]);
        index = close_index + 1;
    }

    out
}

/// pulldown-cmark recognizes block constructs before it finishes collecting a
/// multiline `$$` span. A perfectly valid TeX line such as `=` can therefore
/// become a Setext heading underline and split the math block. Prefix those
/// interrupting body lines with an empty TeX group (`{}`), which is invisible to
/// both the terminal renderer and a real LaTeX toolchain while making the line
/// unambiguously part of the math span. Unlike flattening the display to one
/// line, this preserves TeX comments and other newline-sensitive source.
pub(super) fn stabilize_display_math(text: &str) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    let mut fence: Option<(char, usize)> = None;

    while index < lines.len() {
        let line = lines[index];
        let logical = line
            .strip_suffix('\n')
            .unwrap_or(line)
            .trim_end_matches('\r');

        if let Some((marker, len)) = fence {
            out.push_str(line);
            if closing_fence(logical, marker, len) {
                fence = None;
            }
            index += 1;
            continue;
        }
        let Some((prefix, _)) = math_line_prefix(logical, "$$") else {
            if let Some((_, marker, len, _)) = opening_fence(logical) {
                fence = Some((marker, len));
            }
            out.push_str(line);
            index += 1;
            continue;
        };

        let Some(close_offset) = lines[index + 1..].iter().position(|candidate| {
            let candidate = candidate
                .strip_suffix('\n')
                .unwrap_or(candidate)
                .trim_end_matches('\r');
            prefix
                .strip_continuation(candidate)
                .is_some_and(|rest| rest.trim() == "$$")
        }) else {
            out.push_str(line);
            index += 1;
            continue;
        };
        let close_index = index + 1 + close_offset;
        out.push_str(line);
        for body_line in &lines[index + 1..close_index] {
            let without_newline = body_line.strip_suffix('\n').unwrap_or(body_line);
            let logical_body = without_newline.trim_end_matches('\r');
            let ending = &body_line[logical_body.len()..];
            let (container, math) = prefix.split_body(logical_body);
            out.push_str(container);
            if markdown_interrupts_math(math) {
                out.push_str("{}");
            }
            out.push_str(math);
            out.push_str(ending);
        }
        out.push_str(lines[close_index]);
        index = close_index + 1;
    }

    out
}

#[derive(Debug)]
struct DisplayMathLinePrefix {
    continuation: String,
    containerized: bool,
}

impl DisplayMathLinePrefix {
    fn strip_continuation<'a>(&self, line: &'a str) -> Option<&'a str> {
        if self.containerized {
            line.strip_prefix(&self.continuation)
        } else {
            Some(line.strip_prefix(&self.continuation).unwrap_or(line))
        }
    }

    fn split_body<'a>(&self, line: &'a str) -> (&'a str, &'a str) {
        match line.strip_prefix(&self.continuation) {
            Some(math) => line.split_at(line.len() - math.len()),
            None => ("", line),
        }
    }
}

fn math_line_prefix(line: &str, marker: &str) -> Option<(DisplayMathLinePrefix, usize)> {
    let marker_start = line.rfind(marker)?;
    if line[marker_start..].trim() != marker
        || (marker == "$" && line[..marker_start].ends_with('$'))
    {
        return None;
    }
    let before = &line[..marker_start];
    let leading_len = before.len() - before.trim_start_matches([' ', '\t']).len();
    let leading = &before[..leading_len];
    let mut position = leading_len;
    let mut has_quote = false;

    while line[position..marker_start].starts_with('>') {
        has_quote = true;
        position += 1;
        if line[position..marker_start].starts_with([' ', '\t']) {
            position += 1;
        }
    }

    let list_marker = &line[position..marker_start];
    if list_marker.is_empty() {
        let leading_columns = leading
            .chars()
            .map(|ch| if ch == '\t' { 4 } else { 1 })
            .sum::<usize>();
        if !has_quote && leading_columns > 3 {
            return None;
        }
        return Some((
            DisplayMathLinePrefix {
                continuation: before.to_string(),
                containerized: has_quote,
            },
            marker_start,
        ));
    }

    let marker_width = markdown_list_marker_width(list_marker)?;
    Some((
        DisplayMathLinePrefix {
            continuation: format!("{}{}", &line[..position], " ".repeat(marker_width)),
            containerized: true,
        },
        marker_start,
    ))
}

fn markdown_list_marker_width(marker: &str) -> Option<usize> {
    if matches!(marker, "- " | "* " | "+ ") {
        return Some(marker.len());
    }
    let (number, suffix) = marker.split_once(['.', ')'])?;
    (!number.is_empty()
        && number.chars().all(|ch| ch.is_ascii_digit())
        && matches!(suffix, " " | "\t"))
    .then_some(marker.len())
}

fn markdown_interrupts_math(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let is_setext = trimmed.chars().all(|ch| ch == '=')
        || (trimmed.len() >= 3 && trimmed.chars().all(|ch| ch == '-'));
    let is_fence = trimmed.starts_with("```") || trimmed.starts_with("~~~");
    let is_atx_heading = trimmed.starts_with('#');
    let is_quote = trimmed.starts_with('>');
    let is_list = trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("+ ")
        || trimmed
            .split_once(['.', ')'])
            .is_some_and(|(number, rest)| {
                !number.is_empty()
                    && number.chars().all(|ch| ch.is_ascii_digit())
                    && rest.starts_with([' ', '\t'])
            });
    is_setext || is_fence || is_atx_heading || is_quote || is_list
}

pub(super) fn normalize_math_fences(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;

    while index < lines.len() {
        let Some((indent, marker, marker_len, info)) = opening_fence(lines[index]) else {
            out.push_str(lines[index]);
            if index + 1 < lines.len() {
                out.push('\n');
            }
            index += 1;
            continue;
        };

        let Some(close_offset) = lines[index + 1..]
            .iter()
            .position(|line| closing_fence(line, marker, marker_len))
        else {
            out.push_str(lines[index]);
            if index + 1 < lines.len() {
                out.push('\n');
            }
            index += 1;
            continue;
        };
        let close_index = index + 1 + close_offset;

        if is_math_fence_info(info) {
            let body = lines[index + 1..close_index].join("\n");
            let body = strip_outer_display_delimiters(&body);
            out.push_str(indent);
            out.push_str("$$\n");
            out.push_str(body.trim_matches('\n'));
            out.push('\n');
            out.push_str(indent);
            out.push_str("$$");
            if close_index + 1 < lines.len() {
                out.push('\n');
            }
        } else {
            for (offset, line) in lines[index..=close_index].iter().enumerate() {
                out.push_str(line);
                let is_closing_line = index + offset == close_index;
                if close_index + 1 < lines.len() || !is_closing_line {
                    out.push('\n');
                }
            }
        }
        index = close_index + 1;
    }

    out
}

fn strip_outer_display_delimiters(body: &str) -> &str {
    let trimmed = body.trim();
    if let Some(inner) = trimmed
        .strip_prefix("\\[")
        .and_then(|value| value.strip_suffix("\\]"))
    {
        return inner;
    }
    if let Some(inner) = trimmed
        .strip_prefix("$$")
        .and_then(|value| value.strip_suffix("$$"))
    {
        return inner;
    }
    body
}

fn opening_fence(line: &str) -> Option<(&str, char, usize, &str)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = &line[..indent_len];
    if indent
        .chars()
        .map(|ch| if ch == '\t' { 4 } else { 1 })
        .sum::<usize>()
        > 3
    {
        return None;
    }
    let rest = &line[indent_len..];
    let marker = rest.chars().next()?;
    if !matches!(marker, '`' | '~') {
        return None;
    }
    let marker_len = rest.chars().take_while(|ch| *ch == marker).count();
    if marker_len < 3 {
        return None;
    }
    let marker_bytes = marker.len_utf8() * marker_len;
    Some((indent, marker, marker_len, rest[marker_bytes..].trim()))
}

fn closing_fence(line: &str, marker: char, minimum_len: usize) -> bool {
    let trimmed = line.trim_start_matches([' ', '\t']);
    let run = trimmed.chars().take_while(|ch| *ch == marker).count();
    run >= minimum_len && trimmed[run * marker.len_utf8()..].trim().is_empty()
}

fn is_math_fence_info(info: &str) -> bool {
    let Some(language) = info.split_whitespace().next() else {
        return false;
    };
    let language = language.trim_matches(['{', '}', '.']);
    ["math", "latex", "tex", "katex"]
        .iter()
        .any(|name| language.eq_ignore_ascii_case(name))
}
