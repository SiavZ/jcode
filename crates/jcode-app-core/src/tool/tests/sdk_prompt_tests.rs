// Purpose: Validate prompt append size, wire defaults and disconnect behavior.
// Invariants: Keep the prior configuration on invalid updates and clear only temporary prompt data on disconnect.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/tests/sdk_prompt_tests.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

#[test]
fn sdk_system_prompt_append_validation_and_disconnect() {
    let _lock = crate::storage::lock_test_env();
    let session = "sdk-prompt-validation";
    let _cleanup = Cleanup(session.into());
    let (tx, _rx) = mpsc::unbounded_channel();
    let config = SessionToolConfig {
        system_prompt_append: Some("Authorized instructions".into()),
        disabled: vec!["bash".into()],
        ..Default::default()
    };
    sdk::configure(
        session,
        "prompt-validation-owner",
        config.clone(),
        tx.clone(),
    )
    .unwrap();
    for invalid in [
        "".into(),
        "   ".into(),
        " leading".into(),
        "trailing\n".into(),
        "a\0b".into(),
        "x".repeat(16 * 1024 + 1),
    ] {
        let mut bad = config.clone();
        bad.system_prompt_append = Some(invalid);
        assert!(sdk::configure(session, "prompt-validation-owner", bad, tx.clone()).is_err());
        assert_eq!(
            sdk::config(session).unwrap().system_prompt_append,
            config.system_prompt_append
        );
    }
    assert!(sdk::configure(session, "intruder", config, tx.clone()).is_err());
    drop(sdk::ConnectionGuard("prompt-validation-owner".into()));
    let retained = sdk::config(session).unwrap();
    assert_eq!(retained.disabled, ["bash"]);
    assert!(retained.system_prompt_append.is_none());
    sdk::configure(session, "prompt-validation-owner", Default::default(), tx).unwrap();
    assert!(sdk::config(session).is_none());
    sdk::configure(
        session,
        "prompt-boundary-owner",
        SessionToolConfig {
            system_prompt_append: Some("x".repeat(16 * 1024)),
            ..Default::default()
        },
        mpsc::unbounded_channel().0,
    )
    .unwrap();
    drop(sdk::ConnectionGuard("prompt-boundary-owner".into()));
    assert!(sdk::config(session).is_none());
}

#[test]
fn sdk_system_prompt_append_wire_default_and_round_trip() {
    let absent: SessionToolConfig = serde_json::from_value(json!({})).unwrap();
    assert!(absent.system_prompt_append.is_none());
    assert!(
        serde_json::to_value(absent)
            .unwrap()
            .get("system_prompt_append")
            .is_none()
    );
    let configured: SessionToolConfig =
        serde_json::from_value(json!({"system_prompt_append":"Speak concisely"})).unwrap();
    assert_eq!(
        serde_json::to_value(configured).unwrap()["system_prompt_append"],
        "Speak concisely"
    );
    assert!(
        serde_json::from_value::<SessionToolConfig>(json!({"system_prompt_append":42})).is_err()
    );
}
