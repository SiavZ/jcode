// Purpose: Inject a conflict between a primary source binding and its grant record.
// Invariants: Refuse ambiguous authority without modifying the external credential file.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_grant_store_part_1_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_grant_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: uuid [test]
//! Purpose: Regress saved Claude source authority and refresh continuity.
use super::*;

#[test]
fn conflicting_primary_source_and_grant_records_fail_closed() {
    let (_home, source, foreign, _) = fixture();
    let original = credentials("a-access", "same-refresh");
    let label = import_native_credentials_into_account_from(original.clone()).unwrap();
    let pin = crate::auth::account_pins::claude_pin(&label).unwrap();
    let (_, ClaudeRefreshSource::External(proof)) = resolve(source, original.clone()).unwrap()
    else {
        panic!("external witness missing")
    };
    assert_eq!(proof.saved_pin().unwrap().record_id, pin.record_id);
    let bytes = std::fs::read(&foreign).unwrap();
    let mut broken: serde_json::Value = crate::storage::read_json(&jcode_path().unwrap()).unwrap();
    broken["_claude_source_bindings"][grant_key(&original.refresh_token).unwrap()]["record_id"] =
        serde_json::json!(uuid::Uuid::new_v4().to_string());
    crate::storage::write_json_secret(&jcode_path().unwrap(), &broken).unwrap();
    let error = resolve(source, original).err().unwrap();
    assert!(error.to_string().contains("bindings conflict"));
    assert_eq!(std::fs::read(&foreign).unwrap(), bytes);
}
