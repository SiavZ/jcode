// Purpose: Check command anchors, typo tolerance, token boundaries and match ordering.
// Invariants: Keep strong literal matches ahead of edits and accept late short matches without admitting scattered noise.
// Outbound module/file tree:
// crates/jcode-fuzzy/src/tests.rs
// └── crates/jcode-fuzzy/src/lib.rs
use super::*;

#[test]
fn search_text_tolerates_typos_without_short_query_noise() {
    for query in ["conifg", "coonfig", "confg", "confug", "CONFIG"] {
        assert!(
            PreparedTokenQuery::new(query).matches_search_text("edit config settings"),
            "{query}"
        );
    }
    assert!(PreparedTokenQuery::new("deply conifg").matches_search_text("config then deploy"));
    assert!(PreparedTokenQuery::new("café").matches_search_text("café settings"));
    assert!(!PreparedTokenQuery::new("cfx").matches_search_text("config"));
    assert!(!PreparedTokenQuery::new("config missing").matches_search_text("config deploy"));
    assert!(!PreparedTokenQuery::new("conifg").matches_search_text("con ifg"));
    assert!(PreparedTokenQuery::new("   ").matches_search_text("anything"));
}

#[test]
fn free_form_matching_tolerates_common_typos() {
    assert!(fuzzy_match("codxe", "gpt-5-codex").is_some());
    assert!(fuzzy_match("opuz", "claude-opus-4.6").is_some());
    assert!(fuzzy_match("tikcet", "ticket-workspace").is_some());
    assert!(fuzzy_match("coonfig", "config").is_some());
}

#[test]
fn exact_and_prefix_matches_outrank_typo_matches() {
    let exact = fuzzy_score("codex", "codex").unwrap();
    let prefix = fuzzy_score("codex", "codex-mini").unwrap();
    let typo = fuzzy_score("codxe", "codex").unwrap();
    assert!(exact > prefix);
    assert!(prefix > typo);
}

#[test]
fn literal_substring_outranks_typo_match_in_another_field() {
    // `neon` is a one-transposition typo of `none`; the literal hit must win.
    let literal = fuzzy_score_tokens("gemini neon", "google/gemini-4-neon (high) Google").unwrap();
    let typo = fuzzy_score_tokens("gemini neon", "google/gemini-3.8-flash (none) Google").unwrap();
    assert!(literal > typo, "{literal} <= {typo}");
}

#[test]
fn exact_token_match_outranks_a_longer_prefix_token() {
    let exact = fuzzy_score_tokens("gpt-5", "gpt-5 openai responses").unwrap();
    let longer = fuzzy_score_tokens("gpt-5", "gpt-5.5 openai responses").unwrap();
    assert!(exact > longer);
}

#[test]
fn command_matching_preserves_anchor_and_positions() {
    let matched = command_fuzzy_match("/conifg", "/config").unwrap();
    assert_eq!(matched.positions.first(), Some(&1));
    assert!(command_fuzzy_match("/g", "/config").is_none());
}

#[test]
fn rejects_short_or_distant_noise() {
    assert!(fuzzy_match("xz", "config").is_none());
    assert!(fuzzy_match("configuration", "model").is_none());
}

#[test]
fn token_scoring_does_not_stitch_across_metadata_fields() {
    assert!(fuzzy_score_tokens("codxe", "gpt-5-codex openai coding model").is_some());
    assert!(fuzzy_score_tokens("codxe", "claude-opus anthropic premium").is_none());
}

#[test]
fn multi_word_queries_require_every_word_to_match() {
    assert!(fuzzy_score_tokens("gpt openai", "gpt-5-codex openai responses").is_some());
    assert!(fuzzy_score_tokens("gpt anthropic", "gpt-5-codex openai responses").is_none());
    // Words may hit different fields in any order.
    assert!(fuzzy_score_tokens("openai gpt", "gpt-5-codex openai responses").is_some());
}

#[test]
fn multi_word_queries_combine_out_of_order_terms_and_typos() {
    assert!(fuzzy_score_tokens("opneai codxe", "gpt-5-codex openai responses").is_some());
    assert!(fuzzy_score_tokens("sonet clade", "claude-sonnet-4.5 anthropic api").is_some());
}

#[test]
fn token_positions_highlight_out_of_order_terms() {
    let positions = fuzzy_match_token_positions("sonet clade", "claude-sonnet-4.5");
    assert!(!positions.is_empty());
    assert!(positions.contains(&0));
    assert!(positions.iter().any(|&position| position >= 7));
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn weak_scattered_matches_are_discarded() {
    // All chars are present but scattered mid-token with long gaps: reject.
    assert!(fuzzy_score("mrca", "premium-orchestra-cathedral").is_none());
    // Boundary-aligned acronym matches remain valid.
    assert!(fuzzy_score("aeiu", "america-external-input-utility").is_some());
    // Clean subsequence and light typos still pass.
    assert!(fuzzy_score("gpt5", "gpt-5-codex").is_some());
    assert!(fuzzy_score("sonet", "claude-sonnet-4.5").is_some());
}

#[test]
fn short_queries_match_late_in_long_tokens() {
    // Version fragments live near the end of long model ids; the leading
    // positional penalty must not reject them.
    assert!(fuzzy_score("5", "claude-opus-4.5").is_some());
    assert!(fuzzy_score("46", "claude-opus-4.6").is_some());
    assert!(fuzzy_score_tokens("opus 5 api", "claude-opus-4.5 anthropic api premium").is_some());
    assert!(
        fuzzy_score_tokens("opus 5 api", "claude-opus-4-5-2025 anthropic-api responses").is_some()
    );
    // Unrelated models still do not match.
    assert!(fuzzy_score_tokens("opus 5 api", "gpt-5.5 openai api").is_none());
}

#[test]
fn earlier_matches_still_outrank_later_ones() {
    let early = fuzzy_score("5", "5-claude-opus").unwrap();
    let late = fuzzy_score("5", "claude-opus-4.5").unwrap();
    assert!(early > late);
}
