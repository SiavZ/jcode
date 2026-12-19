// Purpose: Check first-save policy, full transcript persistence, compaction, route state and startup projections.
// Invariants: Leave untouched sessions transient and preserve explicitly prepared content and legacy field defaults.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/snapshots.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/initial_context.rs
// ├── crates/jcode-base/src/session/journal.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/remote_startup_snapshot.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn untouched_session_is_not_persisted_until_real_conversation_starts() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-lazy-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let id = "session_untouched_lazy_save";
    let mut session = Session::create_with_id(id.to_string(), None, None);
    session.is_debug = false; // Model an ordinary user record inside this private fixture.
    assert!(session.ensure_initial_session_context_message());
    session.save()?;
    assert!(!session_path(id)?.exists());

    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;
    assert!(session_path(id)?.exists());
    Ok(())
}

#[test]
fn empty_fork_is_persisted_before_first_visible_message() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let mut child = Session::create(Some("session_empty_parent".into()), None);
    child.append_fork_notice("session_empty_parent", "empty parent");
    assert_eq!(child.visible_conversation_message_count(), 0);
    child.save()?;

    let restored = Session::load(&child.id)?;
    assert_eq!(restored.parent_id.as_deref(), Some("session_empty_parent"));
    assert_eq!(restored.visible_conversation_message_count(), 0);
    assert!(
        restored
            .messages
            .last()
            .unwrap()
            .content_preview()
            .contains("forked")
    );
    assert!(!session_path("session_empty_parent")?.exists());
    Ok(())
}

#[test]
fn session_created_with_title_is_persisted_before_first_visible_message() -> Result<()> {
    // Regression for #1144: `Session::create(_, Some(title))` was skipped by
    // the untouched-session gate, so later lookups by id found nothing.
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-titled-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let id = "session_titled_eager_save";
    let mut session = Session::create_with_id(id.to_string(), None, Some("review".to_string()));
    assert!(session.ensure_initial_session_context_message());
    session.save()?;
    assert!(session_path(id)?.exists());

    let stub = Session::load_startup_stub(id)?;
    assert_eq!(stub.title.as_deref(), Some("review"));
    Ok(())
}

#[test]
fn test_save_persists_full_session_content() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_save_persist_test".to_string(),
        None,
        Some("save fidelity test".to_string()),
    );

    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "tool_1".to_string(),
            content: "OPENROUTER_API_KEY=sk-or-v1-abcdefghijklmnopqrstuvwxyz0123456789".to_string(),
            is_error: None,
        }],
    );

    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "tool_2".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({
                "command": "echo ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123"
            }),
            thought_signature: None,
        }],
    );

    session.save()?;

    let loaded = Session::load("session_save_persist_test")?;

    let ContentBlock::ToolResult { content, .. } = &loaded.messages[0].content[0] else {
        return Err(anyhow!("expected tool result block"));
    };
    assert!(content.contains("sk-or-v1-abcdefghijklmnopqrstuvwxyz0123456789"));
    assert!(!content.contains("[REDACTED_SECRET]"));

    let ContentBlock::ToolUse { input, .. } = &loaded.messages[1].content[0] else {
        return Err(anyhow!("expected tool use block"));
    };
    let input_str = input.to_string();
    assert!(input_str.contains("ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123"));
    assert!(!input_str.contains("[REDACTED_SECRET]"));
    Ok(())
}

#[test]
fn test_save_persists_compaction_state() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-compaction-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_compaction_persist_test".to_string(),
        None,
        Some("compaction persistence test".to_string()),
    );
    session.compaction = Some(
        StoredCompactionState {
            summary_text: "saved summary".to_string(),
            openai_encrypted_content: None,
            covers_up_to_turn: 8,
            original_turn_count: 8,
            compacted_count: 8,
        }
        .into(),
    );

    session.save()?;

    let loaded = Session::load("session_compaction_persist_test")?;
    assert_eq!(loaded.compaction, session.compaction);
    Ok(())
}

/// A metadata-only stub (no transcript, no compaction loaded) that is saved
/// through the journal must not erase the owner's compaction summary. Doing so
/// made the next resume/split see the whole transcript and emergency-compact it.
#[test]
fn test_startup_stub_save_preserves_compaction_state() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-stub-compaction-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let id = "session_stub_compaction_test";
    let mut owner = Session::create_with_id(id.to_string(), None, Some("owner".to_string()));
    for i in 0..4 {
        owner.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("message {i}"),
                cache_control: None,
            }],
        );
    }
    owner.save()?;
    // Compaction lands in the journal, as it does for a live large session.
    owner.compaction = Some(
        StoredCompactionState {
            summary_text: "owner summary".to_string(),
            openai_encrypted_content: None,
            covers_up_to_turn: 3,
            original_turn_count: 3,
            compacted_count: 3,
        }
        .into(),
    );
    owner.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "after compaction".into(),
            cache_control: None,
        }],
    );
    owner.save()?;
    // A later append marks compaction unchanged, so the stub, which reads only
    // the latest journal metadata, never sees the summary.
    owner.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "reply".into(),
            cache_control: None,
        }],
    );
    owner.save()?;

    let mut stub = Session::load_startup_stub(id)?;
    stub.compaction = None;
    stub.last_pid = Some(1);
    stub.save()?;
    let mut stub = Session::load_startup_stub(id)?;
    assert!(stub.messages.is_empty());
    stub.save()?;

    let loaded = Session::load(id)?;
    assert_eq!(loaded.compaction, owner.compaction);
    assert_eq!(loaded.messages.len(), 6);
    Ok(())
}

