// Purpose: Test probe isolation, usage merges and model and effort changes.
// Invariants: A pending catalog probe cannot consume requested history. Failed switches cannot publish a successful change.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/catalog.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [test]

use super::*;

/// Attaching must volunteer the model identity: a client that has to know to
/// ask would show "unknown model" forever, which is what this fixes.
#[test]
fn attaching_probes_and_reports_the_model() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "create_session", "id": 7}));
    let Outbound::Legacy(catalog) = &out[2] else {
        panic!("expected a legacy catalog probe");
    };
    assert_eq!(catalog["type"], "get_model_catalog");
    let catalog_id = catalog["id"].as_u64().unwrap();

    // The daemon answers the probe with a `history`-shaped reply carrying no
    // messages. That must become an unsolicited model_info event, not a reply
    // to some client request that never asked for history.
    let frames = state.legacy_event_to_api(&json!({
        "type": "history", "id": catalog_id, "messages": [],
        "provider_name": "anthropic", "provider_model": "claude-sonnet-4-5",
    }));
    assert_eq!(frames.len(), 2);
    assert!(matches!(frames[1].event, ApiEvent::RuntimeInfo { .. }));
    assert_eq!(
        frames[0].reply_to, None,
        "the probe was not client-initiated"
    );
    match &frames[0].event {
        ApiEvent::ModelInfo {
            provider, model, ..
        } => {
            assert_eq!(provider.as_deref(), Some("anthropic"));
            assert_eq!(model.as_deref(), Some("claude-sonnet-4-5"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

/// A real `get_history` reply must still be a history reply after the probe has
/// been consumed, or the probe would swallow the client's own request.
#[test]
fn a_client_history_request_is_untouched_by_the_probe() {
    let mut state = BridgeState::default();
    let out = state.api_request_to_legacy(&json!({"req": "create_session", "id": 1}));
    let Outbound::Legacy(catalog) = &out[2] else {
        panic!("expected a catalog probe");
    };
    let catalog_id = catalog["id"].as_u64().unwrap();
    state.legacy_event_to_api(&json!({"type": "history", "id": catalog_id, "messages": []}));

    let out = state.api_request_to_legacy(&json!({"req": "get_history", "id": 9}));
    let Outbound::Legacy(request) = &out[0] else {
        panic!("expected a legacy history request");
    };
    let history_id = request["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({
        "type": "history", "id": history_id,
        "messages": [{"role": "user", "content": "hi"}],
    }));
    assert_eq!(frames[0].reply_to, Some(9));
    assert!(matches!(frames[0].event, ApiEvent::History { .. }));
}

/// Switching model mid-session must reach the client, or the caption goes stale
/// and confidently lies about which model answered.
#[test]
fn a_model_change_is_forwarded() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": 3,
        "model": "gpt-5.6", "provider_name": "openai",
    }));
    match &frames[0].event {
        ApiEvent::ModelInfo {
            provider, model, ..
        } => {
            assert_eq!(provider.as_deref(), Some("openai"));
            assert_eq!(model.as_deref(), Some("gpt-5.6"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

/// A failed model change must not be reported as the active model.
#[test]
fn a_failed_model_change_is_not_reported() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": 3, "model": "nope", "error": "no such model",
    }));
    assert!(frames.is_empty());
}

/// An auth change re-resolves the route, so the push must update the caption.
#[test]
fn an_available_models_push_updates_the_model() {
    let mut state = state_with_session();
    let frames = state.legacy_event_to_api(&json!({
        "type": "available_models_updated",
        "provider_name": "anthropic", "provider_model": "claude-opus-4-5",
        "available_models": ["claude-opus-4-5"],
    }));
    match &frames[0].event {
        ApiEvent::ModelInfo {
            session_id, model, ..
        } => {
            assert_eq!(session_id, "s1");
            assert_eq!(model.as_deref(), Some("claude-opus-4-5"));
        }
        other => panic!("unexpected: {other:?}"),
    }
}

// --- Capabilities added to close the API coverage gaps --------------------

/// The catalog arrives on attach, so a picker must open without a round trip.
#[test]
fn list_models_is_answered_from_the_cached_catalog() {
    let mut state = state_with_session();
    state.legacy_event_to_api(&json!({
        "type": "available_models_updated",
        "provider_model": "claude-opus-5",
        "available_models": ["claude-opus-5", "claude-fable-5"],
    }));

    let out = state.api_request_to_legacy(&json!({"id": 9, "req": "list_models"}));
    match &out[..] {
        [Outbound::Reply(frame)] => match &frame.event {
            ApiEvent::Models {
                models, current, ..
            } => {
                assert_eq!(models, &["claude-opus-5", "claude-fable-5"]);
                assert_eq!(current.as_deref(), Some("claude-opus-5"));
            }
            other => panic!("unexpected: {other:?}"),
        },
        other => panic!("expected one local reply, got {other:?}"),
    }
}

