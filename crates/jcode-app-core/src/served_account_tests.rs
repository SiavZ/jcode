// Purpose: Check which vault keys can identify a served OAuth account.
// Invariants: Reject API key slots, empty labels and unsupported providers.
// Outbound module/file tree:
// crates/jcode-app-core/src/served_account_tests.rs
// └── crates/jcode-app-core/src/serverless_client/live_relay.rs
#[test]
fn served_oauth_label_extracts_only_oauth_labels() {
    assert_eq!(
        super::served_oauth_label("claude:work").as_deref(),
        Some("work")
    );
    assert_eq!(
        super::served_oauth_label("openai:fox").as_deref(),
        Some("fox")
    );
    assert_eq!(super::served_oauth_label("anthropic-api"), None);
    assert_eq!(super::served_oauth_label("claude"), None);
    assert_eq!(super::served_oauth_label("gemini:x"), None);
}
