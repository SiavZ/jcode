// Purpose: Test history display, model selection and message validation for mobile conversations.
// Invariants: A message never accepts arbitrary context and an error never repeats the input.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/mobile/tests/messages.rs
// ├── crates/jcode-serverless/src/gateway/mobile.rs
// ├── crates/jcode-serverless/src/gateway/mobile/tests.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn native_history_restores_cards_media_and_filtered_peek_ordinals_without_internal_context() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    let id = client.create();
    let image = json!({"type":"image", "media_type":"image/png", "data":"AQID"});
    let text = |s| json!({"type":"text", "text":s});
    let history = json!([
        {"role":"user","content":[text("before"),image]},
        {"role":"assistant","content":[text("first")]},
        {"role":"user","content":[text("<system-reminder>private") ]},
        {"role":"user","display_role":"system","content":[text("private")]},
        {"role":"user","content":[image,text("look<system-reminder>private")]},
        {"role":"assistant","content":[{"type":"reasoning_trace", "text":"private"},
            {"type":"tool_use", "id":"x", "name":"read", "input":{"path":"a"}, "thought_signature":"private"}]},
        {"role":"user","content":[{"type":"tool_result", "tool_use_id":"x", "content":"shown"},image,text("[Attached image associated with the preceding tool result: private]")]},
        {"role":"assistant","content":[{"type":"anthropic_thinking", "thinking":"private", "signature":"private"}, text("done")]}
    ]);
    client.save(&id, json!({"turns":[{"prompt":"before", "response":"first"}, {"prompt":"look", "response":"done"}],
        "context":{"system":"private", "history":history, "inference_binding":"private"}, "relay_history":[text("private")], "last_turn_id":"private"}));
    let event = client.event(json!({"req":"get_history", "session_id":id}));
    assert!(!event.to_string().contains("private"));
    assert_eq!(event["messages"].as_array().unwrap().len(), 5);
    assert_eq!(event["messages"][2]["content"], "look");
    assert_eq!(
        event["messages"][3],
        json!({"role":"tool", "tool":{"id":"x", "name":"read", "input":{"path":"a"}}, "content":"shown"})
    );
    assert_eq!(event["images"][1]["anchor"]["ordinal"], 1);
    assert_eq!(
        event["images"][2]["anchor"],
        json!({"kind":"tool_call", "id":"x"})
    );
    let peek = client.event(json!({"req":"peek_session", "session_id":id, "limit":3}));
    assert_eq!(peek["images"].as_array().unwrap().len(), 2);
    assert_eq!(peek["images"][0]["anchor"]["ordinal"], 0);
    assert_eq!(peek["images"][1]["history_message_index"], 2);
    let fork = client.event(json!({"req":"fork_session", "session_id":id}));
    assert_eq!(fork["ev"], "session_forked");
    let child = fork["session"]["session_id"].as_str().unwrap();
    assert_ne!(child, id);
    let cloned = client.event(json!({"req":"get_history", "session_id":child}));
    assert_eq!(cloned["messages"], event["messages"]);
    let cloned = client
        .ctx
        .store()
        .read_scoped(format!("sessions/{child}.json"))
        .unwrap();
    let cloned: Value = serde_json::from_slice(&cloned).unwrap();
    assert!(cloned.get("last_turn_id").is_none());
    assert!(cloned["context"]["system"].is_null());
    assert!(cloned["context"]["inference_binding"].is_null());
}

