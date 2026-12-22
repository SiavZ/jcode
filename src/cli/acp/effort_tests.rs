//! Purpose: Regression tests for ACP reasoning-effort reporting (#2127).

use super::*;

fn effort_option(state: &SessionUiState) -> Value {
    session_config_options(state)
        .into_iter()
        .find(|option| option["id"] == CONFIG_ID_EFFORT)
        .expect("model with an effort ladder exposes reasoning_effort")
}

#[test]
fn auth_never_again_acp_efforts_follow_the_profile_for_shared_models() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().canonicalize().unwrap();
    std::fs::write(
        dir.join("config.toml"),
        r#"[providers.gateway]
base_url = "https://gateway.example.test/v1"
[[providers.gateway.models]]
id = "gpt-6.3-astra"
reasoning_efforts = ["low", "xhigh"]
"#,
    )
    .unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(dir);
    let mut state = SessionUiState {
        provider_name: Some("gateway".into()),
        model: Some("gpt-6.3-astra".into()),
        reasoning_effort: Some("xhigh".into()),
        ..Default::default()
    };
    assert_eq!(available_efforts(&state), ["low", "xhigh"]);
    assert_eq!(effort_option(&state)["currentValue"], "xhigh");
    state.provider_name = Some("OpenAI".into());
    assert!(available_efforts(&state).contains(&"persistent"));
}

#[test]
fn model_list_carries_the_levels_each_model_reports_once_selected() {
    let routes: Vec<crate::provider::ModelRoute> = [
        ("claude-opus-5-6", "Claude Code (work)", "claude-code:work"),
        (
            "deepseek-v4.1-flash",
            "gateway",
            "openai-compatible:gateway",
        ),
        ("qwen3.6-27b", "gateway", "openai-compatible:gateway"),
    ]
    .into_iter()
    .map(|(model, provider, api_method)| {
        serde_json::from_value(json!({
            "model": model, "provider": provider, "api_method": api_method,
            "available": true, "detail": "",
        }))
        .unwrap()
    })
    .collect();
    let state = SessionUiState {
        provider_name: Some("gateway".into()),
        model: Some("qwen3.6-27b".into()),
        available_model_routes: routes.clone(),
        ..Default::default()
    };
    let models = session_models(&state).unwrap();
    let listed = models["availableModels"].as_array().unwrap();
    assert_eq!(listed.len(), routes.len());
    for (listed, route) in listed.iter().zip(&routes) {
        let selected = SessionUiState {
            provider_name: Some(route.provider.clone()),
            model: Some(route.model.clone()),
            selected_route: Some(crate::provider::RouteSelection::from_model_route(route)),
            ..Default::default()
        };
        let efforts = available_efforts(&selected);
        let meta = &listed["_meta"];
        let values: Vec<_> = meta["reasoningEfforts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|level| level["value"].as_str().unwrap())
            .collect();
        assert_eq!(values, efforts, "{}", route.model);
        assert_eq!(meta["supportsReasoningEffort"], json!(!efforts.is_empty()));
        assert_eq!(
            meta["reasoningEffort"],
            json!(effective_effort(&selected, &efforts))
        );
    }
    assert_eq!(listed[0]["_meta"]["reasoningEffort"], "medium");
    assert_eq!(listed[1]["_meta"]["reasoningEffort"], "high");
    assert_eq!(listed[2]["_meta"]["supportsReasoningEffort"], false);
}

#[test]
fn unset_deepseek_effort_reports_provider_default_not_medium() {
    let state = SessionUiState {
        provider_name: Some("OpenCode Go".to_string()),
        model: Some("opencode-go:deepseek-v4.1-flash".to_string()),
        available_models: Vec::new(),
        reasoning_effort: None,
        ..Default::default()
    };
    assert_eq!(effort_option(&state)["currentValue"], "high");
}

#[test]
fn explicit_effort_wins_over_provider_default() {
    let state = SessionUiState {
        provider_name: Some("deepseek".to_string()),
        model: Some("deepseek-v4-flash".to_string()),
        available_models: Vec::new(),
        reasoning_effort: Some("low".to_string()),
        ..Default::default()
    };
    assert_eq!(effort_option(&state)["currentValue"], "low");
}

#[test]
fn unset_openai_effort_reports_medium_default() {
    let state = SessionUiState {
        provider_name: Some("openai".to_string()),
        model: Some("gpt-5.4".to_string()),
        available_models: Vec::new(),
        reasoning_effort: None,
        ..Default::default()
    };
    assert_eq!(effort_option(&state)["currentValue"], "medium");
}

#[cfg(unix)]
#[tokio::test]
async fn model_changed_effort_replaces_previous_models_effort() {
    let (client, server) = tokio::net::UnixStream::pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("s1".to_string(), reader, writer, 1);
    *session.ui_state.lock().await = SessionUiState {
        provider_name: Some("openai".to_string()),
        model: Some("gpt-5.4".to_string()),
        available_models: Vec::new(),
        reasoning_effort: Some("low".to_string()),
        ..Default::default()
    };

    let (_server_reader, mut server_writer) = server.into_split();
    // A current daemon always serializes `reasoning_effort`; `null` means the
    // switch cleared the previous model's explicit effort.
    let event = json!({
        "type": "model_changed",
        "id": 7,
        "model": "opencode-go:deepseek-v4.1-flash",
        "provider_name": "OpenCode Go",
        "reasoning_effort": null,
    });
    server_writer
        .write_all(format!("{event}\n").as_bytes())
        .await
        .unwrap();

    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        wait_for_model_changed(&session, 7),
    )
    .await
    .expect("model_changed should be consumed")
    .expect("model switch succeeds");

    let state = session.ui_state.lock().await.clone();
    assert_eq!(state.reasoning_effort, None, "stale `low` must be cleared");
    assert_eq!(
        effort_option(&state)["currentValue"],
        "high",
        "cleared effort reports the new model's provider default"
    );
}
