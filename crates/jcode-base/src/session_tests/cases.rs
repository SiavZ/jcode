// Purpose: Exercise debug defaults, crash recovery, streaming lifetime, token accounting and hosted handoffs.
// Invariants: Keep recovery scoped to selected parents and rebuild provider history before appending after deserialization.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/crash.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/provider_cache.rs
// ├── crates/jcode-base/src/session/streaming.rs
// ├── crates/jcode-base/src/session_tests/cases/display_roles.rs
// ├── crates/jcode-base/src/session_tests/cases/history_window.rs
// ├── crates/jcode-base/src/session_tests/cases/images.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/session_tests/cases/rewind.rs
// ├── crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/session_tests/cases/startup.rs
// ├── crates/jcode-base/src/session_tests/cases_additional_tests.rs
// ├── crates/jcode-base/src/session_tests/export_redaction.rs
// ├── crates/jcode-base/src/session_tests/memory_profile_tests.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── crates/jcode-base/src/session_tests/provider_identity_tests.rs
// ├── crates/jcode-base/src/session_tests/reasoning_render_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;
use anyhow::{Result, anyhow};

mod display_roles;
mod history_window;
mod images;
mod journal_compaction;
mod journal_metadata;
mod journal_recovery;
mod metadata;
mod rewind;
mod snapshots;
mod startup;

#[path = "export_redaction.rs"]
mod export_redaction;

#[path = "reasoning_render_tests.rs"]
mod reasoning_render;

#[path = "provider_identity_tests.rs"]
mod provider_identity;

#[path = "memory_profile_tests.rs"]
mod memory_profile;

#[path = "cases_additional_tests.rs"]
mod additional_test_session_exists_roundtrip;

#[test]
fn token_usage_totals_counts_cache_reported_inputs_only_when_cache_fields_exist() {
    let mut session = Session::create_with_id(
        "session_token_usage_totals_test".to_string(),
        None,
        Some("Token totals".to_string()),
    );
    session.add_message_ext(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "first".to_string(),
            cache_control: None,
        }],
        None,
        Some(StoredTokenUsage {
            prompt_tokens: None,
            input_tokens: 100,
            output_tokens: 10,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
            request_elapsed_ms: None,
        }),
    );
    session.add_message_ext(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".to_string(),
            cache_control: None,
        }],
        None,
        Some(StoredTokenUsage {
            prompt_tokens: None,
            input_tokens: 200,
            output_tokens: 20,
            cache_read_input_tokens: Some(150),
            cache_creation_input_tokens: Some(25),
            request_elapsed_ms: None,
        }),
    );

    let totals = session.token_usage_totals();
    assert_eq!(totals.messages_with_token_usage, 2);
    assert_eq!(totals.input_tokens, 300);
    assert_eq!(totals.output_tokens, 30);
    assert_eq!(totals.cache_reported_input_tokens, 200);
    assert_eq!(totals.cache_read_input_tokens, 150);
    assert_eq!(totals.cache_creation_input_tokens, 25);
}

#[test]
fn test_create_marks_debug_when_test_session_env_enabled() {
    let _env_lock = lock_env();
    let _test_flag = EnvVarGuard::set("JCODE_TEST_SESSION", "1");

    let s1 = Session::create(None, None);
    assert!(s1.is_debug);

    let s2 = Session::create_with_id("session_test_1".to_string(), None, None);
    assert!(s2.is_debug);
}

#[test]
fn test_create_not_debug_when_test_session_env_disabled() {
    let _env_lock = lock_env();
    let _test_flag = EnvVarGuard::set("JCODE_TEST_SESSION", "0");

    let s = Session::create(None, None);
    assert!(!s.is_debug);
}

#[test]
fn test_recover_crashed_sessions_preserves_debug_flag() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-recover-debug-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let _test_flag = EnvVarGuard::set("JCODE_TEST_SESSION", "0");

    let mut crashed = Session::create_with_id(
        "session_recover_debug_source".to_string(),
        None,
        Some("debug source".to_string()),
    );
    crashed.is_debug = true;
    crashed.mark_crashed(Some("test crash".to_string()));
    crashed.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }],
    );
    crashed.save()?;

    let recovered_ids = recover_crashed_sessions()?;
    assert_eq!(recovered_ids.len(), 1);

    let recovered = Session::load(&recovered_ids[0])?;
    assert!(recovered.is_debug);
    Ok(())
}

