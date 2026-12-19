// Purpose: Exercise torn snapshots, corrupt and glued entries, interrupted checkpoints and duplicate IDs.
// Invariants: Recover valid tails without duplicating history and heal corrupt journals on the next save.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/journal_recovery.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_save_appends_journal_and_load_replays_it() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-journal-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_journal_append_test".to_string(),
        None,
        Some("journal append test".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "first".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    let snapshot_path = session_path("session_journal_append_test")?;
    let journal_path = session_journal_path("session_journal_append_test")?;
    assert!(snapshot_path.exists());
    assert!(!journal_path.exists());

    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    assert!(journal_path.exists());
    let journal = std::fs::read_to_string(&journal_path)?;
    assert!(journal.contains("second"));

    let loaded = Session::load("session_journal_append_test")?;
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[1].content_preview(), "second");
    Ok(())
}

#[test]
fn test_save_checkpoints_after_full_mutation_and_clears_journal() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-checkpoint-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let mut session = Session::create_with_id(
        "session_journal_checkpoint_test".to_string(),
        None,
        Some("checkpoint test".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "one".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "two".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    let journal_path = session_journal_path("session_journal_checkpoint_test")?;
    assert!(journal_path.exists());

    session.truncate_messages(1);
    session.title = Some("checkpointed title".to_string());
    session.save()?;

    assert!(!journal_path.exists());

    let loaded = Session::load("session_journal_checkpoint_test")?;
    assert_eq!(loaded.title.as_deref(), Some("checkpointed title"));
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.messages[0].content_preview(), "one");
    Ok(())
}

#[test]
fn test_journal_replay_skips_corrupt_line_and_keeps_tail() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-journal-corrupt-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_journal_corrupt_tail_test";
    let mut session = Session::create_with_id(
        session_id.to_string(),
        None,
        Some("corrupt journal test".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "first".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    // Two good journal entries.
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "third".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    // Corrupt the middle line (torn write) but keep the final line intact.
    let journal_path = session_journal_path(session_id)?;
    let journal = std::fs::read_to_string(&journal_path)?;
    let lines: Vec<&str> = journal.lines().collect();
    assert_eq!(lines.len(), 2);
    let torn = &lines[0][..lines[0].len() / 2];
    std::fs::write(&journal_path, format!("{}\n{}\n", torn, lines[1]))?;

    // The last prompt ("third") must survive even though an earlier journal
    // line is unparseable.
    let loaded = Session::load(session_id)?;
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[0].content_preview(), "first");
    assert_eq!(loaded.messages[1].content_preview(), "third");

    let remote = Session::load_for_remote_startup(session_id)?;
    assert_eq!(remote.messages.len(), 2);
    assert_eq!(remote.messages[1].content_preview(), "third");
    Ok(())
}

fn text_block(text: &str) -> ContentBlock {
    ContentBlock::Text {
        text: text.to_string(),
        cache_control: None,
    }
}

/// #1632: a process killed between writing the checkpoint snapshot and
/// deleting the journal must not duplicate the journaled messages on the next
/// load, and later genuinely-new journal entries must still replay.
#[test]
fn test_interrupted_checkpoint_does_not_duplicate_journal_messages() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-journal-interrupted-checkpoint-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_interrupted_checkpoint_test";
    let mut session = Session::create_with_id(session_id.to_string(), None, Some("t".into()));
    session.add_message(Role::User, vec![text_block("start")]);
    session.save()?;

    session.add_message(
        Role::Assistant,
        vec![ContentBlock::ToolUse {
            id: "toolu_1".into(),
            name: "bash".into(),
            input: serde_json::json!({"command": "ls"}),
            thought_signature: None,
        }],
    );
    session.save()?;
    session.add_message(
        Role::User,
        vec![ContentBlock::ToolResult {
            tool_use_id: "toolu_1".into(),
            content: "ok".into(),
            is_error: None,
        }],
    );
    session.save()?;

    let journal_path = session_journal_path(session_id)?;
    let stale_journal = std::fs::read_to_string(&journal_path)?;
    assert_eq!(stale_journal.lines().count(), 2);

    // Checkpoint, then put the journal back as if the delete never happened.
    session.mark_messages_full_dirty();
    session.save()?;
    assert!(!journal_path.exists());
    std::fs::write(&journal_path, &stale_journal)?;

    let loaded = Session::load(session_id)?;
    assert_eq!(
        loaded.messages.len(),
        3,
        "journal replay duplicated messages"
    );
    let remote = Session::load_for_remote_startup(session_id)?;
    assert_eq!(remote.messages.len(), 3);

    // A genuinely new entry after the stale prefix still replays.
    let mut resumed = loaded;
    resumed.add_message(Role::Assistant, vec![text_block("after restart")]);
    resumed.save()?;
    let reloaded = Session::load(session_id)?;
    assert_eq!(reloaded.messages.len(), 4);
    assert_eq!(reloaded.messages[3].content_preview(), "after restart");
    let mut ids: Vec<_> = reloaded.messages.iter().map(|m| m.id.clone()).collect();
    ids.dedup();
    assert_eq!(ids.len(), 4);
    Ok(())
}

