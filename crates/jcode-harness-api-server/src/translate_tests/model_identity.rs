// Purpose: Check runtime information, route availability, account labels and reasoning effort across switches.
// Invariants: Explicit null clears cached identity and a provider change cannot inherit stale effort.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/model_identity.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

#[test]
fn runtime_info_reports_the_active_provider_and_complete_route_catalog() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({
        "type": "available_models_updated",
        "provider_name": "anthropic",
        "provider_model": "claude-sonnet",
        "reasoning_effort": "high",
        "resolved_credential": "oauth",
        "available_models": ["claude-sonnet", "gemini-pro"],
        "available_model_routes": [
            {
                "model": "claude-sonnet",
                "provider": "anthropic",
                "api_method": "messages",
                "available": true,
                "detail": "ready"
            },
            {
                "model": "gemini-pro",
                "provider": "gemini",
                "api_method": "generateContent",
                "available": false,
                "detail": "credential missing"
            }
        ]
    }));

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "get_runtime_info",
        "id": 4,
        "session_id": "s1"
    })));
    let ApiEvent::RuntimeInfo {
        session_id,
        provider,
        model,
        reasoning_effort,
        auth_method,
        routes,
        ..
    } = event
    else {
        panic!("expected runtime info, got {event:?}");
    };
    assert_eq!(session_id, "s1");
    assert_eq!(provider.as_deref(), Some("anthropic"));
    assert_eq!(model.as_deref(), Some("claude-sonnet"));
    assert_eq!(reasoning_effort.as_deref(), Some("high"));
    // The daemon's resolved credential travels with the identity, so a
    // client never has to guess it from a model that has both routes.
    assert_eq!(auth_method.as_deref(), Some("oauth"));
    assert_eq!(routes.len(), 2);
    assert_eq!(routes[1].provider, "gemini");
    assert!(!routes[1].available);
}

#[test]
fn an_empty_catalog_replaces_stale_models_and_is_cached() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({
        "type": "available_models_updated", "available_models": ["old-model"]
    }));
    let frames = state.legacy_event_to_api(&json!({
        "type": "available_models_updated", "available_models": [],
        "available_model_routes": []
    }));
    assert!(matches!(&frames[1].event, ApiEvent::RuntimeInfo { routes, .. } if routes.is_empty()));
    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "list_models", "id": 80, "session_id": "s1"
    })));
    assert!(matches!(event, ApiEvent::Models { models, .. } if models.is_empty()));
}

#[test]
fn runtime_info_waits_for_initial_catalog_and_propagates_errors() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "req": "get_runtime_info", "id": 81, "session_id": "s1"
    }));
    let Outbound::Legacy(probe) = &out[0] else {
        panic!("must fetch catalog");
    };
    assert_eq!(probe["type"], "get_model_catalog");
    let frames = state.legacy_event_to_api(&json!({
        "type": "error", "id": probe["id"], "message": "catalog unavailable"
    }));
    assert_eq!(frames[0].reply_to, Some(81));
    assert!(matches!(frames[0].event, ApiEvent::Error { .. }));

    let out = state.api_request_to_legacy(&json!({
        "req": "get_runtime_info", "id": 82, "session_id": "s1"
    }));
    let Outbound::Legacy(probe) = &out[0] else {
        panic!("must retry catalog");
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "history", "id": probe["id"], "provider_model": "ready-model",
        "available_models": ["ready-model"], "messages": []
    }));
    assert_eq!(frames[0].reply_to, Some(82));
    assert!(
        matches!(&frames[0].event, ApiEvent::RuntimeInfo { model, .. }
        if model.as_deref() == Some("ready-model"))
    );
}

#[test]
fn route_availability_changes_are_broadcast_without_polling() {
    let mut state = state_with_session();
    for available in [true, false] {
        let frames = state.legacy_event_to_api(&json!({
            "type": "available_models_updated", "provider_model": "model",
            "available_models": ["model"],
            "available_model_routes": [{
                "model": "model", "provider": "provider", "api_method": "api",
                "available": available, "detail": "status"
            }]
        }));
        assert_eq!(frames[1].reply_to, None);
        assert!(
            matches!(&frames[1].event, ApiEvent::RuntimeInfo { routes, .. }
            if routes.len() == 1 && routes[0].available == available)
        );
    }
}

