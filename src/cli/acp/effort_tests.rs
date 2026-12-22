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
fn model_list_carries_each_models_levels_and_only_a_known_default() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().canonicalize().unwrap();
    std::fs::write(
        dir.join("config.toml"),
        r#"[provider]
openai_reasoning_effort = "low"
[providers.gateway]
base_url = "https://gateway.example.test/v1"
[[providers.gateway.models]]
id = "saved-default"
reasoning_efforts = ["low", "high"]
reasoning_effort = "high"
[[providers.gateway.models]]
id = "no-saved-default"
reasoning_efforts = ["low", "high"]
[[providers.gateway.models]]
id = "saved-level-not-offered"
reasoning_efforts = ["low", "high"]
reasoning_effort = "xhigh"
[[providers.gateway.models]]
id = "no-levels"
reasoning = false
"#,
    )
    .unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(dir);
    let gateway = ("gateway", "openai-compatible:gateway");
    let cases = [
        (
            "claude-opus-5-6",
            ("Claude Code (work)", "claude-code:work"),
            json!("medium"),
        ),
        ("gpt-6.3-astra", ("OpenAI", "openai-oauth"), json!("low")),
        ("saved-default", gateway, json!("high")),
        ("no-saved-default", gateway, Value::Null),
        ("saved-level-not-offered", gateway, Value::Null),
        ("no-levels", gateway, Value::Null),
    ];
    let routes: Vec<crate::provider::ModelRoute> = cases
        .iter()
        .map(|(model, (provider, api_method), _)| {
            serde_json::from_value(json!({
                "model": model, "provider": provider, "api_method": api_method,
                "available": true, "detail": "",
            }))
            .unwrap()
        })
        .collect();
    let state = SessionUiState {
        provider_name: Some("gateway".into()),
        model: Some("no-levels".into()),
        available_model_routes: routes.clone(),
        ..Default::default()
    };
    let models = session_models(&state).unwrap();
    let listed = models["availableModels"].as_array().unwrap();
    assert_eq!(listed.len(), routes.len());
    for ((listed, route), (model, _, default)) in listed.iter().zip(&routes).zip(&cases) {
        let efforts = available_efforts(&SessionUiState {
            selected_route: Some(crate::provider::RouteSelection::from_model_route(route)),
            ..Default::default()
        });
        assert_eq!(efforts.is_empty(), *model == "no-levels", "{model}");
        let levels: Vec<_> = efforts
            .iter()
            .map(|level| json!({ "value": level }))
            .collect();
        assert_eq!(
            listed["_meta"],
            json!({
                "supportsReasoningEffort": !efforts.is_empty(),
                "reasoningEfforts": levels,
                "reasoningEffort": default,
            }),
            "{model}"
        );
    }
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
