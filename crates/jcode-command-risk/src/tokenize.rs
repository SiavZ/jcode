// Purpose: Split shell text into words and pipeline segments and collect executable substitutions.
// Invariants: Keep pipe and truncation markers with their operands. Skip inert quoted text during substitution scans.
// Outbound module/file tree:
// crates/jcode-command-risk/src/tokenize.rs
// ├── crates/jcode-command-risk/src/tokenize/heredoc.rs
// ├── crates/jcode-command-risk/src/tokenize_tests.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-command-risk/src/tokenize.rs
// ├── crates/jcode-command-risk/src/lib.rs
// └── crates/jcode-command-risk/src/tokenize_tests.rs
//! Minimal shell tokenizer, tuned for risk analysis rather than execution.
//!
//! This deliberately does not implement POSIX shell. It implements just enough
//! to answer "which words are targets of a destructive command", and it is
//! written to **fail loud rather than quiet**: when it cannot understand
//! something it marks the segment as opaque so the caller escalates.

mod heredoc;
use heredoc::{heredoc_delimiters, without_heredoc_bodies};

/// One shell word plus the classification bits the assessor needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub text: String,
    /// True when this segment's stdin comes from a pipe, so its operands are
    /// partly supplied at runtime by the previous command.
    pub receives_pipe: bool,
    /// True for `>` / `>|` redirect destinations, which are truncated on open.
    pub is_truncating_redirect_target: bool,
    /// True for control operators like `&&`, which are never path targets.
    pub is_operator: bool,
}

impl Token {
    fn word(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            receives_pipe: false,
            is_truncating_redirect_target: false,
            is_operator: false,
        }
    }

    /// The command name without its directory, so `/bin/rm` matches `rm`.
    pub fn basename(&self) -> String {
        self.text
            .rsplit('/')
            .next()
            .unwrap_or(&self.text)
            .to_string()
    }

    pub fn is_flag(&self) -> bool {
        self.text.starts_with('-') && self.text.len() > 1
    }

    /// Whether this flag requests recursion, including bundles like `-rf`.
    pub fn is_recursive_flag(&self) -> bool {
        if !self.is_flag() {
            return false;
        }
        if self.text.starts_with("--") {
            return self.text == "--recursive";
        }
        self.text.contains('r') || self.text.contains('R')
    }
}

/// Characters that separate one command from the next.
const SEGMENT_SEPARATORS: &[&str] = &["&&", "||", ";", "|", "\n", "(", ")"];

/// Split a command line into individual command segments, each tokenized.
///
/// `rm -rf a && rm -rf b` yields two segments so both are assessed. Without
/// this, chaining would be a trivial bypass.
pub fn split_segments(command: &str) -> Vec<Vec<Token>> {
    let tokens = tokenize(command);
    let mut segments = Vec::new();
    let mut current = Vec::new();

    let mut next_receives_pipe = false;
    for token in tokens {
        if token.is_operator && SEGMENT_SEPARATORS.contains(&token.text.as_str()) {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            // The command after `|` consumes the previous one's output as
            // operands, which this parser cannot see (#604 review).
            next_receives_pipe = token.text == "|";
            continue;
        }
        let mut token = token;
        token.receives_pipe = next_receives_pipe;
        current.push(token);
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

/// Tokenize a command line, resolving quotes so `rm "$HOME"` and `rm $HOME`
/// produce the same target text.
///
/// Note the asymmetry with a real shell: we intentionally keep `$VAR` intact
/// rather than expanding it, and the path layer treats an unexpanded variable
/// as unknown-and-therefore-risky.
pub fn tokenize(command: &str) -> Vec<Token> {
    let command = without_heredoc_bodies(command);
    let mut tokens: Vec<Token> = Vec::new();
    let mut current = String::new();
    let mut has_content = false;
    let mut chars = command.chars().peekable();
    let mut pending_redirect = false;

    macro_rules! flush {
        () => {
            if has_content {
                let mut token = Token::word(std::mem::take(&mut current));
                #[allow(unused_assignments)]
                {
                    if pending_redirect {
                        token.is_truncating_redirect_target = true;
                        pending_redirect = false;
                    }
                    has_content = false;
                }
                tokens.push(token);
            }
        };
    }

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                has_content = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    current.push(q);
                }
            }
            '"' => {
                has_content = true;
                while let Some(q) = chars.next() {
                    if q == '"' {
                        break;
                    }
                    if q == '\\'
                        && let Some(&next) = chars.peek()
                        && matches!(next, '"' | '\\' | '$' | '`')
                    {
                        current.push(next);
                        chars.next();
                        continue;
                    }
                    current.push(q);
                }
            }
            '\\' => {
                if let Some(next) = chars.next() {
                    has_content = true;
                    current.push(next);
                }
            }
            ' ' | '\t' => flush!(),
            '\n' | ';' => {
                flush!();
                let mut op = Token::word(c.to_string());
                op.is_operator = true;
                tokens.push(op);
            }
            '&' | '|' => {
                flush!();
                let mut text = c.to_string();
                if chars.peek() == Some(&c) {
                    text.push(c);
                    chars.next();
                }
                let mut op = Token::word(text);
                op.is_operator = true;
                tokens.push(op);
            }
            '(' | ')' => {
                flush!();
                let mut op = Token::word(c.to_string());
                op.is_operator = true;
                tokens.push(op);
            }
            '>' => {
                flush!();
                // `>>` appends and does not truncate, so it is far less
                // destructive; only a single `>` clobbers.
                if chars.peek() == Some(&'>') {
                    chars.next();
                } else if chars.peek() == Some(&'&') {
                    // `>&N` / `>&-` duplicate or close a file descriptor and
                    // never name a file to truncate. Consume the FD word.
                    chars.next();
                    let mut fd = String::new();
                    while let Some(&d) = chars.peek() {
                        if d.is_ascii_digit() || d == '-' {
                            fd.push(d);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                    if fd.is_empty() {
                        // `>& file` (bash: redirect stdout+stderr) truncates.
                        pending_redirect = true;
                    }
                } else {
                    if chars.peek() == Some(&'|') {
                        chars.next();
                    }
                    pending_redirect = true;
                }
            }
            '<' => flush!(),
            _ => {
                has_content = true;
                current.push(c);
            }
        }
    }
    flush!();

    tokens
}

