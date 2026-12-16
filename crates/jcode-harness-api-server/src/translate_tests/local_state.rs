// Purpose: Test key provisioning, usage invalidation, rooted file access and todo acknowledgments.
// Invariants: Owner-only writes reject symlinks and file queries reject paths outside the session root.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate_tests/local_state.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api-server/src/translate_tests.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]

use super::*;

#[test]
fn notify_auth_changed_is_secret_free_and_acknowledged() {
    let mut state = BridgeState::default();
    let outbound = state.api_request_to_legacy(&json!({
        "req": "notify_auth_changed", "id": 42, "provider": "openai"
    }));
    let [Outbound::Legacy(notify)] = outbound.as_slice() else {
        panic!("expected one non-transcript control request");
    };
    assert_eq!(notify["type"], "notify_auth_changed");
    assert_eq!(notify["provider"], "openai");
    assert!(notify.get("content").is_none());
    let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": notify["id"]}));
    assert_eq!(frames[0].reply_to, Some(42));
    assert!(matches!(frames[0].event, ApiEvent::Ok));
    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "notify_auth_changed", "id": 43, "provider": "invalid\nprivate-fixture-secret"
    })));
    assert!(matches!(
        event,
        ApiEvent::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));
    assert!(!format!("{event:?}").contains("private-fixture-secret"));
}

#[test]
fn usage_invalidation_maps_each_provider_and_rejects_bad_input() {
    for (provider, legacy_type) in [
        ("claude", "invalidate_anthropic_usage"),
        ("openai", "invalidate_openai_usage"),
    ] {
        for label in [None, Some("work")] {
            let mut state = BridgeState::default();
            let mut request = json!({"req": "invalidate_usage", "id": 7, "provider": provider});
            if let Some(label) = label {
                request["account_label"] = json!(label);
            }
            let outbound = state.api_request_to_legacy(&request);
            let [Outbound::Legacy(legacy)] = outbound.as_slice() else {
                panic!("expected one control request");
            };
            assert_eq!(legacy["type"], legacy_type);
            assert_eq!(legacy["account_label"].as_str(), label);
            let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": legacy["id"]}));
            assert_eq!(frames[0].reply_to, Some(7));
            assert!(matches!(frames[0].event, ApiEvent::Ok));
            // The daemon's trailing `done` must not be mistaken for a turn ending.
            assert!(
                state
                    .legacy_event_to_api(&json!({"type": "done", "id": legacy["id"]}))
                    .is_empty()
            );
        }
    }
    for request in [
        json!({"req": "invalidate_usage", "id": 8, "provider": "gemini"}),
        json!({"req": "invalidate_usage", "id": 9, "provider": "claude", "account_label": ""}),
        json!({"req": "invalidate_usage", "id": 10, "provider": "openai", "account_label": "a\nb"}),
    ] {
        let event = only_reply_event(BridgeState::default().api_request_to_legacy(&request));
        assert!(matches!(
            event,
            ApiEvent::Error {
                code: ErrorCode::InvalidRequest,
                ..
            }
        ));
    }
}

#[test]
fn credential_provisioning_normalizes_gemini_and_supports_jcode() {
    let home = ScopedJcodeHome::new("credentials");
    let config = home.path.join("config/jcode");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("gemini.env"),
        "GOOGLE_API_KEY=stale\nKEEP_ME=yes\n",
    )
    .unwrap();
    let mut state = BridgeState::default();

    let outbound = state.api_request_to_legacy(&json!({
        "req": "set_api_key",
        "id": 7,
        "provider": "google-gemini",
        "api_key": "gemini-secret"
    }));
    let [Outbound::Legacy(notify)] = outbound.as_slice() else {
        panic!("credential change should notify the daemon: {outbound:?}");
    };
    assert_eq!(notify["provider"], "gemini");
    let legacy_id = notify["id"].as_u64().unwrap();
    let frames = state.legacy_event_to_api(&json!({"type": "ack", "id": legacy_id}));
    assert!(matches!(
        &frames[0].event,
        ApiEvent::CredentialUpdated { provider, configured }
            if provider == "gemini" && *configured
    ));
    let gemini = std::fs::read_to_string(config.join("gemini.env")).unwrap();
    assert!(gemini.contains("GEMINI_API_KEY=gemini-secret\n"));
    assert!(gemini.contains("KEEP_ME=yes\n"));
    assert!(!gemini.contains("GOOGLE_API_KEY"));

    let outbound = state.api_request_to_legacy(&json!({
        "req": "set_api_key",
        "id": 8,
        "provider": "subscription",
        "api_key": "jcode-secret"
    }));
    let [Outbound::Legacy(notify)] = outbound.as_slice() else {
        panic!("jcode credential should notify the daemon: {outbound:?}");
    };
    assert_eq!(notify["provider"], "jcode");
    assert_eq!(
        std::fs::read_to_string(config.join("jcode-subscription.env")).unwrap(),
        "JCODE_API_KEY=jcode-secret\n"
    );

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "set_api_key",
        "id": 9,
        "provider": "gemini",
        "api_key": "line one\nline two"
    })));
    assert!(matches!(
        event,
        ApiEvent::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&config).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(config.join("gemini.env"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[cfg(unix)]
#[test]
fn owner_only_writes_refuse_symlink_targets_and_directories() {
    use std::os::unix::fs::symlink;

    let home = ScopedJcodeHome::new("credential-symlinks");
    let outside_file = home.path.join("outside.env");
    std::fs::write(&outside_file, "unchanged\n").unwrap();
    let config = home.path.join("config/jcode");
    std::fs::create_dir_all(&config).unwrap();
    symlink(&outside_file, config.join("gemini.env")).unwrap();
    let mut state = BridgeState::default();
    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "set_api_key",
        "id": 1,
        "provider": "gemini",
        "api_key": "must-not-land"
    })));
    assert!(matches!(
        event,
        ApiEvent::Error {
            code: ErrorCode::Internal,
            ..
        }
    ));
    assert_eq!(
        std::fs::read_to_string(&outside_file).unwrap(),
        "unchanged\n"
    );

    std::fs::remove_file(config.join("gemini.env")).unwrap();
    std::fs::remove_dir(&config).unwrap();
    let outside_dir = home.path.join("outside-config");
    std::fs::create_dir_all(&outside_dir).unwrap();
    symlink(&outside_dir, &config).unwrap();
    let event = only_reply_event(BridgeState::default().api_request_to_legacy(&json!({
        "req": "set_api_key",
        "id": 2,
        "provider": "jcode",
        "api_key": "must-not-land"
    })));
    assert!(matches!(
        event,
        ApiEvent::Error {
            code: ErrorCode::Internal,
            ..
        }
    ));
    assert!(!outside_dir.join("jcode-subscription.env").exists());
}

