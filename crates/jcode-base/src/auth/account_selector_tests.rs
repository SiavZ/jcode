//! Purpose: Regress unambiguous startup selection, strong identity capture, and all account families.
use super::*;

fn claude_account(label: &str, email: &str) -> String {
    claude::upsert_account(claude::AnthropicAccount {
        record_id: None,
        label: label.into(),
        access: format!("{label}-access"),
        refresh: format!("{label}-refresh"),
        expires: i64::MAX,
        email: Some(email.into()),
        subscription_type: None,
        scopes: vec![],
    })
    .unwrap()
}
fn openai_account(label: &str, workspace: &str) -> String {
    codex::upsert_account(codex::OpenAiAccount {
        record_id: None,
        label: label.into(),
        access_token: format!("{workspace}-access"),
        refresh_token: format!("{workspace}-refresh"),
        account_id: Some(workspace.into()),
        email: Some("shared@example.invalid".into()),
        id_token: None,
        expires_at: Some(i64::MAX),
    })
    .unwrap()
}
#[test]
fn selectors_reject_multiple_workspace_emails_and_duplicate_families() {
    let _home = crate::auth::account_pins::tests::TestHome::new();
    let a = openai_account("personal", "workspace-a");
    let b = openai_account("work", "workspace-b");
    for values in [
        vec!["SHARED@example.invalid".into()],
        vec![a.clone(), b],
        vec![" ".into()],
        vec!["missing".into()],
    ] {
        assert!(resolve(&values).is_err(), "{values:?}");
    }
    let selected = resolve(std::slice::from_ref(&a)).unwrap();
    assert_eq!(selected["openai"], account_pins::openai_pin(&a).unwrap());
}
#[test]
fn captured_startup_proof_follows_rename_and_rejects_recreated_same_label_identity() {
    let _home = crate::auth::account_pins::tests::TestHome::new();
    let label = claude_account("selected", "same@example.invalid");
    let captured = resolve(std::slice::from_ref(&label)).unwrap();
    let record = captured["claude"].record_id.clone();
    claude::rename_account(&label, "Renamed Account").unwrap();
    let normalized = normalize(&captured).unwrap();
    assert_eq!(normalized["claude"].label, "Renamed Account");
    assert_eq!(normalized["claude"].record_id, record);
    let original = claude::list_accounts().unwrap().remove(0);
    claude::remove_account("Renamed Account").unwrap();
    let replacement = claude::upsert_account(original).unwrap();
    assert_ne!(
        account_pins::claude_pin(&replacement).unwrap().record_id,
        record
    );
    assert!(normalize(&captured).is_err());
}
#[test]
fn qualified_model_must_match_captured_account_but_explicit_api_route_is_preserved() {
    let _home = crate::auth::account_pins::tests::TestHome::new();
    let selected = claude_account("selected", "first@example.invalid");
    let other = claude_account("other", "second@example.invalid");
    let pins = resolve(std::slice::from_ref(&selected)).unwrap();
    assert_eq!(
        capture_model(&format!("claude-oauth@{selected}:future-model"), &pins).unwrap(),
        "claude-oauth:future-model"
    );
    assert!(capture_model(&format!("claude-oauth@{other}:future-model"), &pins).is_err());
    assert_eq!(
        capture_model("anthropic-api:future-model", &pins).unwrap(),
        "anthropic-api:future-model"
    );
}
#[test]
fn explicit_independent_claude_cli_instance_is_a_third_family() {
    let _home = crate::auth::account_pins::tests::TestHome::new();
    let label = claude_account("saved", "saved@example.invalid");
    let openai = openai_account("openai", "workspace");
    std::fs::write(crate::storage::jcode_dir().unwrap().join("config.toml"), "[provider.claude_code]\ndefault_instance = 'independent'\n[[provider.claude_code.instances]]\nid = 'independent'\n").unwrap();
    crate::config::Config::invalidate_cache();
    let selected = resolve(&[label, openai, "independent".into()]).unwrap();
    assert_eq!(selected.len(), 3);
    assert_eq!(
        selected["claude-code"],
        crate::auth::claude_code::pin_for_label("independent").unwrap()
    );
    assert_eq!(
        capture_model("claude-code@independent:future-model", &selected).unwrap(),
        "claude-code:future-model"
    );
}
