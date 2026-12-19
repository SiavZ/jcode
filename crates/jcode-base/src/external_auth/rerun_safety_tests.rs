// Purpose: Exercise candidate filtering, selection syntax, first import failure and repeat import with local fixtures.
// Invariants: Restore the isolated home and verify a failed reimport preserves trust the user granted earlier.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/config/config_trust.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

struct TempHome {
    _dir: tempfile::TempDir,
    prev: Option<std::ffi::OsString>,
}

impl TempHome {
    fn new() -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let prev = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", dir.path());
        crate::config::invalidate_config_cache();
        auth::AuthStatus::invalidate_cache();
        Self { _dir: dir, prev }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        match self.prev.take() {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        crate::config::invalidate_config_cache();
        auth::AuthStatus::invalidate_cache();
    }
}

fn gemini_path() -> std::path::PathBuf {
    let path = crate::storage::user_home_path(".gemini/oauth_creds.json").unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    path
}

fn gemini_trusted() -> bool {
    crate::config::Config::external_auth_source_allowed_for_path(
        auth::gemini::GEMINI_CLI_AUTH_SOURCE_ID,
        &gemini_path(),
    )
}

#[test]
fn detected_candidates_include_trusted_sources_but_pending_does_not() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    std::fs::write(gemini_path(), b"{}").unwrap();

    assert_eq!(pending_external_auth_review_candidates().unwrap().len(), 1);
    auth::gemini::trust_cli_auth_for_future_use().unwrap();
    assert!(
        pending_external_auth_review_candidates()
            .unwrap()
            .is_empty()
    );
    let detected = detected_external_auth_review_candidates().unwrap();
    assert_eq!(detected.len(), 1);
    assert_eq!(detected[0].provider_summary(), "Gemini");
}

#[tokio::test]
async fn failed_reimport_keeps_trust_the_user_already_gave() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    // Unreadable credentials make validation fail.
    std::fs::write(gemini_path(), b"not json").unwrap();
    auth::gemini::trust_cli_auth_for_future_use().unwrap();

    let candidates = detected_external_auth_review_candidates().unwrap();
    let outcome = run_external_auth_auto_import_candidates(&candidates, &[0])
        .await
        .unwrap();
    assert_eq!(outcome.imported, 0);
    assert!(gemini_trusted(), "re-import must not revoke existing trust");
}

#[tokio::test]
async fn failed_first_import_still_rolls_back_its_own_trust() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    std::fs::write(gemini_path(), b"not json").unwrap();

    let candidates = pending_external_auth_review_candidates().unwrap();
    let outcome = run_external_auth_auto_import_candidates(&candidates, &[0])
        .await
        .unwrap();
    assert_eq!(outcome.imported, 0);
    assert!(!gemini_trusted());
}

#[test]
fn parse_selection_accepts_whitespace_and_skip_words() {
    assert_eq!(
        parse_external_auth_review_selection("1 3", 3).unwrap(),
        vec![0, 2]
    );
    assert_eq!(
        parse_external_auth_review_selection("1, 2", 3).unwrap(),
        vec![0, 1]
    );
    assert!(
        parse_external_auth_review_selection("skip", 3)
            .unwrap()
            .is_empty()
    );
    assert!(
        parse_external_auth_review_selection("none", 3)
            .unwrap()
            .is_empty()
    );
    assert!(
        parse_external_auth_review_selection("n", 3)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn pi_claude_oauth_imports_and_loads_without_opencode() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    let pi_path = crate::storage::user_home_path(".pi/agent/auth.json").unwrap();
    std::fs::create_dir_all(pi_path.parent().unwrap()).unwrap();
    let expires = chrono::Utc::now().timestamp_millis() + 3_600_000;
    std::fs::write(
        &pi_path,
        serde_json::json!({
            "anthropic": {
                "type": "oauth",
                "access": "sk-ant-oat01-pi-access",
                "refresh": "sk-ant-ort01-pi-refresh",
                "expires": expires
            }
        })
        .to_string(),
    )
    .unwrap();

    let candidates = pending_external_auth_review_candidates().unwrap();
    let pi_idx = candidates
        .iter()
        .position(|c| c.source_name() == "pi auth.json")
        .expect("pi auth.json should be detected");
    let outcome = run_external_auth_auto_import_candidates(&candidates, &[pi_idx])
        .await
        .unwrap();
    assert_eq!(outcome.imported, 1, "messages: {:?}", outcome.messages);
    assert!(outcome.imported_auth_labels.contains(&("claude", "import")));
    let creds = auth::claude::load_credentials().expect("Claude creds should load from pi");
    assert_eq!(creds.access_token, "sk-ant-oat01-pi-access");
}

#[tokio::test]
async fn shared_source_with_direct_anthropic_api_key_validates_on_import() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    let opencode_path = crate::storage::user_home_path(".local/share/opencode/auth.json").unwrap();
    std::fs::create_dir_all(opencode_path.parent().unwrap()).unwrap();
    std::fs::write(
        &opencode_path,
        serde_json::json!({
            "anthropic": {
                "type": "api",
                "key": "sk-ant-api03-opencode-test-key"
            }
        })
        .to_string(),
    )
    .unwrap();

    let candidates = pending_external_auth_review_candidates().unwrap();
    let oc_idx = candidates
        .iter()
        .position(|c| c.source_name() == "OpenCode auth.json")
        .expect("OpenCode auth.json should be detected");
    let outcome = run_external_auth_auto_import_candidates(&candidates, &[oc_idx])
        .await
        .unwrap();
    assert_eq!(outcome.imported, 1, "messages: {:?}", outcome.messages);
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.contains("ANTHROPIC_API_KEY")),
        "messages: {:?}",
        outcome.messages
    );
}

#[test]
fn shared_source_with_only_unknown_provider_key_is_not_detected() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    let opencode_path = crate::storage::user_home_path(".local/share/opencode/auth.json").unwrap();
    std::fs::create_dir_all(opencode_path.parent().unwrap()).unwrap();
    std::fs::write(
        &opencode_path,
        serde_json::json!({
            "unknown-custom-vendor": {
                "type": "api",
                "key": "secret-123"
            }
        })
        .to_string(),
    )
    .unwrap();

    assert!(
        pending_external_auth_review_candidates()
            .unwrap()
            .is_empty()
    );
    assert!(!auth::AuthStatus::has_any_untrusted_external_auth());
}

#[tokio::test]
async fn cursor_auth_file_validates_on_import() {
    let _lock = crate::storage::lock_test_env();
    let _home = TempHome::new();
    let cursor_path = auth::cursor::cursor_auth_file_path().unwrap();
    std::fs::create_dir_all(cursor_path.parent().unwrap()).unwrap();
    std::fs::write(
        &cursor_path,
        serde_json::json!({
            "accessToken": "cursor-test-access-token"
        })
        .to_string(),
    )
    .unwrap();

    let candidates = pending_external_auth_review_candidates().unwrap();
    let cursor_idx = candidates
        .iter()
        .position(|c| c.provider_summary() == "Cursor")
        .expect("Cursor auth.json should be detected");
    let outcome = run_external_auth_auto_import_candidates(&candidates, &[cursor_idx])
        .await
        .unwrap();
    assert_eq!(outcome.imported, 1, "messages: {:?}", outcome.messages);
    assert!(
        outcome
            .messages
            .iter()
            .any(|m| m.contains("auth_file=true")),
        "messages: {:?}",
        outcome.messages
    );
}
