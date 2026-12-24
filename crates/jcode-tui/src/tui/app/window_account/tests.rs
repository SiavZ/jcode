// Purpose: Check provider family mapping and wording for window and default changes.
// Invariants: Keep compatible endpoints separate from native providers and name each affected scope.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account/tests.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
use super::*;

#[test]
fn scope_messages_name_the_window_and_the_default() {
    assert_eq!(
        use_in_window_message("claude-fox", Some("claude-otter")),
        "This window now uses claude-fox. The default for new windows is still claude-otter (/accounts default claude-fox to change it)."
    );
    assert!(use_in_window_message("claude-fox", Some("claude-fox")).contains("also the default"));
    let pinned = SessionAccountInfo {
        provider: "claude".into(),
        label: Some("claude-otter".into()),
        pinned: true,
        is_default: false,
        home: None,
    };
    assert!(
        set_default_message("claude-fox", Some(&pinned)).contains("stays pinned to claude-otter")
    );
}

#[test]
fn account_family_maps_provider_names() {
    assert_eq!(account_family("Anthropic"), Some("claude"));
    assert_eq!(account_family("claude-oauth"), Some("claude"));
    assert_eq!(account_family("openai"), Some("openai"));
    assert_eq!(account_family("OpenRouter"), None);
    // Claude Code is its own family, never native Claude.
    assert_eq!(account_family("claude-code"), Some(CLAUDE_CODE_FAMILY));
    assert_eq!(account_family("Claude Code"), Some(CLAUDE_CODE_FAMILY));
    assert_eq!(
        AccountProviderKind::from_key(CLAUDE_CODE_FAMILY),
        Some(AccountProviderKind::ClaudeCode)
    );
    assert_eq!(
        stored_default_label(CLAUDE_CODE_FAMILY),
        Some(crate::auth::claude_code::default_instance_id())
    );
    assert!(label_exists(
        CLAUDE_CODE_FAMILY,
        &crate::auth::claude_code::default_instance_id()
    ));
}
