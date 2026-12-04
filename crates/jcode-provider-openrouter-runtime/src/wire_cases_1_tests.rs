//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[test]
fn vsllm_uses_conservative_context_when_catalog_omits_limits() {
    let _lock = ENV_LOCK.lock();
    let temp = TempDir::new().expect("create temp home");
    let _jcode_home = EnvVarGuard::set("JCODE_HOME", temp.path());
    let profile = jcode_base::config::NamedProviderConfig {
        base_url: "https://vsllm.cc/v1".to_string(),
        auth: jcode_base::config::NamedProviderAuth::None,
        model_catalog: true,
        default_model: Some("gpt-6.1-sol".to_string()),
        ..Default::default()
    };
    let provider = OpenRouterProvider::new_named_openai_compatible("vsllm-api", &profile)
        .expect("VSLLM profile should initialize");
    provider
        .set_model("gpt-6.1-sol")
        .expect("VSLLM accepts catalog model ids");
    let _context_limits = jcode_base::provider::models::ContextLimitCacheGuardForTests::new();
    assert_eq!(provider.context_window(), 32_768);
}

#[test]
fn venice_disables_venice_system_prompt_by_default_but_user_can_override() {
    let body = OpenRouterProvider::with_profile_default_extra_body(Some("venice"), None).unwrap();
    assert_eq!(
        body["venice_parameters"]["include_venice_system_prompt"],
        serde_json::json!(false)
    );
    let user = serde_json::json!({"venice_parameters": {"include_venice_system_prompt": true}})
        .as_object()
        .cloned();
    let body = OpenRouterProvider::with_profile_default_extra_body(Some("venice"), user).unwrap();
    assert_eq!(
        body["venice_parameters"]["include_venice_system_prompt"],
        serde_json::json!(true)
    );
    assert!(OpenRouterProvider::with_profile_default_extra_body(Some("cerebras"), None).is_none());
}

#[test]
fn credential_failure_is_returned_instead_of_a_silently_closed_stream() {
    let provider = OpenRouterProvider {
        supports_model_catalog: false,
        auth: Arc::new(|| Err(anyhow::anyhow!("external key approval revoked"))),
        ..make_custom_compatible_provider()
    };
    let messages = vec![Message::user("hello")];
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let error = match rt.block_on(provider.complete(&messages, &[], "", None)) {
        Ok(_) => panic!("a credential failure must not start a stream"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("external key approval revoked"),
        "{error:#}"
    );
}
