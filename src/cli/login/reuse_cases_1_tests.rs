//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[test]
fn obtain_api_key_prefers_flag_then_env_var() {
    let options = LoginOptions {
        openai_compatible_api_key: Some("  sk-flag  ".into()),
        openai_compatible_api_key_env: Some("JCODE_TEST_UNUSED_KEY".into()),
        ..Default::default()
    };
    assert_eq!(obtain_api_key(&options, "Test").unwrap(), "sk-flag");

    let var = "JCODE_TEST_LOGIN_KEY_FROM_ENV";
    // SAFETY: unique variable name only read by this test.
    unsafe { std::env::set_var(var, " sk-env ") };
    let options = LoginOptions {
        openai_compatible_api_key_env: Some(var.into()),
        ..Default::default()
    };
    assert_eq!(obtain_api_key(&options, "Test").unwrap(), "sk-env");
    unsafe { std::env::remove_var(var) };
    assert!(obtain_api_key(&options, "Test").is_err());

    let options = LoginOptions {
        openai_compatible_api_key_env: Some("BAD NAME".into()),
        ..Default::default()
    };
    assert!(obtain_api_key(&options, "Test").is_err());
}

#[tokio::test]
async fn antigravity_scriptable_login_is_explicitly_unsupported() {
    let provider = crate::provider_catalog::resolve_login_provider("antigravity").unwrap();
    let options = LoginOptions::default();
    let begin = start_scriptable_login(provider, None, &options)
        .await
        .unwrap_err()
        .to_string();
    assert!(begin.contains("does not support --print-auth-url"));
    assert!(begin.contains("agy acp --login"));
    let complete = complete_scriptable_login(provider, None, &options, None)
        .await
        .unwrap_err()
        .to_string();
    assert!(complete.contains("does not support scriptable"));
    assert!(complete.contains("agy acp --login"));
}

#[test]
fn every_api_key_provider_accepts_api_key_flag_and_oauth_ones_do_not() {
    for id in [
        "anthropic-api",
        "openai-api",
        "openrouter",
        "bedrock",
        "azure",
        "cursor",
        "gemini",
        "openai-compatible",
    ] {
        let provider = crate::provider_catalog::resolve_login_provider(id)
            .unwrap_or_else(|| panic!("resolve {id}"));
        assert!(target_accepts_api_key(provider.target), "{id}");
    }
    for id in ["claude", "openai", "copilot", "antigravity"] {
        let provider = crate::provider_catalog::resolve_login_provider(id)
            .unwrap_or_else(|| panic!("resolve {id}"));
        assert!(!target_accepts_api_key(provider.target), "{id}");
    }
}
