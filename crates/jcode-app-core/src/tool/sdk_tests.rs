// Purpose: Exercise callback ownership, cancellation and temporary speech or cloud overlays.
// Invariants: Reject mismatched completions, preserve unrelated overlays and remove pending callbacks on disconnect or timeout.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/sdk_tests.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
fn custom_definition(name: &str) -> SessionToolDefinition {
    SessionToolDefinition {
        name: name.into(),
        description: "test callback".into(),
        parameters: serde_json::json!({"type":"object"}),
    }
}

#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn disconnect_removes_temporary_speech_but_preserves_other_overlays() {
    let _lock = crate::storage::lock_test_env();
    let owner = "speech-disconnect-owner";
    let (tx, _rx) = mpsc::unbounded_channel();
    let cases = [
        (
            "sdk-speech-only-disconnect",
            vec!["speak"],
            None,
            vec![],
            false,
        ),
        (
            "sdk-speech-cloud-disconnect",
            vec!["speak", "cloud_environment"],
            None,
            vec![],
            false,
        ),
        (
            "sdk-speech-enabled-disconnect",
            vec!["speak"],
            Some(vec!["speak".into()]),
            vec![],
            true,
        ),
        (
            "sdk-speech-disabled-disconnect",
            vec!["speak"],
            None,
            vec!["bash".into()],
            true,
        ),
        (
            "sdk-speech-unrelated-disconnect",
            vec!["speak", "unrelated"],
            None,
            vec![],
            true,
        ),
        (
            "sdk-unrelated-disconnect",
            vec!["unrelated"],
            None,
            vec![],
            true,
        ),
    ];
    for (session, names, enabled, disabled, _) in &cases {
        configure(
            session,
            owner,
            SessionToolConfig {
                custom: names.iter().map(|name| custom_definition(name)).collect(),
                enabled: enabled.clone(),
                disabled: disabled.clone(),
                system_prompt_append: None,
            },
            tx.clone(),
        )
        .unwrap();
    }
    let other_session = "sdk-speech-other-owner-disconnect";
    configure(
        other_session,
        "speech-unaffected-owner",
        SessionToolConfig {
            custom: vec![custom_definition("speak")],
            ..Default::default()
        },
        tx,
    )
    .unwrap();

    drop(ConnectionGuard(owner.into()));
    for (session, names, enabled, disabled, retained) in cases {
        assert_eq!(config(session).is_some(), retained, "{session}");
        if retained {
            let config = config(session).unwrap();
            assert_eq!(config.enabled, enabled);
            assert_eq!(config.disabled, disabled);
            assert_eq!(
                config
                    .custom
                    .iter()
                    .map(|tool| tool.name.as_str())
                    .collect::<Vec<_>>(),
                names
            );
            let error = execute(session, names[0], serde_json::json!({}))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("owner disconnected"), "{error}");
        }
        remove_session(session);
    }
    assert!(config(other_session).is_some());
    remove_session(other_session);
}

