// Purpose: Check model options, provider routes and the effort list.
// Invariants: An ambiguous model never guesses its provider.
// Outbound module/file tree:
// src/cli/acp/tests/model_catalog.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: serde_json [test]
// ├── external: tokio [test]
// └── src/cli/acp/tests.rs
use super::*;

#[test]
fn config_options_include_model_selector_and_effort_ladder() {
    let state = SessionUiState {
        provider_name: Some("openai".to_string()),
        model: Some("gpt-5.2".to_string()),
        available_models: vec!["gpt-5.2".to_string(), "gpt-5.2-codex".to_string()],
        reasoning_effort: Some("high".to_string()),
        ..Default::default()
    };
    let options = session_config_options(&state);
    assert_eq!(options.len(), 2);

    let model = &options[0];
    assert_eq!(model["id"], CONFIG_ID_MODEL);
    assert_eq!(model["category"], "model");
    assert_eq!(model["type"], "select");
    assert_eq!(model["currentValue"], "gpt-5.2");
    assert_eq!(model["options"].as_array().unwrap().len(), 2);

    let effort = &options[1];
    assert_eq!(effort["id"], CONFIG_ID_EFFORT);
    assert_eq!(effort["category"], "thought_level");
    assert_eq!(effort["currentValue"], "high");
    let effort_values: Vec<&str> = effort["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["value"].as_str().unwrap())
        .collect();
    assert!(effort_values.contains(&"medium"));
    assert!(
        !effort_values.iter().any(|value| value.starts_with("swarm")),
        "swarm sentinels are TUI-only and must not leak over ACP: {effort_values:?}"
    );
}

#[test]
fn route_catalog_distinguishes_duplicate_models_by_provider() {
    let routes = ["OpenAI", "Other Gateway"].map(|provider| {
        serde_json::from_value::<crate::provider::ModelRoute>(json!({
            "model": "shared-model", "provider": provider,
            "api_method": "openai-compatible", "available": true, "detail": ""
        }))
        .unwrap()
    });
    let state = SessionUiState {
        provider_name: Some("OpenAI".into()),
        model: Some("shared-model".into()),
        available_models: vec!["shared-model".into()],
        available_model_routes: routes.to_vec(),
        ..Default::default()
    };
    let models = session_models(&state).unwrap();
    let choices = models["availableModels"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    assert_ne!(choices[0]["modelId"], choices[1]["modelId"]);
    assert!(choices[0]["name"].as_str().unwrap().contains("OpenAI"));
    assert!(
        choices[1]["name"]
            .as_str()
            .unwrap()
            .contains("Other Gateway")
    );
    assert_eq!(models["currentModelId"], choices[0]["modelId"]);
    assert_eq!(
        session_config_options(&state)[0]["currentValue"],
        models["currentModelId"]
    );
    for (choice, route) in choices.iter().zip(&routes) {
        let id = choice["modelId"].as_str().unwrap();
        assert!(id.len() <= 128);
        let Request::SetRoute {
            id: request_id,
            selection,
            automatic_failover,
        } = state.model_request(42, id).unwrap()
        else {
            panic!("expected exact route")
        };
        assert_eq!(request_id, 42);
        assert!(!automatic_failover);
        assert_eq!(
            selection,
            crate::provider::RouteSelection::from_model_route(route)
        );
    }
    let mut refreshed = state.clone();
    refreshed.available_model_routes.reverse();
    refreshed.available_model_routes[0].detail = "updated quota".into();
    assert_eq!(
        session_models(&refreshed).unwrap()["availableModels"][0]["modelId"],
        choices[1]["modelId"]
    );
    assert!(state.model_request(1, "jcode-route:unknown").is_err());
    assert!(
        matches!(state.model_request(1, "legacy-model").unwrap(), Request::SetModel { model, .. } if model == "legacy-model")
    );
}

#[tokio::test]
async fn route_switch_preserves_selection_on_daemon_failure() {
    let routes: Vec<crate::provider::ModelRoute> = ["first", "second"]
        .map(|provider| {
            serde_json::from_value(json!({ "model": "shared", "provider": provider,
            "api_method": "openai-compatible", "available": true, "detail": "" }))
            .unwrap()
        })
        .to_vec();
    let initial = SessionUiState::from_history_fields(
        Some("first".into()),
        Some("shared".into()),
        vec!["shared".into()],
        routes.clone(),
        None,
    );
    let choices = initial.model_choices();
    let target = choices[1].0.clone();
    let (client, server) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("test".into(), reader, writer, 1).with_ui_state(initial);
    let expected = crate::provider::RouteSelection::from_model_route(&routes[1]);
    let daemon = tokio::spawn(async move {
        let (reader, mut writer) = server.into_split();
        let mut reader = BufReader::new(reader);
        for (id, error) in [
            (1, None),
            (2, Some("route unavailable")),
            (3, Some("rejected")),
        ] {
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            assert!(
                matches!(request, Request::SetRoute { selection, automatic_failover: false, .. } if selection == expected)
            );
            let event = if id == 3 {
                json!({"type": "error", "id": id, "message": error.unwrap()})
            } else {
                json!({"type": "model_changed", "id": id, "model": "shared",
                    "provider_name": "second", "error": error, "reasoning_effort": null})
            };
            writer
                .write_all(format!("{event}\n").as_bytes())
                .await
                .unwrap();
        }
    });
    set_session_model(&session, 1, &target, false)
        .await
        .unwrap();
    let selected = session_config_options(&*session.ui_state.lock().await);
    assert_eq!(selected[0]["currentValue"], target);
    assert!(
        set_session_model(&session, 2, &target, false)
            .await
            .is_err()
    );
    assert_eq!(
        session_config_options(&*session.ui_state.lock().await),
        selected
    );
    assert!(
        set_session_model(&session, 3, &target, false)
            .await
            .is_err()
    );
    assert_eq!(
        session_config_options(&*session.ui_state.lock().await),
        selected
    );
    daemon.await.unwrap();
}

#[test]
fn route_catalog_restore_and_push_do_not_guess_ambiguous_runtime() {
    let routes: Vec<crate::provider::ModelRoute> = ["openai-oauth", "openai-api"]
        .map(|method| {
            serde_json::from_value(json!({ "model": "shared", "provider": "OpenAI",
            "api_method": method, "available": true, "detail": "" }))
            .unwrap()
        })
        .to_vec();
    let mut state = SessionUiState::from_history_fields(
        Some("OpenAI".into()),
        Some("shared".into()),
        vec!["shared".into()],
        routes.clone(),
        None,
    );
    let choices = state.model_choices();
    assert_eq!(state.current_model_id().as_deref(), Some("shared"));
    assert_eq!(choices.len(), 3);
    assert_ne!(choices[1].0, choices[2].0);
    let pinned = crate::provider::RouteSelection::from_model_route(&routes[1]);
    state.model = Some(pinned.routed_model_spec());
    let pinned_id = state.current_model_id().unwrap();
    assert_eq!(pinned_id, choices[2].0);
    state.selected_route = Some(pinned);
    let mut unavailable = routes.clone();
    unavailable[0].available = false;
    let event = ServerEvent::AvailableModelsUpdated {
        provider_name: None,
        provider_model: None,
        available_models: vec!["shared".into()],
        available_model_routes: unavailable,
    };
    assert!(state.apply_model_event(&event));
    assert_eq!(state.current_model_id().unwrap(), pinned_id);
    assert_eq!(state.model_choices().len(), 1);
    assert!(state.model_request(1, &choices[1].0).is_err());
    let changed: ServerEvent = serde_json::from_value(json!({
        "type": "model_changed", "id": 99, "model": "shared", "provider_name": "OpenAI",
        "reasoning_effort": null
    }))
    .unwrap();
    assert!(state.apply_model_event(&changed));
    assert!(state.selected_route.is_none());
    assert_eq!(state.current_model_id().as_deref(), Some("shared"));
    apply_model_catalog(
        &mut state,
        Some("OpenAI".into()),
        Some("shared".into()),
        vec!["shared".into()],
        vec![routes[1].clone()],
        None,
    );
    assert_eq!(state.current_model_id().unwrap(), pinned_id);
    // A names-only catalog is an oversized broadcast with its routes stripped.
    apply_model_catalog(
        &mut state,
        None,
        None,
        vec!["shared".into()],
        Vec::new(),
        None,
    );
    assert_eq!(state.current_model_id().unwrap(), pinned_id);
    assert!(state.model_choices().iter().any(|(id, _)| id == &pinned_id));
    apply_model_catalog(
        &mut state,
        Some("Anthropic".into()),
        None,
        vec!["shared".into()],
        Vec::new(),
        None,
    );
    assert_eq!(state.current_model_id().as_deref(), Some("shared"));
    assert!(matches!(
        state.model_request(1, "shared").unwrap(),
        Request::SetModel { .. }
    ));
}

#[test]
fn config_options_current_model_prepended_when_not_listed() {
    let state = SessionUiState {
        provider_name: Some("anthropic".to_string()),
        model: Some("claude-opus-4-6".to_string()),
        available_models: vec!["claude-sonnet-4-5".to_string()],
        reasoning_effort: None,
        ..Default::default()
    };
    let options = session_config_options(&state);
    let model_values: Vec<&str> = options[0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["value"].as_str().unwrap())
        .collect();
    assert_eq!(model_values[0], "claude-opus-4-6");
    assert!(model_values.contains(&"claude-sonnet-4-5"));
}

#[test]
fn legacy_models_catalog_is_emitted_alongside_config_options() {
    let state = SessionUiState {
        provider_name: Some("deepseek".to_string()),
        model: Some("deepseek-v4-flash".to_string()),
        available_models: vec!["deepseek-v4-pro".to_string()],
        reasoning_effort: Some("high".to_string()),
        ..Default::default()
    };
    let mut result = json!({"sessionId": "s1"});
    insert_session_configuration(&mut result, &state);

    assert!(result["configOptions"].is_array());
    assert_eq!(result["models"]["currentModelId"], "deepseek-v4-flash");
    let ids: Vec<&str> = result["models"]["availableModels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| model["modelId"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["deepseek-v4-flash", "deepseek-v4-pro"]);
}

#[test]
fn model_catalog_refreshes_available_models_without_erasing_missing_state() {
    let mut state = SessionUiState {
        provider_name: Some("opencode-openference".to_string()),
        model: Some("GLM-5.3".to_string()),
        available_models: vec!["GLM-5.3".to_string()],
        reasoning_effort: Some("high".to_string()),
        ..Default::default()
    };

    apply_model_catalog(
        &mut state,
        None,
        None,
        vec!["GLM-5.3".to_string(), "GLM-5.2".to_string()],
        Vec::new(),
        None,
    );

    assert_eq!(state.provider_name.as_deref(), Some("opencode-openference"));
    assert_eq!(state.model.as_deref(), Some("GLM-5.3"));
    assert_eq!(state.available_models, ["GLM-5.3", "GLM-5.2"]);
    assert_eq!(state.reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn config_options_empty_without_model_state() {
    let options = session_config_options(&SessionUiState::default());
    assert!(options.is_empty());
}

#[test]
fn context_limit_falls_back_to_default_for_unknown_models() {
    let state = SessionUiState {
        provider_name: Some("mystery".to_string()),
        model: Some("mystery-model-9000".to_string()),
        available_models: Vec::new(),
        reasoning_effort: None,
        ..Default::default()
    };
    assert_eq!(
        state.context_limit(),
        crate::provider::DEFAULT_CONTEXT_LIMIT as u64
    );
}

#[test]
fn bound_gateway_model_round_trips_as_a_route() {
    let literal = "team:future-777";
    let route = |model: &str| {
        serde_json::from_value::<crate::provider::ModelRoute>(json!({
            "model": model, "provider": "team", "api_method": "openai-compatible:team",
            "available": true, "detail": ""
        }))
        .unwrap()
    };
    let mut state = SessionUiState {
        provider_name: Some("team".into()),
        model: Some(literal.into()),
        available_model_routes: vec![route("future-777"), route(literal)],
        ..Default::default()
    };
    let id = state.current_model_id().unwrap();
    let Request::SetRoute { selection, .. } = state.model_request(1, &id).unwrap() else {
        panic!("literal model was advertised as a selector: {id}");
    };
    assert_eq!(selection.routed_model_spec(), "team:team:future-777");
    // A daemon can call every Anthropic-compatible profile "Claude".
    state.provider_name = Some("Claude".into());
    assert_eq!(state.current_model_id(), None);
    subscriptions::apply_catalog(
        &mut state,
        serde_json::from_value(json!({
            "type":"history", "id":1, "session_id":"fixture", "messages":[],
            "provider_name":"Claude", "provider_model":literal, "gateway_route":selection
        }))
        .unwrap(),
    );
    assert_eq!(state.current_model_id().unwrap(), id);
    let other = crate::provider::RouteSelection::from_model_route(&state.available_model_routes[0]);
    let other_id = state.model_choices()[0].0.clone();
    assert_ne!(other_id, id);
    state.pending_routes.insert(
        2,
        PendingRoute {
            value: other_id.clone(),
            requested: Some(other.clone()),
        },
    );
    assert_eq!(state.current_model_id().unwrap(), other_id);
    state.pending_routes.remove(&2);
    assert_eq!(state.current_model_id().unwrap(), id);
    let mut restarted = state.clone();
    restarted.select_route(Some(other));
    restarted.inherit_route(&state);
    assert_eq!(restarted.current_model_id().unwrap(), other_id);
    assert!(matches!(
        state.model_request(3, literal).unwrap(),
        Request::SetModel { .. }
    ));
    state.available_model_routes[1].available = false;
    assert!(state.model_request(2, &id).is_err());
}