#[test]
fn model_selection_only_accepts_discovered_cloud_routes_and_scopes_native_turns() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    let dir = "/home/jcode/Project A";
    let session = client.event(json!({"req":"create_session", "working_dir":dir}));
    let id = session["session"]["session_id"].as_str().unwrap();
    let models = client.event(json!({"req":"list_models", "session_id":id}));
    assert_eq!(
        models["models"],
        json!(["anthropic:claude-sonnet-4-6", "openai:gpt-6"])
    );
    let select = |model| client.request(json!({"req":"set_model", "session_id":id, "model":model}));
    for bad in [
        "gpt-6",
        "openai:disabled",
        "openai:other",
        "openai-oauth:gpt-6",
        "worker:gpt-6",
        "anthropic:gpt-6",
    ] {
        assert!(select(bad).is_err());
    }
    assert_eq!(select("openai:gpt-6").unwrap()["provider"], "openai");
    let effort = |value| {
        client.request(json!({"req":"set_reasoning_effort", "session_id":id, "effort":value}))
    };
    assert!(effort("swarm").is_err());
    assert!(effort("bad").is_err());
    assert!(effort("high").is_ok());
    let info = client
        .request(json!({"req":"get_runtime_info", "session_id":id}))
        .unwrap();
    assert_eq!(info["provider"], "openai");
    assert_eq!(info["event"]["provider"], "serverless");
    assert_eq!(info["event"]["reasoning_effort"], "high");
    assert_eq!(info["event"]["model"], "gpt-6");
    assert_eq!(
        info["event"]["routes"][1]["api_method"],
        "serverless:openai"
    );
    let input = serde_json::from_value::<ApiRequest>(json!({
        "req":"send_message", "session_id":id, "content":"hello",
        "images":[["image/png", "AQID"], ["video/mp4", "AAAAGGZ0eXBpc29tAAAAAGlzb21tcDQy"]],
        "context":{"system":"ignored", "history":["ignored"], "worker_owns_loop":true}, "provider":"worker"
    })).unwrap();
    assert!(prepare_turn(&client.ctx, "anthropic", input.clone()).is_err());
    let (submitted, turn, directory) = prepare_turn(&client.ctx, "openai", input).unwrap();
    assert_eq!(submitted, id);
    assert_eq!(turn.prompt, "hello");
    assert_eq!(directory.as_deref(), Some(dir));
    assert_eq!(turn.provider, "openai");
    let ctx = turn.context.unwrap();
    assert!(ctx.system.is_none() && ctx.history.is_empty() && ctx.inference_binding.is_none());
    assert!(
        !ctx.worker_owns_loop && !ctx.worker_handles_tools && ctx.submitting_client_env.is_none()
    );
    assert!(ctx.allow_account_failover);
    assert_eq!(ctx.allow_model_fallback, Some(false));
    assert_eq!(
        ctx.route,
        Some(TurnRoute {
            model: "gpt-6".into(),
            api_method: None
        })
    );
    assert_eq!(ctx.reasoning_effort.as_deref(), Some("high"));
    let current = ctx.current_message.unwrap();
    assert_eq!(current["role"], "user");
    assert_eq!(current["content"][0]["type"], "image");
    assert_eq!(current["content"][1]["type"], "video");
    assert_eq!(current["content"][2]["text"], "hello");
    assert_eq!(
        select("anthropic:claude-sonnet-4-6").unwrap()["provider"],
        "anthropic"
    );
}

#[test]
fn message_validation_never_accepts_arbitrary_context_or_exposes_input() {
    let root = tempfile::tempdir().unwrap();
    let client = Client::new(root.path(), "a");
    let id = client.create();
    let input = json!({"req":"send_message", "session_id":id, "content":"private"});
    for (field, value) in [
        ("system_reminder", json!("private")),
        ("no_reply", json!(true)),
        ("session_id", json!("session_other")),
        ("content", json!(" ")),
        ("images", json!([["image/svg+xml", "AQID"]])),
        ("images", json!([["image/jpeg", "not base64"]])),
        ("images", json!([["video/mp4", "AQID"]])),
    ] {
        let mut bad = input.clone();
        bad[field] = value;
        let err = prepare_turn(
            &client.ctx,
            "anthropic",
            serde_json::from_value(bad).unwrap(),
        )
        .unwrap_err();
        assert!(!format!("{err:#}").contains("private"));
    }
    let (_, turn, dir) = prepare_turn(
        &client.ctx,
        "anthropic",
        serde_json::from_value(input).unwrap(),
    )
    .unwrap();
    assert!(dir.is_none());
    assert_eq!(turn.context.unwrap().allow_model_fallback, Some(true));
}