#[test]
fn reattaching_does_not_reuse_the_previous_sessions_catalog() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({
        "type": "available_models_updated", "provider_model": "old-model",
        "reasoning_effort": "high", "available_models": ["old-model"]
    }));
    let out = state.api_request_to_legacy(&json!({
        "req": "attach_session", "id": 83, "session_id": "s2"
    }));
    let Outbound::Legacy(request) = &out[1] else {
        panic!("state request");
    };
    state.legacy_event_to_api(&json!({
        "type": "state", "id": request["id"], "session_id": "s2"
    }));
    assert!(state.available_models.is_empty());
    assert!(state.current_model.is_none());
    assert!(state.current_effort.is_none());
    let out = state.api_request_to_legacy(&json!({
        "req": "get_runtime_info", "id": 84, "session_id": "s2"
    }));
    assert!(matches!(&out[0], Outbound::Legacy(request) if request["type"] == "get_model_catalog"));
}

#[test]
fn explicit_null_effort_clears_cached_identity() {
    let mut state = state_with_session();
    state.note_models(&json!({"reasoning_effort": "high"}));
    state.note_models(&json!({"reasoning_effort": null}));
    assert!(state.current_effort.is_none());
}

#[test]
fn switching_provider_does_not_reuse_the_previous_providers_effort() {
    for event in [
        json!({"type": "model_changed", "id": 99, "provider_name": "second", "model": "new"}),
        json!({"type": "available_models_updated", "provider_name": "second", "provider_model": "new"}),
    ] {
        let mut state = state_with_session();
        state.note_models(&json!({"provider_name": "first", "reasoning_effort": "high"}));
        let frames = state.legacy_event_to_api(&event);
        assert!(matches!(
            &frames[0].event,
            ApiEvent::ModelInfo {
                reasoning_effort: None,
                ..
            }
        ));
        assert!(state.current_effort.is_none());
    }
}

#[test]
fn model_change_without_provider_preserves_known_provider() {
    let mut state = state_with_session();
    state.note_models(&json!({"provider_name": "known", "reasoning_effort": "high"}));
    let frames =
        state.legacy_event_to_api(&json!({"type": "model_changed", "id": 99, "model": "new"}));
    assert!(
        matches!(&frames[0].event, ApiEvent::ModelInfo { provider, reasoning_effort, .. }
        if provider.as_deref() == Some("known") && reasoning_effort.as_deref() == Some("high"))
    );
}

/// A successful change that leaves no effort must clear the cache, or later
/// identity events would keep advertising the old level.
#[test]
fn a_successful_change_to_no_effort_clears_the_cached_effort() {
    let mut state = state_with_session();
    state.note_models(&json!({"reasoning_effort": "high"}));
    let frames = state.legacy_event_to_api(&json!({
        "type": "reasoning_effort_changed", "id": 999,
    }));
    assert!(state.current_effort.is_none());
    assert!(matches!(
        &frames[0].event,
        ApiEvent::ModelInfo {
            reasoning_effort: None,
            ..
        }
    ));
}

/// A model switch can clear or change the effort (the new model may not
/// advertise the old level). The daemon now reports it on `model_changed`,
/// and the broadcast identity must follow it instead of the stale cache.
#[test]
fn model_change_reports_the_effort_the_new_model_runs_with() {
    let mut state = state_with_session();
    state.note_models(&json!({"provider_name": "known", "reasoning_effort": "max"}));
    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": 99, "model": "new", "reasoning_effort": "high",
    }));
    assert!(
        matches!(&frames[0].event, ApiEvent::ModelInfo { reasoning_effort, .. }
        if reasoning_effort.as_deref() == Some("high"))
    );

    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": 99, "model": "plain", "reasoning_effort": null,
    }));
    assert!(matches!(
        &frames[0].event,
        ApiEvent::ModelInfo {
            reasoning_effort: None,
            ..
        }
    ));
    assert!(state.current_effort.is_none());
}

#[test]
fn account_label_follows_the_daemons_routed_account() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": 99, "model": "m",
        "provider_oauth_account_label": "work",
    }));
    assert!(
        matches!(&frames[0].event, ApiEvent::ModelInfo { account_label, .. }
        if account_label.as_deref() == Some("work"))
    );
    assert!(
        matches!(state.runtime_info(), ApiEvent::RuntimeInfo { account_label, .. }
        if account_label.as_deref() == Some("work"))
    );

    let frames =
        state.legacy_event_to_api(&json!({"type": "model_changed", "id": 99, "model": "m2"}));
    assert!(
        matches!(&frames[0].event, ApiEvent::ModelInfo { account_label, .. }
        if account_label.as_deref() == Some("work"))
    );

    state.note_models(&json!({"provider_oauth_account_label": null}));
    assert!(state.current_account.is_none());
}
