// Purpose: Check import counts, pluralization, deterministic provider choice and telemetry labels.
// Invariants: Distinguish OAuth connections from API keys when testing whether import would shadow an existing login.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth/render_markdown_tests.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/external_auth.rs
// └── crates/jcode-base/src/external_auth/import.rs
use super::ExternalAuthAutoImportOutcome;

#[test]
fn empty_outcome_reports_nothing_imported() {
    let outcome = ExternalAuthAutoImportOutcome {
        imported: 0,
        messages: Vec::new(),
        imported_auth_labels: Vec::new(),
    };
    assert_eq!(
        outcome.render_markdown(),
        "No external logins were imported."
    );
}

#[test]
fn groups_imported_and_skipped_with_counts() {
    let outcome = ExternalAuthAutoImportOutcome {
        imported: 2,
        messages: vec![
            "✓ OpenAI/Codex (from Codex auth.json): Loaded OpenAI OAuth credentials.".to_string(),
            "✓ Claude (from Claude Code): Loaded Claude credentials.".to_string(),
            "✕ Cursor (from Cursor native): no usable auth token.".to_string(),
        ],
        imported_auth_labels: vec![("openai", "import"), ("claude", "import")],
    };
    let md = outcome.render_markdown();
    assert!(md.starts_with("**Logins imported**"), "got: {md}");
    assert!(md.contains("Reusing 2 existing logins:"), "got: {md}");
    assert!(
        md.contains("- OpenAI/Codex (from Codex auth.json): Loaded OpenAI OAuth credentials."),
        "got: {md}"
    );
    assert!(md.contains("Skipped 1 source:"), "got: {md}");
    assert!(
        md.contains("- Cursor (from Cursor native): no usable auth token."),
        "got: {md}"
    );
    // Markers themselves should be stripped from the rendered list.
    assert!(!md.contains('✓'), "got: {md}");
    assert!(!md.contains('✕'), "got: {md}");
}

#[test]
fn singular_wording_for_one_login() {
    let outcome = ExternalAuthAutoImportOutcome {
        imported: 1,
        messages: vec!["✓ Gemini (from Gemini CLI): Loaded Gemini credentials.".to_string()],
        imported_auth_labels: vec![("gemini", "import")],
    };
    let md = outcome.render_markdown();
    assert!(md.contains("Reusing 1 existing login:"), "got: {md}");
}

#[test]
fn preferred_activation_provider_is_deterministic_for_multi_import() {
    let outcome = ExternalAuthAutoImportOutcome {
        imported: 3,
        messages: Vec::new(),
        imported_auth_labels: vec![
            ("gemini", "import"),
            ("claude", "import"),
            ("openai", "import"),
        ],
    };
    assert_eq!(outcome.preferred_activation_provider(), Some("claude"));

    let anthropic_only = ExternalAuthAutoImportOutcome {
        imported: 1,
        messages: Vec::new(),
        imported_auth_labels: vec![("claude", "import")],
    };
    assert_eq!(
        anthropic_only.preferred_activation_provider(),
        Some("claude")
    );
}

#[test]
fn fixture_candidate_reports_import_auth_labels() {
    use super::ExternalAuthReviewCandidate;
    // The fixture points at the legacy Codex action -> OpenAI provider.
    let candidate = ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json");
    assert_eq!(
        candidate.telemetry_auth_labels(),
        vec![("openai", "import")]
    );
}

#[test]
fn provider_ids_match_auth_status_ids() {
    use super::ExternalAuthReviewCandidate;
    let candidate = ExternalAuthReviewCandidate::fixture(
        "OpenAI/Codex, Claude, OpenRouter/API-key providers",
        "OpenCode",
    );
    assert_eq!(
        candidate.provider_ids(),
        vec!["openai", "claude", "openrouter"]
    );
    let cursor = ExternalAuthReviewCandidate::fixture("Cursor", "Cursor");
    assert_eq!(cursor.provider_ids(), vec!["cursor"]);
    assert!(
        ExternalAuthReviewCandidate::fixture("Unknown", "x")
            .provider_ids()
            .is_empty()
    );
}

#[test]
fn existing_oauth_logins_block_import_but_api_keys_do_not() {
    use crate::auth::{AuthState, AuthStatus};
    let mut status = AuthStatus::default();
    assert!(!super::provider_connected_in_jcode(&status, "claude"));
    status.anthropic.state = AuthState::Available;
    status.anthropic.has_api_key = true;
    assert!(!super::provider_connected_in_jcode(&status, "claude"));
    status.anthropic.has_oauth = true;
    status.anthropic.oauth_state = AuthState::Available;
    assert!(super::provider_connected_in_jcode(&status, "claude"));
    status.gemini = AuthState::Available;
    assert!(super::provider_connected_in_jcode(&status, "gemini"));
    assert!(!super::provider_connected_in_jcode(&status, "unknown"));
}