/// #1632: snapshots that were already written with duplicated messages (by
/// builds before idempotent replay) are repaired on load and on the next save.
#[test]
fn test_load_repairs_snapshot_with_duplicated_message_ids() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-duplicate-ids-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_duplicate_ids_test";
    let mut session = Session::create_with_id(session_id.to_string(), None, Some("t".into()));
    session.add_message(Role::User, vec![text_block("one")]);
    session.add_message(Role::Assistant, vec![text_block("two")]);
    let dup = session.messages[1].clone();
    session.messages.push(dup);
    session.mark_messages_full_dirty();
    session.save()?;

    let mut loaded = Session::load(session_id)?;
    assert_eq!(loaded.messages.len(), 2);
    loaded.save()?;
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(session_path(session_id)?)?)?;
    assert_eq!(raw["messages"].as_array().map(Vec::len), Some(2));
    Ok(())
}

#[test]
fn test_journal_replay_salvages_glued_entries_on_torn_line() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-journal-glued-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_journal_glued_test";
    let mut session = Session::create_with_id(
        session_id.to_string(),
        None,
        Some("glued journal test".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "first".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "third".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    // Simulate a torn append glued to the next complete entry: half of entry 1
    // followed (no newline) by all of entry 2 on the same line.
    let journal_path = session_journal_path(session_id)?;
    let journal = std::fs::read_to_string(&journal_path)?;
    let lines: Vec<&str> = journal.lines().collect();
    assert_eq!(lines.len(), 2);
    let torn = &lines[0][..lines[0].len() / 2];
    std::fs::write(&journal_path, format!("{}{}\n", torn, lines[1]))?;

    // The glued complete entry ("third") must be salvaged from the corrupt line.
    let loaded = Session::load(session_id)?;
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[0].content_preview(), "first");
    assert_eq!(loaded.messages[1].content_preview(), "third");
    Ok(())
}

#[test]
fn all_session_loaders_recover_torn_utf8_snapshot_from_backup() -> Result<()> {
    let _env_lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().as_os_str());
    let id = "session_torn_snapshot";
    let mut session = Session::create_with_id(id.into(), None, Some("recover".into()));
    session.add_message(Role::User, vec![text_block("last saved")]);
    session.save()?;
    let path = session_path(id)?;
    let snapshot = std::fs::read(&path)?;
    std::fs::write(path.with_extension("bak"), &snapshot)?;
    for load in [
        Session::load,
        Session::load_for_remote_startup,
        Session::load_startup_stub,
    ] {
        std::fs::write(&path, b"{\"title\":\"\xf0\x9f")?;
        assert_eq!(load(id)?.title, session.title);
        assert_eq!(std::fs::read(&path)?, snapshot);
    }
    Ok(())
}

#[test]
fn journal_replay_recovers_after_torn_utf8() -> Result<()> {
    let _env_lock = lock_env();
    let home = tempfile::tempdir()?;
    let _home = EnvVarGuard::set("JCODE_HOME", home.path().as_os_str());
    let id = "session_torn_utf8";
    let mut session = Session::create_with_id(id.into(), None, Some("utf8".into()));
    session.add_message(Role::User, vec![text_block("first")]);
    session.save()?;
    session.model = Some("new-model".into());
    session.add_message(Role::Assistant, vec![text_block("after tear")]);
    session.save()?;
    let path = session_journal_path(id)?;
    let entry = std::fs::read(&path)?;
    for separator in [b"".as_slice(), b"\n"] {
        let torn = b"{\"meta\":{\"title\":\"\xf0\x9f";
        std::fs::write(&path, [torn.as_slice(), separator, &entry].concat())?;
        for loaded in [Session::load(id)?, Session::load_for_remote_startup(id)?] {
            assert_eq!(loaded.messages.len(), 2);
            assert_eq!(loaded.messages[1].content_preview(), "after tear");
        }
        assert_eq!(Session::load_startup_stub(id)?.model, session.model);
    }
    // A real read failure must not look like a journal with no valid entries.
    std::fs::remove_file(&path)?;
    std::fs::create_dir(&path)?;
    assert!(Session::load(id).is_err());
    assert!(Session::load_for_remote_startup(id).is_err());
    assert!(Session::load_startup_stub(id).is_err());
    Ok(())
}

#[test]
fn test_corrupt_journal_heals_via_checkpoint_on_next_save() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-journal-heal-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_journal_heal_test";
    let mut session = Session::create_with_id(
        session_id.to_string(),
        None,
        Some("heal journal test".to_string()),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "first".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;
    session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "second".to_string(),
            cache_control: None,
        }],
    );
    session.save()?;

    // Corrupt the only journal line.
    let journal_path = session_journal_path(session_id)?;
    let journal = std::fs::read_to_string(&journal_path)?;
    let line = journal.lines().next().unwrap_or_default();
    std::fs::write(&journal_path, &line[..line.len() / 2])?;

    let mut loaded = Session::load(session_id)?;
    assert_eq!(loaded.messages.len(), 1);

    // A forensic backup of the corrupt journal is kept.
    let backup_path = journal_path.with_extension("corrupt.jsonl");
    assert!(backup_path.exists());

    // The next save checkpoints a full snapshot and removes the corrupt journal,
    // so the bad line is never replayed again.
    loaded.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "after heal".to_string(),
            cache_control: None,
        }],
    );
    loaded.save()?;
    assert!(!journal_path.exists());

    let reloaded = Session::load(session_id)?;
    assert_eq!(reloaded.messages.len(), 2);
    assert_eq!(reloaded.messages[1].content_preview(), "after heal");
    Ok(())
}
