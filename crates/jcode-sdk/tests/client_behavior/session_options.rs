// Purpose: Exercise prompt overrides, environment replacement and model switching with a fake harness.
// Invariants: Preserve empty and omitted values separately and propagate model refusals as errors.
// Outbound module/file tree:
// crates/jcode-sdk/tests/client_behavior/session_options.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/tests/client_behavior.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn create_session_options_preserve_system_prompt_wire_values() {
    use jcode_sdk::CreateSessionOptions;

    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    let (tx, rx) = channel();
    let server = std::thread::spawn(move || {
        let mut reader = BufReader::new(theirs.try_clone().expect("clone"));
        let mut writer = theirs;
        for index in 0..6 {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read frame");
            let wire: serde_json::Value = serde_json::from_str(&line).expect("JSON frame");
            let frame: ClientFrame = serde_json::from_value(wire.clone()).expect("client frame");
            if index == 0 {
                reply(
                    &frame,
                    ApiEvent::HelloOk {
                        version: API_VERSION_MAJOR,
                        server: "fake-harness/1.0".into(),
                        capabilities: vec!["sessions".into()],
                    },
                    &mut writer,
                );
            } else {
                tx.send(wire).expect("capture wire");
                reply(
                    &frame,
                    ApiEvent::Attached {
                        session: session("created"),
                    },
                    &mut writer,
                );
            }
        }
    });
    let client = JcodeClient::connect_with(
        Box::new(PairTransport(ours)),
        ConnectOptions {
            request_timeout: Some(Duration::from_secs(5)),
            ensure_runtime: false,
            ..Default::default()
        },
    )
    .expect("connect");

    for prompt in [
        None,
        Some("Review precisely.\nKeep Unicode: λ".to_string()),
        Some(String::new()),
    ] {
        let created = client
            .create_session_with_options(CreateSessionOptions {
                working_dir: Some("/project".into()),
                system_prompt: prompt.clone(),
                ..Default::default()
            })
            .expect("create session");
        assert_eq!(created.session_id, "created");
        let wire = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("captured frame");
        assert_eq!(wire["req"], "create_session");
        assert_eq!(wire["working_dir"], "/project");
        assert_eq!(
            wire.get("system_prompt"),
            prompt
                .as_ref()
                .map(|s| serde_json::Value::String(s.clone()))
                .as_ref()
        );
    }
    client
        .create_session_with_options(CreateSessionOptions::default())
        .expect("default options");
    let wire = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("default frame");
    assert!(wire.get("system_prompt").is_none());
    assert!(wire.get("working_dir").is_none());
    client
        .create_session(Some("/legacy".into()))
        .expect("legacy API");
    let wire = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("legacy frame");
    assert!(wire.get("system_prompt").is_none());
    assert_eq!(wire["working_dir"], "/legacy");
    server.join().expect("server");
}

#[test]
fn set_session_env_sends_replacement_and_clear() {
    let (ours, theirs) = UnixStream::pair().expect("socket pair");
    let (tx, rx) = channel();
    let server = std::thread::spawn(move || {
        let mut reader = BufReader::new(theirs.try_clone().expect("clone"));
        let mut writer = theirs;
        for index in 0..3 {
            let mut line = String::new();
            reader.read_line(&mut line).expect("read frame");
            let frame: ClientFrame = serde_json::from_str(&line).expect("client frame");
            if index == 0 {
                reply(
                    &frame,
                    ApiEvent::HelloOk {
                        version: API_VERSION_MAJOR,
                        server: "fake-harness/1.0".into(),
                        capabilities: vec!["sessions".into()],
                    },
                    &mut writer,
                );
            } else {
                tx.send(serde_json::from_str::<serde_json::Value>(&line).unwrap())
                    .unwrap();
                reply(&frame, ApiEvent::Ok, &mut writer);
            }
        }
    });
    let client = JcodeClient::connect_with(
        Box::new(PairTransport(ours)),
        ConnectOptions {
            request_timeout: Some(Duration::from_secs(5)),
            ensure_runtime: false,
            ..Default::default()
        },
    )
    .expect("connect");
    for env in [
        std::collections::HashMap::from([
            ("TOKEN".to_string(), "private-secret".to_string()),
            ("EMPTY".to_string(), String::new()),
        ]),
        std::collections::HashMap::new(),
    ] {
        client
            .set_session_env("session-1", env.clone())
            .expect("set env");
        let wire = rx.recv_timeout(Duration::from_secs(5)).expect("wire");
        assert_eq!(wire["req"], "set_session_env");
        assert_eq!(wire["session_id"], "session-1");
        assert_eq!(wire["env"], serde_json::to_value(env).unwrap());
    }
    drop(client);
    server.join().expect("server thread");
}