#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn speak_callback_roundtrip_requires_matching_owner_and_session() {
    let _lock = crate::storage::lock_test_env();
    let session = "sdk-speak-roundtrip-test";
    let owner = "speak-roundtrip-owner";
    let (tx, mut rx) = mpsc::unbounded_channel();
    configure(
        session,
        owner,
        SessionToolConfig {
            custom: vec![custom_definition("speak")],
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    let input = serde_json::json!({"text": "Hello from speech"});
    let task = tokio::spawn(execute(session, "speak", input.clone()));
    let event = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let ServerEvent::ToolCall {
        session_id,
        call_id,
        name,
        input: received,
    } = event
    else {
        panic!("Expected speech callback");
    };
    assert_eq!(session_id, session);
    assert_eq!(name, "speak");
    assert_eq!(received, input);
    assert!(complete("other-owner", session, &call_id, "forged".into(), None).is_err());
    assert!(complete(owner, "other-session", &call_id, "forged".into(), None).is_err());
    complete(owner, session, &call_id, "spoken".into(), None).unwrap();
    let output = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(output.output, "spoken");
    assert!(complete(owner, session, &call_id, "duplicate".into(), None).is_err());
    remove_session(session);
}

#[test]
fn disconnect_removes_only_temporary_cloud_overlay() {
    let _lock = crate::storage::lock_test_env();
    let (tx, _) = mpsc::unbounded_channel();
    configure(
        "sdk-cloud-disconnect-test",
        "cloud-disconnect-owner",
        SessionToolConfig {
            custom: vec![SessionToolDefinition {
                name: "cloud_environment".into(),
                description: "temporary".into(),
                parameters: serde_json::json!({"type":"object"}),
            }],
            ..Default::default()
        },
        tx.clone(),
    )
    .unwrap();
    configure(
        "sdk-other-disconnect-test",
        "cloud-disconnect-owner",
        SessionToolConfig {
            disabled: vec!["bash".into()],
            ..Default::default()
        },
        tx,
    )
    .unwrap();
    drop(ConnectionGuard("cloud-disconnect-owner".into()));
    assert!(config("sdk-cloud-disconnect-test").is_none());
    assert!(config("sdk-other-disconnect-test").is_some());
    remove_session("sdk-other-disconnect-test");
}
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn owner_clear_cancels_pending_callbacks() {
    let _lock = crate::storage::lock_test_env();
    let session = "sdk-clear-busy-test";
    let (tx, mut rx) = mpsc::unbounded_channel();
    configure(
        session,
        "clear-owner",
        SessionToolConfig {
            custom: vec![SessionToolDefinition {
                name: "callback".into(),
                description: "test".into(),
                parameters: serde_json::json!({"type":"object"}),
            }],
            ..Default::default()
        },
        tx.clone(),
    )
    .unwrap();
    let task = tokio::spawn(execute(session, "callback", Value::Null));
    let ServerEvent::ToolCall { call_id, .. } = rx.recv().await.unwrap() else {
        unreachable!()
    };
    configure(session, "clear-owner", SessionToolConfig::default(), tx).unwrap();
    assert!(task.await.unwrap().is_err());
    assert!(config(session).is_none());
    assert!(complete("clear-owner", session, &call_id, "late".into(), None).is_err());
}
#[test]
fn empty_config_only_clears_same_owner() {
    let _lock = crate::storage::lock_test_env();
    let session = "sdk-clear-owner-test";
    let (tx, _) = mpsc::unbounded_channel();
    configure(
        session,
        "owner",
        SessionToolConfig {
            disabled: vec!["bash".into()],
            ..Default::default()
        },
        tx.clone(),
    )
    .unwrap();
    assert!(configure(session, "other", SessionToolConfig::default(), tx.clone()).is_err());
    drop(ConnectionGuard("owner".into()));
    assert!(configure(session, "other", SessionToolConfig::default(), tx.clone()).is_err());
    assert!(config(session).is_some());
    configure(session, "owner", SessionToolConfig::default(), tx).unwrap();
    assert!(config(session).is_none());
}
#[tokio::test]
#[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
async fn sdk_callback_timeout_removes_pending() {
    let _lock = crate::storage::lock_test_env();
    let session = "sdk-timeout-test";
    let (tx, mut rx) = mpsc::unbounded_channel();
    configure(
        session,
        "timeout-owner",
        SessionToolConfig {
            custom: vec![SessionToolDefinition {
                name: "callback".into(),
                description: "test callback".into(),
                parameters: serde_json::json!({"type":"object"}),
            }],
            ..Default::default()
        },
        tx.clone(),
    )
    .unwrap();
    let error = execute_with_timeout(
        session,
        "callback",
        Value::Null,
        Duration::from_millis(1),
        false,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("timed out"));
    assert!(error.is::<remote_exec::UnknownToolOutcome>());
    assert!(crate::network_retry::classify_network_interruption(error.as_ref()).is_none());
    let ServerEvent::ToolCall { call_id, .. } = rx.recv().await.unwrap() else {
        unreachable!()
    };
    assert!(complete("timeout-owner", session, &call_id, "late".into(), None).is_err());
    drop(rx);
    let rejected = execute(session, "callback", Value::Null).await.unwrap_err();
    assert!(rejected.to_string().contains("disconnected"));
    assert!(!rejected.is::<remote_exec::UnknownToolOutcome>());
    configure(session, "timeout-owner", SessionToolConfig::default(), tx).unwrap();
    remove_session(session);
}
