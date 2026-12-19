// Purpose: Expose shared typo-tolerant command scores and highlight positions.
// Invariants: Keep slash command matching anchored while accepting interior transpositions.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/fuzzy.rs
// └── crates/jcode-fuzzy/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/fuzzy.rs
// ├── crates/jcode-tui/src/tui/app/completion_candidates.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// └── crates/jcode-tui/src/tui/mod.rs
//! Shared typo-resistant fuzzy matching adapters for TUI slash commands.

pub(crate) fn fuzzy_score(needle: &str, haystack: &str) -> Option<i32> {
    jcode_fuzzy::command_fuzzy_score(needle, haystack)
}

pub(crate) fn fuzzy_match_positions(needle: &str, haystack: &str) -> Vec<usize> {
    jcode_fuzzy::command_fuzzy_match_positions(needle, haystack)
}

#[cfg(test)]
mod tests {
    #[test]
    fn slash_commands_tolerate_interior_typos() {
        assert!(jcode_fuzzy::command_fuzzy_match("/conifg", "/config").is_some());
        assert!(jcode_fuzzy::command_fuzzy_match("/comapct", "/compact").is_some());
        assert!(jcode_fuzzy::command_fuzzy_match("/memroy", "/memory").is_some());
    }

    #[test]
    fn slash_commands_remain_anchored() {
        assert!(jcode_fuzzy::command_fuzzy_match("/g", "/config").is_none());
        assert!(jcode_fuzzy::command_fuzzy_match("/g", "/goals").is_some());
    }
}