/// Command sources that the shell runs through `$(...)` or backtick
/// substitution but that `tokenize` flattens into a single word.
///
/// `echo "$(rm -rf ~)"`, `` echo `rm -rf ~` `` and an unquoted heredoc body
/// containing `$(rm -rf ~)` all run `rm`, yet the word-level tokenizer never
/// sees `rm` as a program (#1753). The caller assesses each returned source
/// like a top-level command. Single-quoted text and quoted heredoc bodies are
/// inert in the shell and are skipped.
pub fn embedded_substitutions(command: &str) -> Vec<String> {
    let lines: Vec<&str> = command.split_inclusive('\n').collect();
    let mut shell_source = String::with_capacity(command.len());
    let mut found = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index];
        shell_source.push_str(line);
        index += 1;
        for (delimiter, strip_tabs, quoted) in heredoc_delimiters(line.trim_end_matches('\n')) {
            let mut body = String::new();
            while index < lines.len() {
                let raw = lines[index];
                let candidate = raw.trim_end_matches(['\r', '\n']);
                let candidate = if strip_tabs {
                    candidate.trim_start_matches('\t')
                } else {
                    candidate
                };
                index += 1;
                if candidate == delimiter {
                    shell_source.push('\n');
                    break;
                }
                body.push_str(raw);
            }
            // An unquoted heredoc body still expands `$(...)` and backticks,
            // but quotes inside it are literal text.
            if !quoted {
                scan_substitutions(&body, false, &mut found);
            }
        }
    }
    scan_substitutions(&shell_source, true, &mut found);
    found
}

fn scan_substitutions(text: &str, shell_quotes: bool, found: &mut Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let mut in_double = false;

    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '\'' if shell_quotes && !in_double => {
                index += 1;
                while index < chars.len() && chars[index] != '\'' {
                    index += 1;
                }
                index += 1;
            }
            '"' if shell_quotes => {
                in_double = !in_double;
                index += 1;
            }
            '$' if chars.get(index + 1) == Some(&'(') => {
                let (body, next) = matching_paren_body(&chars, index + 2);
                found.push(body);
                index = next;
            }
            '`' => {
                let mut body = String::new();
                index += 1;
                while index < chars.len() && chars[index] != '`' {
                    if chars[index] == '\\'
                        && let Some(&next) = chars.get(index + 1)
                        && matches!(next, '`' | '\\' | '$')
                    {
                        body.push(next);
                        index += 2;
                        continue;
                    }
                    body.push(chars[index]);
                    index += 1;
                }
                index += 1;
                found.push(body);
            }
            _ => index += 1,
        }
    }
}

/// The text of a `$(...)` body starting at `start`, plus the index after its
/// closing paren. An unterminated body runs to the end of the input, which
/// keeps it assessed rather than silently dropped.
fn matching_paren_body(chars: &[char], start: usize) -> (String, usize) {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut index = start;

    while index < chars.len() {
        let c = chars[index];
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                }
            }
            Some(_) => {
                if c == '\\' {
                    index += 1;
                } else if c == '"' {
                    quote = None;
                }
            }
            None => match c {
                '\\' => index += 1,
                '\'' | '"' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return (chars[start..index].iter().collect(), index + 1);
                    }
                }
                _ => {}
            },
        }
        index += 1;
    }
    (
        chars[start.min(chars.len())..].iter().collect(),
        chars.len(),
    )
}

#[cfg(test)]
#[path = "tokenize_tests.rs"]
mod tokenize_tests;