#[test]
fn test_recover_crashed_sessions_by_ids_restores_only_selected_group() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-recover-selected-crash-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let _test_flag = EnvVarGuard::set("JCODE_TEST_SESSION", "0");

    let now = Utc::now();
    for (id, active_at) in [
        ("session_selected_crash", now),
        (
            "session_stale_unselected_crash",
            now - chrono::Duration::minutes(5),
        ),
    ] {
        let mut crashed = Session::create_with_id(id.to_string(), None, Some(id.to_string()));
        crashed.mark_crashed(Some("test crash".to_string()));
        crashed.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("message from {id}"),
                cache_control: None,
            }],
        );
        crashed.last_active_at = Some(active_at);
        crashed.save()?;
    }

    let recovered_ids = recover_crashed_sessions_by_ids(&["session_selected_crash".to_string()])?;
    assert_eq!(recovered_ids.len(), 1);

    let recovered = Session::load(&recovered_ids[0])?;
    assert_eq!(
        recovered.parent_id.as_deref(),
        Some("session_selected_crash")
    );
    let stale = Session::load("session_stale_unselected_crash")?;
    assert!(matches!(stale.status, SessionStatus::Crashed { .. }));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn streaming_guard_creates_visible_macos_sleep_assertion() {
    let _lock = lock_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set("JCODE_HOME", temp.path());

    let reason = "Jcode streaming model response";
    let owner = format!("pid {}(", std::process::id());
    let owns_streaming_assertion = |output: &str| {
        output
            .lines()
            .any(|line| line.contains(&owner) && line.contains(reason))
    };
    {
        let _streaming = StreamingGuard::new("session_power");

        let output = jcode_env::command("pmset")
            .args(["-g", "assertions"])
            .output()
            .expect("pmset -g assertions should run on macOS");
        assert!(output.status.success(), "pmset should succeed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            owns_streaming_assertion(&stdout),
            "pmset output should show this process's streaming assertion; output was:\n{stdout}"
        );
    }

    let output = jcode_env::command("pmset")
        .args(["-g", "assertions"])
        .output()
        .expect("pmset -g assertions should run on macOS");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !owns_streaming_assertion(&stdout),
        "this process's streaming assertion should be released after guard drop; output was:\n{stdout}"
    );
}

#[test]
fn cache_prompt_totals_preserve_mixed_provider_accounting_and_legacy_unknown() {
    let mut session = Session::create_with_id("cache_prompt_totals".into(), None, None);
    for usage in [
        // Inclusive OpenAI input: read and write are subsets.
        StoredTokenUsage {
            prompt_tokens: Some(10_000),
            input_tokens: 10_000,
            output_tokens: 100,
            cache_read_input_tokens: Some(6_000),
            cache_creation_input_tokens: Some(2_000),
            request_elapsed_ms: Some(1_234),
        },
        // Anthropic uncached input: read and write are disjoint.
        StoredTokenUsage {
            prompt_tokens: Some(10_000),
            input_tokens: 1_000,
            output_tokens: 100,
            cache_read_input_tokens: Some(7_000),
            cache_creation_input_tokens: Some(2_000),
            request_elapsed_ms: Some(1_234),
        },
    ] {
        let json = serde_json::to_string(&usage).unwrap();
        let restored: StoredTokenUsage = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.prompt_tokens, Some(10_000));
        assert_eq!(restored.request_elapsed_ms, Some(1_234));
        session.add_message_ext(Role::Assistant, vec![], None, Some(restored));
    }
    let totals = session.token_usage_totals();
    assert_eq!(totals.cache_prompt_tokens, Some(20_000));
    assert_eq!(totals.cache_reported_input_tokens, 11_000);
    assert_eq!(totals.cache_read_input_tokens, 13_000);
    assert_eq!(totals.cache_creation_input_tokens, 4_000);
    let legacy: StoredTokenUsage = serde_json::from_str(r#"{"input_tokens":10000,"output_tokens":100,"cache_read_input_tokens":6000,"cache_creation_input_tokens":2000}"#).unwrap();
    assert_eq!(legacy.prompt_tokens, None);
    assert_eq!(legacy.request_elapsed_ms, None);
    session.add_message_ext(Role::Assistant, vec![], None, Some(legacy));
    assert_eq!(session.token_usage_totals().cache_prompt_tokens, None);
    assert_eq!(session.token_usage_totals().cache_read_input_tokens, 19_000);
}

#[test]
fn hosted_handoff_rebuilds_provider_history_before_first_append() -> Result<()> {
    let mut session = Session::create_with_id("handoff".into(), None, None);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "Read the file".into(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "call_1".into(),
            name: "read".into(),
            input: serde_json::json!({"file_path": "README.md"}),
            thought_signature: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "call_1".into(),
            content: "Hello".into(),
            is_error: None,
        }],
    );

    // Gateway handoff resumes directly from JSON, without a disk load or new user message.
    let mut resumed: Session = serde_json::from_str(&serde_json::to_string(&session)?)?;
    assert_eq!(resumed.provider_messages().len(), 3);
    assert_eq!(
        serde_json::to_value(resumed.provider_messages())?,
        serde_json::to_value(session.messages_for_provider_uncached())?
    );
    assert_eq!(
        resumed.provider_message_prefix_hashes(),
        session.provider_message_prefix_hashes()
    );
    Ok(())
}
