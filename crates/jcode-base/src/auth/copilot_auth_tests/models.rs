// Purpose: Exercise future flagship promotion, model capability parsing and device response decoding.
// Invariants: Prefer picker models and preserve optional response fields when catalog entries are sparse.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot_auth_tests/models.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/selection.rs
// ├── external: jcode_provider_copilot [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn choose_default_model_with_opus() {
    let models = vec![
        CopilotModelInfo {
            id: "claude-sonnet-4".to_string(),
            name: String::new(),
            vendor: String::new(),
            version: String::new(),
            model_picker_enabled: false,
            supported_endpoints: Vec::new(),
            capabilities: Default::default(),
        },
        CopilotModelInfo {
            id: "claude-opus-4.6".to_string(),
            name: String::new(),
            vendor: String::new(),
            version: String::new(),
            model_picker_enabled: false,
            supported_endpoints: Vec::new(),
            capabilities: Default::default(),
        },
    ];
    assert_eq!(choose_default_model(&models), "claude-opus-4.6");
}

fn copilot_models(ids: &[&str]) -> Vec<CopilotModelInfo> {
    ids.iter()
        .map(|id| CopilotModelInfo {
            id: id.to_string(),
            name: String::new(),
            vendor: String::new(),
            version: String::new(),
            model_picker_enabled: true,
            capabilities: Default::default(),
            supported_endpoints: Vec::new(),
        })
        .collect()
}

#[test]
fn choose_default_model_prefers_newest_claude_flagship() {
    let models = copilot_models(&[
        "claude-sonnet-4.6",
        "claude-opus-4.6",
        "claude-opus-4.8",
        "claude-opus-5.5",
        "gpt-5.5",
    ]);
    assert_eq!(choose_default_model(&models), "claude-opus-5.5");
}

#[test]
fn choose_default_model_auto_promotes_unlisted_newer_opus() {
    let models = copilot_models(&["claude-opus-4.6", "claude-opus-5.5", "claude-opus-5.9"]);
    assert_eq!(choose_default_model(&models), "claude-opus-5.9");
}

#[test]
fn choose_default_model_realistic_catalog_no_longer_pins_opus_4_6() {
    // Shape of a real paid-tier /models response: the shipped fallback list,
    // newer flagships, and non-picker entries such as embeddings.
    let mut models = copilot_models(jcode_provider_copilot::FALLBACK_MODELS);
    models.extend(copilot_models(&[
        "claude-opus-4.8",
        "claude-opus-5.5",
        "gpt-5.6",
    ]));
    models.push(CopilotModelInfo {
        id: "claude-opus-9".to_string(),
        name: String::new(),
        vendor: String::new(),
        version: String::new(),
        model_picker_enabled: false,
        capabilities: Default::default(),
        supported_endpoints: Vec::new(),
    });
    let chosen = choose_default_model(&models);
    assert_ne!(
        chosen, "claude-opus-4.6",
        "regression: stale Opus 4.6 default"
    );
    assert_eq!(chosen, "claude-opus-5.5");
}

#[test]
fn choose_default_model_ignores_fast_and_cheap_variants() {
    let models = copilot_models(&[
        "claude-haiku-4.5",
        "claude-opus-4.6-fast",
        "claude-opus-4.8",
    ]);
    assert_eq!(choose_default_model(&models), "claude-opus-4.8");
}

#[test]
fn choose_default_model_without_opus() {
    let models = vec![CopilotModelInfo {
        id: "claude-sonnet-4.6".to_string(),
        name: String::new(),
        vendor: String::new(),
        version: String::new(),
        model_picker_enabled: false,
        supported_endpoints: Vec::new(),
        capabilities: Default::default(),
    }];
    assert_eq!(choose_default_model(&models), "claude-sonnet-4.6");
}

#[test]
fn choose_default_model_with_sonnet_4_only() {
    let models = vec![CopilotModelInfo {
        id: "claude-sonnet-4".to_string(),
        name: String::new(),
        vendor: String::new(),
        version: String::new(),
        model_picker_enabled: false,
        supported_endpoints: Vec::new(),
        capabilities: Default::default(),
    }];
    assert_eq!(choose_default_model(&models), "claude-sonnet-4");
}

