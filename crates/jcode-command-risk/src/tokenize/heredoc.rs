// Purpose: Find heredoc declarations across quote contexts and remove their bodies from shell source.
// Invariants: Preserve command boundaries, quoted delimiter flags and tab stripping for indented terminators.
// Outbound module/file tree:
// crates/jcode-command-risk/src/tokenize/heredoc.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-command-risk/src/tokenize/heredoc.rs
// ├── crates/jcode-command-risk/src/tokenize.rs
// └── crates/jcode-command-risk/src/tokenize_tests.rs
/// Remove heredoc payloads before tokenizing shell source.
///
/// A heredoc body is input data for the command on the declaration line, not
/// shell source in the surrounding command. Treating it as source makes prose
/// containing `time`, or a script containing `rm`, trip the risk gate (#922).
/// Newlines are retained so a command after the terminator remains a separate
/// segment and cannot disappear from assessment.
pub(super) fn without_heredoc_bodies(command: &str) -> String {
    let lines: Vec<&str> = command.split_inclusive('\n').collect();
    let mut output = String::with_capacity(command.len());
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        output.push_str(line);
        let delimiters = heredoc_delimiters(line.trim_end_matches('\n'));
        index += 1;

        for (delimiter, strip_tabs, _quoted) in delimiters {
            while index < lines.len() {
                let candidate = lines[index].trim_end_matches(['\r', '\n']);
                let candidate = if strip_tabs {
                    candidate.trim_start_matches('\t')
                } else {
                    candidate
                };
                index += 1;
                if candidate == delimiter {
                    output.push('\n');
                    break;
                }
            }
        }
    }

    output
}

/// Heredoc declarations on one line: `(delimiter, strip_tabs, quoted)`.
/// A quoted delimiter (`<<'EOF'`, `<<"EOF"`, `<<\EOF`) makes the body inert.
pub(super) fn heredoc_delimiters(line: &str) -> Vec<(String, bool, bool)> {
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut index = 0;
    // Quote state per command-substitution level. `"$(cat <<'EOF'` opens a
    // new shell context inside the double quotes, so a heredoc declared there
    // is real and its body must still be stripped.
    let mut quotes: Vec<Option<u8>> = vec![None];

    while index + 1 < bytes.len() {
        let byte = bytes[index];
        let quote = quotes.last().copied().flatten();
        if quote != Some(b'\'') && byte == b'$' && bytes[index + 1] == b'(' {
            quotes.push(None);
            index += 2;
            continue;
        }
        if quote.is_none() && byte == b')' && quotes.len() > 1 {
            quotes.pop();
            index += 1;
            continue;
        }
        if let Some(end) = quote {
            if byte == b'\\' && end == b'"' {
                index += 2;
                continue;
            }
            if byte == end
                && let Some(slot) = quotes.last_mut()
            {
                *slot = None;
            }
            index += 1;
            continue;
        }
        if matches!(byte, b'\'' | b'"') {
            if let Some(slot) = quotes.last_mut() {
                *slot = Some(byte);
            }
            index += 1;
            continue;
        }
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte != b'<' || bytes[index + 1] != b'<' {
            index += 1;
            continue;
        }

        index += 2;
        // `<<<` is a here-string, not a multiline heredoc.
        if bytes.get(index) == Some(&b'<') {
            index += 1;
            continue;
        }
        let strip_tabs = bytes.get(index) == Some(&b'-');
        if strip_tabs {
            index += 1;
        }
        while bytes.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }

        let mut delimiter = String::new();
        let mut delimiter_quote = None;
        let mut quoted = false;
        while index < bytes.len() {
            let byte = bytes[index];
            if matches!(byte, b'\'' | b'"' | b'\\') {
                quoted = true;
            }
            if let Some(end) = delimiter_quote {
                if byte == end {
                    delimiter_quote = None;
                } else if byte == b'\\' && end == b'"' && index + 1 < bytes.len() {
                    index += 1;
                    delimiter.push(bytes[index] as char);
                } else {
                    delimiter.push(byte as char);
                }
            } else if matches!(byte, b'\'' | b'"') {
                delimiter_quote = Some(byte);
            } else if byte == b'\\' && index + 1 < bytes.len() {
                index += 1;
                delimiter.push(bytes[index] as char);
            } else if byte.is_ascii_whitespace() || matches!(byte, b';' | b'&' | b'|') {
                break;
            } else {
                delimiter.push(byte as char);
            }
            index += 1;
        }
        if !delimiter.is_empty() {
            found.push((delimiter, strip_tabs, quoted));
        }
    }

    found
}