#[cfg(unix)]
#[test]
fn rooted_file_operations_reject_traversal_and_symlink_escapes_and_bound_results() {
    use std::os::unix::fs::symlink;

    let home = ScopedJcodeHome::new("rooted-files");
    let root = home.path.join("project");
    let outside = home.path.join("outside");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(root.join("src/unicode.txt"), "éx secret\n").unwrap();
    for index in 0..8 {
        std::fs::write(root.join(format!("src/match-{index}.txt")), "needle\n").unwrap();
    }
    std::fs::write(outside.join("outside-secret.txt"), "outside needle\n").unwrap();
    symlink(&outside, root.join("escape")).unwrap();
    write_session_record(&home.path, "s1", &root);
    let mut state = state_with_session();

    for hostile in ["../outside/outside-secret.txt", "escape/outside-secret.txt"] {
        let event = only_reply_event(state.api_request_to_legacy(&json!({
            "req": "read_file",
            "id": 1,
            "session_id": "s1",
            "path": hostile
        })));
        assert!(matches!(
            event,
            ApiEvent::Error {
                code: ErrorCode::InvalidRequest,
                ..
            }
        ));
    }

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "read_file",
        "id": 2,
        "session_id": "s1",
        "path": "src/unicode.txt",
        "max_bytes": 2
    })));
    assert!(matches!(
        event,
        ApiEvent::FileContent {
            content,
            truncated: true,
            ..
        } if content == "é"
    ));

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "find_files",
        "id": 3,
        "session_id": "s1",
        "query": "outside-secret",
        "limit": 1000000
    })));
    assert!(matches!(event, ApiEvent::Files { paths, .. } if paths.is_empty()));

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "search_text",
        "id": 4,
        "session_id": "s1",
        "query": "needle",
        "limit": 3
    })));
    let ApiEvent::TextMatches { matches, .. } = event else {
        panic!("expected bounded text matches, got {event:?}");
    };
    assert_eq!(matches.len(), 3);
    assert!(
        matches
            .iter()
            .all(|found| !found.path.starts_with("escape/"))
    );

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "file_status",
        "id": 5,
        "session_id": "s1",
        "path": "src/missing.txt"
    })));
    assert!(matches!(
        event,
        ApiEvent::FileStatus {
            exists: false,
            ref kind,
            ..
        } if kind == "missing"
    ));
}

#[test]
fn todo_state_is_served_from_the_session_home_and_acked() {
    let _lock = crate::translate::jcode_home_test_lock();
    let home = std::env::temp_dir().join(format!("bridge-todo-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("todos")).unwrap();
    std::fs::write(
        home.join("todos/s1.json"),
        r#"[{"content":"ship","status":"pending","priority":"high","id":"ship"}]"#,
    )
    .unwrap();
    std::fs::write(
        home.join("todos/s1-gate-observations.json"),
        r#"[{"kind":"closed_feedback_loop"}]"#,
    )
    .unwrap();
    let previous = jcode_env::var_os("JCODE_HOME");
    jcode_env::set_var("JCODE_HOME", &home);

    let mut state = state_with_session();
    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "get_todo_state", "id": 90, "session_id": "s1"
    })));
    let ApiEvent::TodoState {
        state: snapshot, ..
    } = event
    else {
        panic!("expected todo state, got {event:?}");
    };
    assert_eq!(snapshot.todos.len(), 1);
    assert_eq!(snapshot.gate_observations.len(), 1);

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "ack_todo_follow_up", "id": 91, "session_id": "s1",
        "effects": {"clear_gate_observations": true}
    })));
    assert!(matches!(event, ApiEvent::Ok), "{event:?}");
    assert!(!home.join("todos/s1-gate-observations.json").exists());

    let event = only_reply_event(state.api_request_to_legacy(&json!({
        "req": "get_todo_state", "id": 92, "session_id": "../escape"
    })));
    assert!(matches!(
        event,
        ApiEvent::Error {
            code: ErrorCode::InvalidRequest,
            ..
        }
    ));

    match previous {
        Some(value) => jcode_env::set_var("JCODE_HOME", value),
        None => jcode_env::remove_var("JCODE_HOME"),
    }
    let _ = std::fs::remove_dir_all(&home);
}
