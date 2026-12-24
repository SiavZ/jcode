// Purpose: Check how the login menu reads a selection.
// Invariants: Menu numbers match the displayed provider order.
// Outbound module/file tree:
// src/cli/provider_init/tests/login_menu.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// └── src/cli/provider_init_tests.rs
use super::*;
use crate::external_auth::parse_external_auth_review_selection;
use crate::provider_catalog::{self, resolve_login_selection};

#[test]
fn test_server_bootstrap_login_selection_preserves_order() {
    let providers = provider_catalog::server_bootstrap_login_providers();
    assert_eq!(
        resolve_login_selection("1", &providers).map(|provider| provider.id),
        Some("claude")
    );
    assert_eq!(
        resolve_login_selection("2", &providers).map(|provider| provider.id),
        Some("anthropic-api")
    );
    assert_eq!(
        resolve_login_selection("4", &providers).map(|provider| provider.id),
        Some("jcode")
    );
    assert_eq!(
        resolve_login_selection("5", &providers).map(|provider| provider.id),
        Some("copilot")
    );
}

#[test]
fn auto_init_login_numbers_match_the_displayed_provider_order() {
    let providers = provider_catalog::auto_init_login_providers();
    assert_eq!(providers[0].id, "claude");
    assert_eq!(providers[1].id, "anthropic-api");
    for (index, provider) in providers.iter().enumerate() {
        assert_eq!(
            resolve_login_selection(&(index + 1).to_string(), &providers).map(|p| p.id),
            Some(provider.id)
        );
    }
}

#[test]
fn parse_external_auth_review_selection_supports_all_and_deduped_indices() {
    assert_eq!(
        parse_external_auth_review_selection("", 3).unwrap(),
        Vec::<usize>::new()
    );
    assert_eq!(
        parse_external_auth_review_selection("a", 3).unwrap(),
        vec![0, 1, 2]
    );
    assert_eq!(
        parse_external_auth_review_selection("2,1,2", 3).unwrap(),
        vec![1, 0]
    );
    assert!(parse_external_auth_review_selection("4", 3).is_err());
    assert!(parse_external_auth_review_selection("nope", 3).is_err());
}

#[test]
fn parse_login_provider_selection_supports_skip_and_names() {
    let providers = provider_catalog::cli_login_providers();

    assert!(
        parse_login_provider_selection_input("", &providers)
            .unwrap()
            .is_none()
    );
    assert!(
        parse_login_provider_selection_input("skip", &providers)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        parse_login_provider_selection_input("claude", &providers)
            .unwrap()
            .map(|provider| provider.id),
        Some("claude")
    );
    let first_provider = providers[0].id;
    assert_eq!(
        parse_login_provider_selection_input("1", &providers)
            .unwrap()
            .map(|provider| provider.id),
        Some(first_provider)
    );
    assert!(parse_login_provider_selection_input("not-a-provider", &providers).is_err());
}

#[test]
fn login_provider_menu_shows_autodetected_auth_and_skip() {
    let providers = vec![
        provider_catalog::CLAUDE_LOGIN_PROVIDER,
        provider_catalog::OPENAI_LOGIN_PROVIDER,
    ];
    let status = auth::AuthStatus {
        anthropic: auth::ProviderAuth {
            state: auth::AuthState::Available,
            has_oauth: true,
            oauth_state: auth::AuthState::Available,
            has_api_key: false,
        },
        ..Default::default()
    };

    let menu = render_login_provider_selection_menu("Choose a provider:", &providers, &status);
    assert!(menu.contains("Autodetected auth:"));
    assert!(menu.contains("Anthropic/Claude: configured: OAuth"));
    assert!(menu.contains("[configured"));
    assert!(menu.contains("[not configured"));
    assert!(menu.contains("Skip: press Enter"));
}