#[test]
fn test_save_persists_provider_key() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-provider-key-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_provider_key_persist_test".to_string(),
        None,
        Some("provider key persistence test".to_string()),
    );
    session.provider_key = Some("opencode".to_string());
    session.model = Some("anthropic/claude-sonnet-4".to_string());

    session.save()?;

    let loaded = Session::load("session_provider_key_persist_test")?;
    assert_eq!(loaded.provider_key.as_deref(), Some("opencode"));
    assert_eq!(loaded.model.as_deref(), Some("anthropic/claude-sonnet-4"));
    Ok(())
}

#[test]
fn test_save_persists_reasoning_effort() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-reasoning-effort-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_reasoning_effort_persist_test".to_string(),
        None,
        Some("reasoning effort persistence test".to_string()),
    );
    session.model = Some("gpt-5.4".to_string());
    session.reasoning_effort = Some("xhigh".to_string());

    session.save()?;

    let loaded = Session::load("session_reasoning_effort_persist_test")?;
    assert_eq!(loaded.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(loaded.reasoning_effort.as_deref(), Some("xhigh"));
    Ok(())
}

#[test]
fn context_cap_survives_snapshot_journal_and_startup_loaders() -> Result<()> {
    let _env_lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().as_os_str());
    let id = "session_context_cap_persist_test";
    let mut session = Session::create_with_id(id.into(), None, Some("cap test".into()));
    session.context_cap = Some(40_000);
    // Large metadata changes use the journal rather than rewriting a snapshot.
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "x".repeat(2 * 1024 * 1024),
            cache_control: None,
        }],
    );
    session.save()?;
    let assert_loaders = |cap| -> Result<()> {
        assert_eq!(Session::load(id)?.context_cap, cap);
        assert_eq!(Session::load_startup_stub(id)?.context_cap, cap);
        assert_eq!(Session::load_for_remote_startup(id)?.context_cap, cap);
        Ok(())
    };
    assert_loaders(Some(40_000))?;
    session.context_cap = Some(80_000);
    session.save()?;
    assert!(session_journal_path(id)?.exists());
    assert_loaders(Some(80_000))?;
    session.context_cap = None;
    session.save()?;
    assert_loaders(None)?;
    // Force a full snapshot after clearing the override.
    session.replace_messages(session.messages.clone());
    session.save()?;
    assert_loaders(None)?;
    Ok(())
}

#[test]
fn original_working_dir_survives_snapshot_journal_and_startup_loaders() -> Result<()> {
    let _env_lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().as_os_str());
    let id = "session_original_working_dir_test";
    let mut session = Session::create_with_id(id.into(), None, None);
    session.working_dir = Some("/projects/start".into());
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "x".repeat(2 * 1024 * 1024),
            cache_control: None,
        }],
    );
    session.save()?;
    session.original_working_dir = session.working_dir.clone();
    session.working_dir = Some("/projects/current".into());
    session.save()?;
    assert!(session_journal_path(id)?.exists());
    for loaded in [
        Session::load(id)?,
        Session::load_startup_stub(id)?,
        Session::load_for_remote_startup(id)?,
    ] {
        assert_eq!(
            loaded.original_working_dir.as_deref(),
            Some("/projects/start")
        );
        assert_eq!(loaded.working_dir.as_deref(), Some("/projects/current"));
    }
    Ok(())
}

#[test]
fn context_cap_missing_is_backward_compatible_for_all_snapshot_types() -> Result<()> {
    let session = Session::create_with_id("session_context_cap_legacy".into(), None, None);
    let value = serde_json::to_value(&session)?;
    assert!(value.get("context_cap").is_none());
    assert_eq!(
        serde_json::from_value::<Session>(value.clone())?.context_cap,
        None
    );
    let stub = serde_json::from_value::<SessionStartupStub>(value.clone())?;
    assert_eq!(Session::session_from_startup_stub(stub).context_cap, None);
    let snapshot = serde_json::from_value::<RemoteStartupSessionSnapshot>(value)?;
    assert_eq!(
        Session::session_from_remote_startup_snapshot(snapshot).context_cap,
        None
    );
    let mut meta = serde_json::to_value(session.journal_meta())?;
    meta.as_object_mut().unwrap().remove("context_cap");
    assert_eq!(
        serde_json::from_value::<SessionJournalMeta>(meta)?.context_cap,
        None
    );
    Ok(())
}
