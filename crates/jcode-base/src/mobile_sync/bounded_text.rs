// Purpose: Truncate uploaded transcript text at a character limit without copying the discarded tail.
// Invariants: Cut only at character boundaries and append the truncation marker once.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/bounded_text.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/bounded_text.rs
// └── crates/jcode-base/src/mobile_sync.rs

pub(super) fn truncate(text: &str, max: usize) -> String {
    let mut out = BoundedText::new(max);
    out.push(text);
    out.text
}

/// Assemble the exact prefix of joined blocks without visiting or copying their
/// discarded tails. Keep checking block kinds separately for role selection.
pub(super) struct BoundedText {
    pub(super) text: String,
    remaining: usize,
    pub(super) truncated: bool,
}

impl BoundedText {
    pub(super) fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            remaining: max,
            truncated: false,
        }
    }

    pub(super) fn push(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        // Byte length is an inexpensive upper bound on the scalar count. Most
        // small blocks fit immediately, without a scalar-by-scalar walk.
        if text.len() <= self.remaining {
            self.remaining -= text.chars().count();
            self.text.push_str(text);
            return;
        }
        // Count a bounded byte prefix with str's optimized scalar counter,
        // then inspect only the few additional scalars needed for Unicode.
        let mut prefix_end = self.remaining;
        while !text.is_char_boundary(prefix_end) {
            prefix_end -= 1;
        }
        let prefix_chars = text[..prefix_end].chars().count();
        let mut chars = text[prefix_end..].char_indices();
        if let Some((end, _)) = chars.nth(self.remaining - prefix_chars) {
            self.text.push_str(&text[..prefix_end + end]);
            self.text.push_str("\n… (truncated)");
            self.remaining = 0;
            self.truncated = true;
        } else {
            self.remaining -= text.chars().count();
            self.text.push_str(text);
        }
    }
}
