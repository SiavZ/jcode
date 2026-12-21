// Purpose: Verify environment retention, large metadata saves and provider route replay.
// Invariants: Preserve append behavior beyond the environment cap and distinguish missing legacy routes from explicit changes.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/journal_metadata.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/lifecycle.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

/// Resuming a long session records an env snapshot. Past the retention cap
/// that used to force a full rewrite of a tens-of-MB snapshot on every
/// resume. It must append to the journal instead, and trim only when a
/// checkpoint rewrites the snapshot anyway.
#[test]
fn env_snapshot_past_cap_appends_instead_of_rewriting_snapshot() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-env-snapshot-append-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_env_snapshot_append";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.append_stored_message(StoredMessage {
        id: "msg_env_1".to_string(),
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hello".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: Some(Utc::now()),
        tool_duration_ms: None,
        token_usage: None,
    });
    let snapshot = |reason: &str| EnvSnapshot {
        captured_at: Utc::now(),
        reason: reason.to_string(),
        session_id: session_id.to_string(),
        working_dir: None,
        provider: "openai".to_string(),
        model: "gpt-5.4".to_string(),
        jcode_version: "test".to_string(),
        jcode_git_hash: None,
        jcode_git_dirty: None,
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        pid: 1,
        is_selfdev: false,
        is_debug: false,
        is_canary: false,
        testing_build: None,
        working_git: None,
    };
    for i in 0..MAX_ENV_SNAPSHOTS {
        session.record_env_snapshot(snapshot(&format!("fill{i}")));
    }
    session.save()?;

    let snapshot_path = storage_paths::session_path(session_id)?;
    let journal_path = session_journal_path_from_snapshot(&snapshot_path);
    let snapshot_bytes = std::fs::read(&snapshot_path)?;

    session.record_env_snapshot(snapshot("resume"));
    session.save()?;

    assert_eq!(
        std::fs::read(&snapshot_path)?,
        snapshot_bytes,
        "recording one env snapshot past the cap must not rewrite the snapshot"
    );
    assert!(journal_path.exists(), "the new env snapshot is journaled");

    let loaded = Session::load(session_id)?;
    assert_eq!(
        loaded.env_snapshots.last().map(|s| s.reason.as_str()),
        Some("resume")
    );
    Ok(())
}

/// Resuming a large session changes metadata (status, pid). That used to
/// rewrite the whole multi-MB snapshot on every resume. It must journal the
/// change instead, and both full and startup-stub loads must see it.
#[test]
fn metadata_change_on_large_session_is_journaled_not_rewritten() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-meta-journal-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_meta_journal_large";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    let big = "x".repeat(64 * 1024);
    for i in 0..24 {
        session.append_stored_message(StoredMessage {
            id: format!("msg_{i}"),
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: big.clone(),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: Some(Utc::now()),
            tool_duration_ms: None,
            token_usage: None,
        });
    }
    session.save()?;
    let snapshot_path = storage_paths::session_path(session_id)?;
    let before = std::fs::read(&snapshot_path)?;
    assert!(before.len() as u64 >= 1024 * 1024, "fixture must be large");

    session.custom_title = Some("renamed".to_string());
    session.status = SessionStatus::Closed;
    session.save()?;

    assert_eq!(
        std::fs::read(&snapshot_path)?,
        before,
        "a metadata change must not rewrite a large snapshot"
    );
    let full = Session::load(session_id)?;
    assert_eq!(full.custom_title.as_deref(), Some("renamed"));
    assert!(matches!(full.status, SessionStatus::Closed));
    let stub = Session::load_startup_stub(session_id)?;
    assert_eq!(stub.custom_title.as_deref(), Some("renamed"));
    assert!(matches!(stub.status, SessionStatus::Closed));
    Ok(())
}

fn assert_persisted_route(session_id: &str, expected: Option<&str>) -> Result<()> {
    assert_eq!(
        Session::load(session_id)?.route_api_method.as_deref(),
        expected
    );
    assert_eq!(
        Session::load_startup_stub(session_id)?
            .route_api_method
            .as_deref(),
        expected
    );
    assert_eq!(
        Session::load_for_remote_startup(session_id)?
            .route_api_method
            .as_deref(),
        expected
    );
    Ok(())
}

fn route_journal_roundtrip(large: bool) -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let session_id = "session_route_journal";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.provider_key = Some("openai".into());
    session.model = Some("same-model".into());
    session.route_api_method = Some("account:first".into());
    session.append_stored_message(StoredMessage {
        id: "message".into(),
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "x".repeat(if large { 2 * 1024 * 1024 } else { 10 }),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: Some(Utc::now()),
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save()?;
    let path = storage_paths::session_path(session_id)?;
    let before = std::fs::read(&path)?;
    // Selecting the very same account manually changes only its policy. It
    // must still write a journal entry, and old sessions must default to exact.
    for automatic in [false, true, false] {
        session.allow_account_failover = automatic;
        session.save()?;
        for loaded in [
            Session::load(session_id)?,
            Session::load_startup_stub(session_id)?,
            Session::load_for_remote_startup(session_id)?,
        ] {
            assert_eq!(loaded.allow_account_failover, automatic);
            assert_eq!(loaded.route_api_method, session.route_api_method);
        }
    }
    for route in [Some("account:second"), Some("account:third"), None] {
        session.route_api_method = route.map(str::to_string);
        session.save()?;
        assert_persisted_route(session_id, route)?;
        if large {
            assert_eq!(std::fs::read(&path)?, before);
            assert!(session_journal_path(session_id)?.exists());
        } else {
            // Small metadata updates keep the snapshot self-contained.
            let snapshot: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            assert_eq!(snapshot["route_api_method"].as_str(), route);
        }
    }
    Ok(())
}

#[test]
fn route_journal_small_session_roundtrip() -> Result<()> {
    route_journal_roundtrip(false)
}

#[test]
fn route_journal_large_session_roundtrip() -> Result<()> {
    route_journal_roundtrip(true)
}

#[test]
fn route_journal_legacy_entries_preserve_snapshot_and_prior_journal_route() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let session_id = "session_route_legacy_journal";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.route_api_method = Some("account:snapshot".into());
    session.title = Some("legacy route test".into());
    session.save()?;
    // Metadata-only entries at or before the checkpoint timestamp are stale.
    session.updated_at += chrono::Duration::seconds(1);
    let mut legacy = serde_json::to_value(session.journal_meta())?;
    legacy.as_object_mut().unwrap().remove("route_api_method");
    legacy
        .as_object_mut()
        .unwrap()
        .remove("route_api_method_present");
    let legacy_line = serde_json::json!({"meta": legacy}).to_string();
    let path = session_journal_path(session_id)?;
    std::fs::write(&path, format!("{legacy_line}\n"))?;
    assert_persisted_route(session_id, Some("account:snapshot"))?;

    session.route_api_method = Some("account:journal".into());
    let current_line = serde_json::json!({"meta": session.journal_meta()}).to_string();
    // A downgraded writer can append legacy metadata after new metadata.
    std::fs::write(&path, format!("{current_line}\n{legacy_line}\n"))?;
    assert_persisted_route(session_id, Some("account:journal"))?;

    session.route_api_method = None;
    let cleared_line = serde_json::json!({"meta": session.journal_meta()}).to_string();
    std::fs::write(
        &path,
        format!("{current_line}\n{cleared_line}\n{legacy_line}\n"),
    )?;
    assert_persisted_route(session_id, None)?;
    Ok(())
}