#[test]
fn choose_default_model_empty_list() {
    let models: Vec<CopilotModelInfo> = vec![];
    assert_eq!(choose_default_model(&models), "claude-sonnet-4");
}

#[test]
fn copilot_account_type_display() {
    assert_eq!(CopilotAccountType::Individual.to_string(), "individual");
    assert_eq!(CopilotAccountType::Business.to_string(), "business");
    assert_eq!(CopilotAccountType::Enterprise.to_string(), "enterprise");
    assert_eq!(CopilotAccountType::Unknown.to_string(), "unknown");
}

#[test]
fn device_code_response_deserialize() -> Result<()> {
    let json = r#"{
            "device_code": "dc_1234",
            "user_code": "ABCD-1234",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5
        }"#;
    let resp: DeviceCodeResponse = serde_json::from_str(json)?;
    assert_eq!(resp.device_code, "dc_1234");
    assert_eq!(resp.user_code, "ABCD-1234");
    assert_eq!(resp.verification_uri, "https://github.com/login/device");
    assert_eq!(resp.expires_in, 900);
    assert_eq!(resp.interval, 5);
    Ok(())
}

#[test]
fn access_token_response_success() -> Result<()> {
    let json = r#"{
            "access_token": "gho_xxx123",
            "token_type": "bearer",
            "scope": "read:user"
        }"#;
    let resp: AccessTokenResponse = serde_json::from_str(json)?;
    assert_eq!(
        resp.access_token
            .ok_or_else(|| anyhow!("missing access token"))?,
        "gho_xxx123"
    );
    assert!(resp.error.is_none());
    Ok(())
}

#[test]
fn access_token_response_pending() -> Result<()> {
    let json = r#"{
            "error": "authorization_pending",
            "error_description": "The authorization request is still pending."
        }"#;
    let resp: AccessTokenResponse = serde_json::from_str(json)?;
    assert!(resp.access_token.is_none());
    assert_eq!(
        resp.error.ok_or_else(|| anyhow!("missing error"))?,
        "authorization_pending"
    );
    Ok(())
}

#[test]
fn access_token_response_expired() -> Result<()> {
    let json = r#"{
            "error": "expired_token",
            "error_description": "The device code has expired."
        }"#;
    let resp: AccessTokenResponse = serde_json::from_str(json)?;
    assert_eq!(
        resp.error.ok_or_else(|| anyhow!("missing error"))?,
        "expired_token"
    );
    Ok(())
}

#[test]
fn copilot_token_response_roundtrip() -> Result<()> {
    let resp = CopilotTokenResponse {
        token: "bearer_token_xxx".to_string(),
        expires_at: 1700000000,
    };
    let json = serde_json::to_string(&resp)?;
    let parsed: CopilotTokenResponse = serde_json::from_str(&json)?;
    assert_eq!(parsed.token, "bearer_token_xxx");
    assert_eq!(parsed.expires_at, 1700000000);
    Ok(())
}

#[test]
fn copilot_model_info_deserialize() -> Result<()> {
    let json = r#"{
            "id": "claude-sonnet-4",
            "name": "Claude Sonnet 4",
            "vendor": "anthropic",
            "version": "2025-01-01",
            "model_picker_enabled": true,
            "capabilities": {
                "type": "chat",
                "family": "claude-sonnet-4"
            }
        }"#;
    let model: CopilotModelInfo = serde_json::from_str(json)?;
    assert_eq!(model.id, "claude-sonnet-4");
    assert_eq!(model.vendor, "anthropic");
    assert!(model.model_picker_enabled);
    Ok(())
}

#[test]
fn copilot_model_info_minimal() -> Result<()> {
    let json = r#"{"id": "gpt-4o"}"#;
    let model: CopilotModelInfo = serde_json::from_str(json)?;
    assert_eq!(model.id, "gpt-4o");
    assert_eq!(model.name, "");
    assert!(!model.model_picker_enabled);
    Ok(())
}
