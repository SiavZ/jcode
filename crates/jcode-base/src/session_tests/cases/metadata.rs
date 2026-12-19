// Purpose: Check system prompts, agent profiles, generated titles and account pins through persistence.
// Invariants: Preserve empty and absent values and keep old snapshots readable without newer account fields.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/metadata.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/instruction_sources.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn system_prompt_persists_before_first_message_and_across_metadata_updates() -> Result<()> {
    let _lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    for prompt in ["custom system prompt", ""] {
        let mut session = Session::create(None, None);
        assert_eq!(session.system_prompt, None);
        session.system_prompt = Some(prompt.into());
        session.save()?;
        assert_eq!(
            Session::load(&session.id)?.system_prompt.as_deref(),
            Some(prompt)
        );
        assert_eq!(
            Session::load_startup_stub(&session.id)?
                .system_prompt
                .as_deref(),
            Some(prompt)
        );
        // Unchanged prompt survives metadata-only journal persistence too.
        session.model = Some("test-model".into());
        session.save()?;
        assert_eq!(
            Session::load(&session.id)?.system_prompt.as_deref(),
            Some(prompt)
        );
        session.system_prompt = Some("replacement".into());
        session.save()?;
        assert_eq!(
            Session::load_startup_stub(&session.id)?
                .system_prompt
                .as_deref(),
            Some("replacement")
        );
        session.system_prompt = None;
        session.save()?;
        assert_eq!(Session::load(&session.id)?.system_prompt, None);
    }
    Ok(())
}

#[test]
fn system_prompt_missing_in_legacy_session_defaults_to_none() -> Result<()> {
    let session = Session::create_with_id("legacy-prompt-test".into(), None, None);
    let json = serde_json::to_value(&session)?;
    assert!(json.get("system_prompt").is_none());
    let restored: Session = serde_json::from_value(json)?;
    assert_eq!(restored.system_prompt, None);
    assert_eq!(restored.agent_profile, None);
    Ok(())
}

#[test]
fn agent_profile_persists_empty_session_journal_and_partial_loads() -> Result<()> {
    let _lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path());
    let profile = crate::agent_profile::AgentProfile {
        name: "writer".into(),
        instructions: "  Frozen profile instructions.\n".into(),
        instruction_sources: vec![crate::instruction_sources::InstructionSourceSnapshot {
            id: "file:/snapshot/preferred-tools.md".into(),
            kind: crate::instruction_sources::InstructionSourceKind::PreferredTools,
            label: "Global Preferred Tools (~/.jcode/preferred-tools.md)".into(),
            path: Some("/snapshot/preferred-tools.md".into()),
            content: "Frozen preferred-tool guidance".into(),
            priority: 1,
        }],
    };
    let mut session = Session::create(None, None);
    session.agent_profile = Some(profile.clone());
    session.save()?;
    for restored in [
        Session::load(&session.id)?,
        Session::load_startup_stub(&session.id)?,
        Session::load_for_remote_startup(&session.id)?,
    ] {
        assert_eq!(restored.agent_profile.as_ref(), Some(&profile));
        assert_eq!(restored.system_prompt, None);
    }
    // An unchanged profile survives a metadata journal entry.
    session.model = Some("profile-model".into());
    session.save()?;
    assert_eq!(
        Session::load_startup_stub(&session.id)?.agent_profile,
        Some(profile)
    );
    // Changing instructions under the same name is a snapshot-worthy change.
    session.agent_profile.as_mut().unwrap().instructions = "replacement".into();
    session.save()?;
    assert_eq!(
        Session::load_for_remote_startup(&session.id)?.agent_profile,
        session.agent_profile
    );
    session.agent_profile = None;
    session.save()?;
    assert_eq!(Session::load(&session.id)?.agent_profile, None);
    Ok(())
}

#[test]
fn first_visible_user_prompt_becomes_the_generated_title() {
    let mut session = Session::create_with_id("session_prompt_title_1".to_string(), None, None);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "<system-reminder>\n# Session Context\n</system-reminder>".into(),
            cache_control: None,
        }],
    );
    session.add_message_with_display_role(
        Role::User,
        vec![ContentBlock::Text {
            text: "background finished".into(),
            cache_control: None,
        }],
        Some(StoredDisplayRole::BackgroundTask),
    );
    assert_eq!(session.title, None);
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "<transcription>\nFix the   sidebar names\n</transcription>".into(),
            cache_control: None,
        }],
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "second prompt".into(),
            cache_control: None,
        }],
    );
    assert_eq!(session.display_title(), Some("Fix the sidebar names"));

    session.rename_title(Some("Custom".into()));
    assert_eq!(session.display_title(), Some("Custom"));
}

#[test]
fn account_pins_persist_through_snapshot_and_journal() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-account-pins-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_account_pins_roundtrip";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.save_prepared()?;

    // Second save goes through the journal meta path.
    let fox = AccountPin::new("claude-fox", Some("fox@example.com".to_string()));
    session
        .account_pins
        .insert("claude".to_string(), fox.clone());
    session.account_failover = Some(false);
    session
        .account_failover_home
        .insert("claude".to_string(), AccountPin::new("claude-otter", None));
    session.save_prepared()?;

    let loaded = Session::load(session_id)?;
    assert_eq!(loaded.account_pins.get("claude"), Some(&fox));
    assert_eq!(loaded.account_failover, Some(false));
    assert_eq!(
        loaded
            .account_failover_home
            .get("claude")
            .map(|p| p.label.as_str()),
        Some("claude-otter")
    );

    let remote = Session::load_for_remote_startup(session_id)?;
    assert_eq!(remote.account_pins.get("claude"), Some(&fox));
    assert_eq!(remote.account_failover, Some(false));

    // Old session JSON without the fields still loads with empty defaults.
    let old: Session = serde_json::from_str(
        r#"{"id":"old","parent_id":null,"title":null,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z","messages":[]}"#,
    )?;
    assert!(old.account_pins.is_empty());
    assert_eq!(old.account_failover, None);
    assert!(old.account_failover_home.is_empty());
    Ok(())
}