#[test]
fn set_session_env_rejects_correlated_error_then_accepts_valid_map() {
    let client = fake_harness(|frame, writer| {
        if let ApiRequest::SetSessionEnv { env, .. } = &frame.request {
            let event = if env.keys().any(|key| key.contains('=')) {
                ApiEvent::Error {
                    code: jcode_harness_api::ErrorCode::Internal,
                    message: "Invalid session environment".into(),
                }
            } else {
                ApiEvent::Ok
            };
            reply(frame, event, writer);
        }
    });
    let error = client
        .set_session_env(
            "session-1",
            std::collections::HashMap::from([("A=B".into(), "v".into())]),
        )
        .expect_err("invalid env must reject");
    assert!(matches!(
        error.kind,
        jcode_sdk::ErrorKind::Harness(jcode_harness_api::ErrorCode::Internal)
    ));
    client
        .set_session_env(
            "session-1",
            std::collections::HashMap::from([("VALID".into(), "v".into())]),
        )
        .expect("valid map after rejection");
}

#[test]
fn model_switch_preserves_identity_and_catalog_events_around_the_reply() {
    let client = fake_harness(|frame, writer| {
        let ApiRequest::SetModel { session_id, model } = &frame.request else {
            panic!("unexpected request: {:?}", frame.request);
        };
        assert_eq!(session_id, "s1");
        assert_eq!(model, "openai-api:new-model");
        push(
            ApiEvent::ConnectionPhase {
                session_id: session_id.clone(),
                phase: "connecting".into(),
            },
            writer,
        );
        // The stream can interleave with a synchronous command in either order.
        push(
            ApiEvent::ModelInfo {
                session_id: session_id.clone(),
                provider: Some("openai-api".into()),
                model: Some("new-model".into()),
                reasoning_effort: None,
                auth_method: None,
                account_label: None,
            },
            writer,
        );
        reply(frame, ApiEvent::Ok, writer);
        push(
            ApiEvent::RuntimeInfo {
                session_id: session_id.clone(),
                provider: Some("openai-api".into()),
                model: Some("new-model".into()),
                reasoning_effort: None,
                auth_method: None,
                account_label: None,
                routes: vec![ModelRouteInfo {
                    usage: None,
                    model: "new-model".into(),
                    provider: "openai-api".into(),
                    api_method: "responses".into(),
                    available: true,
                    detail: "ready".into(),
                }],
            },
            writer,
        );
    });
    let events = client.events(Some("s1"));
    let unrelated = client.events(Some("s2"));
    client
        .set_model("s1", "openai-api:new-model")
        .expect("model switch");
    assert!(matches!(
        events.next_timeout(Duration::from_secs(1)),
        Some(ApiEvent::ConnectionPhase { .. })
    ));
    assert!(matches!(events.next_timeout(Duration::from_secs(1)),
        Some(ApiEvent::ModelInfo { model, .. }) if model.as_deref() == Some("new-model")));
    assert!(matches!(events.next_timeout(Duration::from_secs(1)),
        Some(ApiEvent::RuntimeInfo { routes, .. }) if routes.len() == 1 && routes[0].available));
    assert!(unrelated.next_timeout(Duration::from_millis(20)).is_none());
}

#[test]
fn model_switch_refusal_is_a_typed_error_not_a_success() {
    let client = fake_harness(|frame, writer| {
        assert!(matches!(frame.request, ApiRequest::SetModel { .. }));
        reply(
            frame,
            ApiEvent::Error {
                code: jcode_harness_api::ErrorCode::InvalidRequest,
                message: "provider credential is missing".into(),
            },
            writer,
        );
    });
    let error = client
        .set_model("s1", "unavailable-model")
        .expect_err("switch must fail");
    assert_eq!(
        error.kind,
        jcode_sdk::ErrorKind::Harness(jcode_harness_api::ErrorCode::InvalidRequest)
    );
    assert!(error.message.contains("credential"));
}
