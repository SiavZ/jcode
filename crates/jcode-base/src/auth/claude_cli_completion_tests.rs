// Purpose: Exercise receipt cancellation, record recreation and activation under a held lock.
// Invariants: A cancelled attempt or a replacement with the same label and tokens cannot activate the old receipt.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_cli_completion_tests.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── external: serde_json [test]
// └── external: std [test]
//! Purpose: Regress one-use CLI receipts and rejection of recreated saved login records.
use super::*;

fn fixture() -> (
    crate::auth::test_sandbox::AuthTestSandbox,
    LoginFlow,
    CompletedLogin,
) {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let config = sandbox.root().join("approved-claude");
    std::fs::create_dir_all(&config).unwrap();
    crate::env::set_var("CLAUDE_CONFIG_DIR", &config);
    let file = config.join(".credentials.json");
    std::fs::write(&file, serde_json::json!({"claudeAiOauth": {"accessToken":"receipt-access", "refreshToken":"receipt-refresh", "expiresAt":i64::MAX}}).to_string()).unwrap();
    crate::config::Config::allow_external_auth_source_for_path(
        claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &file,
    )
    .unwrap();
    claude::upsert_account(claude::AnthropicAccount {
        record_id: None,
        label: "receipt".into(),
        access: "receipt-access".into(),
        refresh: "receipt-refresh".into(),
        expires: i64::MAX,
        email: Some("receipt@example.invalid".into()),
        subscription_type: None,
        scopes: vec![],
    })
    .unwrap();
    let credentials = claude::load_claude_code_credentials().unwrap();
    let completed = capture(&credentials, LoginSource::File(file), None).unwrap();
    let flow = LoginFlow::new().unwrap();
    let attempt = claim(&flow.path).unwrap();
    finish(&flow.path, &attempt, Some(completed.clone())).unwrap();
    (sandbox, flow, completed)
}
#[test]
fn verified_receipt_passes_checked_completion_then_cancel_prevents_late_activation() {
    let (_sandbox, flow, completed) = fixture();
    let saved = with_verified_login_receipt(
        &flow.path,
        &flow.attempt,
        &completed.fingerprint,
        |receipt| Ok(receipt.saved_account.clone()),
    )
    .unwrap();
    assert_eq!(saved, completed.saved_account);
    assert!(claim(&flow.path).is_err());
    flow.cancel().unwrap();
    let called = std::cell::Cell::new(false);
    assert!(
        with_verified_receipt(&flow.path, &flow.attempt, &completed.fingerprint, || {
            called.set(true);
            Ok(())
        })
        .is_err()
    );
    assert!(!called.get());
}
#[test]
fn receipt_cannot_activate_same_label_same_pair_recreated_record() {
    let (_sandbox, flow, completed) = fixture();
    let original = claude::list_accounts().unwrap().remove(0);
    let original_id = original.record_id.clone();
    claude::remove_account(&original.label).unwrap();
    let label = claude::upsert_account(original).unwrap();
    assert_ne!(
        claude::pin_for_label(&label).unwrap().record_id,
        original_id
    );
    let called = std::cell::Cell::new(false);
    let error = with_verified_receipt(&flow.path, &flow.attempt, &completed.fingerprint, || {
        called.set(true);
        Ok(())
    })
    .unwrap_err();
    assert!(error.to_string().contains("record"));
    assert!(!called.get());
}

#[test]
fn verified_receipt_keeps_saved_record_locked_until_window_activation_returns() {
    let (_sandbox, flow, completed) = fixture();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();
    let mut remover = None;
    let label = completed.saved_account.clone().unwrap();
    let removed_label = label.clone();
    with_verified_login_receipt(&flow.path, &flow.attempt, &completed.fingerprint, |_| {
        remover = Some(std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            finished_tx
                .send(claude::remove_account(&removed_label))
                .unwrap();
        }));
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert!(matches!(
            finished_rx.recv_timeout(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(claude::pin_for_label(&label).is_ok());
        Ok(())
    })
    .unwrap();
    finished_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap()
        .unwrap();
    remover.unwrap().join().unwrap();
    assert!(claude::pin_for_label(&label).is_err());
}