#[test]
fn model_usage_survives_catalogs_and_live_updates_without_a_round_trip() {
    let mut state = state_with_session();
    let mut route = json!({"model":"test-model","provider":"OpenAI","api_method":"openai-oauth",
        "available":true,"detail":"ready", "usage":{"count":2,"last_used_unix_secs":30,
        "tracking_started_unix_secs":10,"selection_count":5,"last_selected_unix_secs":9}});
    let catalog = json!({"type":"available_models_updated","provider_model":"test-model",
        "available_models":["test-model"],"available_model_routes":[route.clone()]});
    state.legacy_event_to_api(&catalog);
    route["usage"]["count"] = json!(3);
    route["usage"]["last_used_unix_secs"] = json!(40);
    let frames = state.legacy_event_to_api(&json!({"type":"model_usage_updated","route":route}));
    let ApiEvent::RuntimeInfo { routes, .. } = &frames[0].event else {
        panic!("usage must push runtime info");
    };
    assert_eq!(routes[0].usage.as_ref().unwrap().count, 3);
    // A pending catalog reply must not undo a newer usage delta.
    state.legacy_event_to_api(&catalog);
    let out = state.api_request_to_legacy(&json!({"id":88,"req":"get_runtime_info"}));
    let [Outbound::Reply(frame)] = &out[..] else {
        panic!("warm cache must answer locally");
    };
    let ApiEvent::RuntimeInfo { routes, .. } = &frame.event else {
        panic!("expected runtime info");
    };
    let usage = routes[0].usage.as_ref().unwrap();
    assert_eq!(usage.count, 3);
    assert_eq!(usage.last_used_unix_secs, Some(40));
    assert_eq!(usage.selection_count, 5);
    assert_eq!(usage.tracking_started_unix_secs, Some(10));
}

#[test]
fn model_usage_before_catalog_is_retained_and_legacy_routes_stay_optional() {
    let mut state = state_with_session();
    let route = json!({"model":"m","provider":"OpenAI","api_method":"openai-oauth",
        "available":true,"detail":"ready"});
    let mut update = route.clone();
    update["usage"] = json!({"count":1,"last_used_unix_secs":20,"tracking_started_unix_secs":10});
    state.legacy_event_to_api(&json!({"type":"model_usage_updated","route":update}));
    state.legacy_event_to_api(
        &json!({"type":"available_models_updated","available_models":["m"],
        "available_model_routes":[route.clone()]}),
    );
    assert_eq!(state.available_routes[0].usage.as_ref().unwrap().count, 1);
    let legacy: jcode_harness_api::ModelRouteInfo = serde_json::from_value(route).unwrap();
    assert_eq!(legacy.usage, None);
    assert!(serde_json::to_value(legacy).unwrap().get("usage").is_none());
    assert!(
        state
            .legacy_event_to_api(&json!({"type":"model_usage_updated","route":{"usage":"bad"}}))
            .is_empty()
    );
}

/// A client can ask before the catalog lands. Answering "no models" then would
/// be a lie that empties its picker, so the request waits for the real answer.
#[test]
fn list_models_before_the_catalog_asks_the_daemon() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"id": 9, "req": "list_models"}));
    match &out[..] {
        [Outbound::Legacy(value)] => assert_eq!(value["type"], "get_model_catalog"),
        other => panic!("expected a daemon round trip, got {other:?}"),
    }

    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => value["id"].as_u64().unwrap(),
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "history", "id": legacy_id, "session_id": "s1",
        "available_models": ["a", "b"], "provider_model": "a",
    }));
    match &frames[0].event {
        ApiEvent::Models { models, .. } => assert_eq!(models, &["a", "b"]),
        other => panic!("unexpected: {other:?}"),
    }
    assert_eq!(frames[0].reply_to, Some(9));
}

