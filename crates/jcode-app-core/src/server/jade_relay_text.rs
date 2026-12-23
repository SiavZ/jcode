// Purpose: Bound relay text by character count and encode path and query values.
// Invariants: Retain short inputs, mark truncation and percent-encode non-unreserved UTF-8 bytes.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay_text.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/jade_relay_text.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay/listener.rs
// └── crates/jcode-app-core/src/server/jade_relay_tests.rs
pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = text
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect::<String>();
    out.push('…');
    out
}

/// Minimal percent-encoding for path/query segments (alnum and -_.~ pass through).
pub(super) fn urlencoding_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