/// A switch must resolve the caller's request *and* tell every other client
/// watching the session that the model moved under them.
#[test]
fn a_requested_model_change_replies_and_broadcasts() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "id": 4, "req": "set_model", "model": "claude-fable-5",
    }));
    let legacy_id = match &out[..] {
        [Outbound::Legacy(value)] => {
            assert_eq!(value["type"], "set_model");
            assert_eq!(value["model"], "claude-fable-5");
            value["id"].as_u64().unwrap()
        }
        other => panic!("expected a daemon request, got {other:?}"),
    };

    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": legacy_id,
        "model": "claude-fable-5", "provider_name": "anthropic",
    }));
    assert_eq!(frames.len(), 2, "expected a reply and a broadcast");
    assert_eq!(frames[0].reply_to, Some(4));
    assert!(matches!(frames[0].event, ApiEvent::Ok));
    assert_eq!(frames[1].reply_to, None);
    assert!(matches!(frames[1].event, ApiEvent::ModelInfo { .. }));
    // The cache must follow, or a picker reopened after the switch is wrong.
    assert_eq!(state.current_model.as_deref(), Some("claude-fable-5"));
}

/// The daemon reports a rejected switch in-band, on a success-shaped event.
/// Reporting success there would leave the client's picker showing a model
/// the session is not using.
#[test]
fn a_rejected_model_change_fails_the_request() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "id": 4, "req": "set_model", "model": "nope",
    }));
    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => value["id"].as_u64().unwrap(),
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "model_changed", "id": legacy_id,
        "model": "nope", "error": "unknown model",
    }));
    match &frames[..] {
        [frame] => {
            assert_eq!(frame.reply_to, Some(4));
            match &frame.event {
                ApiEvent::Error { code, message } => {
                    assert_eq!(*code, ErrorCode::InvalidRequest);
                    assert_eq!(message, "unknown model");
                }
                other => panic!("unexpected: {other:?}"),
            }
        }
        other => panic!("expected one error reply, got {other:?}"),
    }
    assert_eq!(
        state.current_model, None,
        "a failed switch must not be cached"
    );
}

#[test]
fn an_empty_model_is_refused_locally() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({"id": 4, "req": "set_model", "model": ""}));
    match &out[..] {
        [Outbound::Reply(frame)] => {
            assert!(matches!(frame.event, ApiEvent::Error { .. }));
        }
        other => panic!("expected a local rejection, got {other:?}"),
    }
}

#[test]
fn reasoning_effort_reports_provider_refusal() {
    let mut state = state_with_session();
    let out = state.api_request_to_legacy(&json!({
        "id": 5, "req": "set_reasoning_effort", "effort": "max",
    }));
    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => {
            assert_eq!(value["effort"], "max");
            value["id"].as_u64().unwrap()
        }
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "reasoning_effort_changed", "id": legacy_id,
        "error": "provider does not support reasoning effort",
    }));
    assert_eq!(frames[0].reply_to, Some(5));
    assert!(matches!(frames[0].event, ApiEvent::Error { .. }));
}

/// An effort change is identity, like a model change: every attached client
/// needs to hear it, not only the requester. A change made by another client
/// (no pending request here) must still arrive as a `model_info` broadcast,
/// and the requester's own change gets the broadcast after its `Ok`.
#[test]
fn reasoning_effort_changes_are_broadcast_as_model_info() {
    let mut state = state_with_session();

    // Unsolicited change (another client's request id): broadcast only.
    let frames = state.legacy_event_to_api(&json!({
        "type": "reasoning_effort_changed", "id": 999, "effort": "high",
    }));
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].reply_to, None);
    match &frames[0].event {
        ApiEvent::ModelInfo {
            reasoning_effort, ..
        } => assert_eq!(reasoning_effort.as_deref(), Some("high")),
        other => panic!("expected model_info, got {other:?}"),
    }

    // The same effort again is not news: no broadcast.
    let frames = state.legacy_event_to_api(&json!({
        "type": "reasoning_effort_changed", "id": 999, "effort": "high",
    }));
    assert!(frames.is_empty(), "unchanged effort must not re-broadcast");

    // This client's own change: Ok reply first, then the broadcast.
    let out = state.api_request_to_legacy(&json!({
        "id": 7, "req": "set_reasoning_effort", "effort": "low",
    }));
    let legacy_id = match &out[0] {
        Outbound::Legacy(value) => value["id"].as_u64().unwrap(),
        _ => unreachable!(),
    };
    let frames = state.legacy_event_to_api(&json!({
        "type": "reasoning_effort_changed", "id": legacy_id, "effort": "low",
    }));
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].reply_to, Some(7));
    assert!(matches!(frames[0].event, ApiEvent::Ok));
    assert!(matches!(
        &frames[1].event,
        ApiEvent::ModelInfo { reasoning_effort, .. }
            if reasoning_effort.as_deref() == Some("low")
    ));
}
