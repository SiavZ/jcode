// Purpose: Exercise compaction omission and compatibility with older journal encodings and fixture readers.
// Invariants: Retain unchanged compaction across loaders, apply replacements and keep explicit compatibility fixtures opt-in.
// Outbound module/file tree:
// crates/jcode-base/src/session_tests/cases/journal_compaction.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persist_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/session_tests/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

fn big_compaction(tag: &str) -> std::sync::Arc<crate::session::StoredCompactionState> {
    crate::session::StoredCompactionState {
        summary_text: String::new(),
        openai_encrypted_content: Some(format!("{tag}{}", "e".repeat(300 * 1024)).into()),
        covers_up_to_turn: 3,
        original_turn_count: 3,
        compacted_count: 3,
    }
    .into()
}

/// Multi-MB compaction state must not be repeated in every journal entry
/// (that overflowed the journal cap on each save and forced full rewrites),
/// yet every load path must still see the current compaction.
#[test]
fn journal_entries_elide_unchanged_compaction_but_loads_keep_it() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-compaction-elide-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());

    let session_id = "session_compaction_elide";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    let msg = |i: usize| StoredMessage {
        id: format!("m{i}"),
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: format!("hello {i}"),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: Some(Utc::now()),
        tool_duration_ms: None,
        token_usage: None,
    };
    session.append_stored_message(msg(0));
    session.compaction = Some(big_compaction("A"));
    session.save()?; // first save: snapshot carries compaction

    let snapshot_path = storage_paths::session_path(session_id)?;
    let journal_path = session_journal_path_from_snapshot(&snapshot_path);
    for i in 1..6 {
        session.append_stored_message(msg(i));
        session.save()?;
    }
    let journal_len = std::fs::metadata(&journal_path)
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(
        journal_len > 0 && journal_len < 64 * 1024,
        "unchanged compaction must be elided from journal entries (journal {journal_len} bytes)"
    );

    let full = Session::load(session_id)?;
    assert_eq!(full.messages.len(), 6);
    assert_eq!(full.compaction, Some(big_compaction("A")));
    let stub = Session::load_startup_stub(session_id)?;
    assert_eq!(stub.compaction, Some(big_compaction("A")));
    let remote = Session::load_for_remote_startup(session_id)?;
    assert_eq!(remote.compaction, Some(big_compaction("A")));

    // A changed compaction is written and wins on reload.
    session.compaction = Some(big_compaction("B"));
    session.append_stored_message(msg(6));
    session.save()?;
    session.append_stored_message(msg(7));
    session.save()?;
    let reloaded = Session::load(session_id)?;
    assert_eq!(reloaded.compaction, Some(big_compaction("B")));
    assert_eq!(reloaded.messages.len(), 8);

    // Clearing compaction is persisted too (not mistaken for "unchanged").
    let mut cleared = reloaded;
    cleared.compaction = None;
    cleared.append_stored_message(msg(8));
    cleared.save()?;
    assert_eq!(Session::load(session_id)?.compaction, None);
    Ok(())
}

/// Journals written before the elision flag existed carry the full
/// compaction in every entry and must still load unchanged.
#[test]
fn legacy_journal_entries_with_inline_compaction_still_load() -> Result<()> {
    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-compaction-legacy-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let session_id = "session_compaction_legacy";
    let mut session = Session::create_with_id(session_id.to_string(), None, None);
    session.append_stored_message(StoredMessage {
        id: "m0".into(),
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "hi".into(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: Some(Utc::now()),
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save()?;
    let snapshot_path = storage_paths::session_path(session_id)?;
    let journal_path = session_journal_path_from_snapshot(&snapshot_path);
    // Hand-write a legacy-format entry (no compaction_unchanged field).
    let mut meta = serde_json::to_value(session.journal_meta())?;
    meta["compaction"] = serde_json::to_value(big_compaction("L"))?;
    meta.as_object_mut().unwrap().remove("compaction_unchanged");
    // Replay ignores entries not newer than the snapshot.
    meta["updated_at"] = serde_json::to_value(Utc::now() + chrono::Duration::seconds(5))?;
    let line = serde_json::json!({ "meta": meta });
    std::fs::write(&journal_path, format!("{line}\n"))?;
    assert_eq!(
        Session::load(session_id)?.compaction,
        Some(big_compaction("L"))
    );
    assert_eq!(
        Session::load_startup_stub(session_id)?.compaction,
        Some(big_compaction("L"))
    );
    Ok(())
}

/// Fixture writer for the old-binary compatibility check. Writes a session
/// with large compaction followed by journal entries that elide it. Runs only
/// when JCODE_COMPAT_FIXTURE_HOME is set.
#[test]
#[ignore]
fn write_compaction_elision_compat_fixture() -> Result<()> {
    let Some(home) = jcode_env::var_os("JCODE_COMPAT_FIXTURE_HOME") else {
        return Ok(());
    };
    let _env_lock = lock_env();
    let _home = EnvVarGuard::set("JCODE_HOME", &home);
    let mut session = Session::create_with_id("session_compat_fixture_1".to_string(), None, None);
    for i in 0..4 {
        session.append_stored_message(StoredMessage {
            id: format!("m{i}"),
            role: Role::User,
            content: vec![ContentBlock::Text {
                text: format!("compat {i}"),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: Some(Utc::now()),
            tool_duration_ms: None,
            token_usage: None,
        });
        if i == 0 {
            session.compaction = Some(big_compaction("C"));
        }
        session.save()?;
    }
    Ok(())
}

/// Reader half of the compatibility check: after an older binary has loaded
/// and re-saved the fixture, every message must still be present.
#[test]
#[ignore]
fn read_compaction_elision_compat_fixture() -> Result<()> {
    let Some(home) = jcode_env::var_os("JCODE_COMPAT_FIXTURE_HOME") else {
        return Ok(());
    };
    let _env_lock = lock_env();
    let _home = EnvVarGuard::set("JCODE_HOME", &home);
    let session = Session::load("session_compat_fixture_1")?;
    let ids: Vec<_> = session.messages.iter().map(|m| m.id.clone()).collect();
    for i in 0..4 {
        assert!(ids.contains(&format!("m{i}")), "message m{i} lost: {ids:?}");
    }
    println!(
        "COMPAT messages={} compaction_present={}",
        session.messages.len(),
        session.compaction.is_some()
    );
    Ok(())
}

/// The daemon stopped answering while one save sat in a journal `open` and
/// another waited for the lock that save held. Loads and rewinds take the same
/// lock. None of them may hold a worker.
#[cfg(unix)]
#[test]
fn stalled_journal_open_leaves_the_runtime_responsive() -> Result<()> {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-stalled-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let text = |text: &str| {
        vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }]
    };

    let mut stalled =
        Session::create_with_id("session_stalled_journal_test".to_string(), None, None);
    stalled.add_message(Role::User, text("first"));
    stalled.save()?;
    stalled.add_message(Role::Assistant, text("second"));
    let mut queued = Session::create_with_id("session_queued_save_test".to_string(), None, None);
    queued.add_message(Role::User, text("queued"));
    let mut rewound = Session::create_with_id("session_rewound_test".to_string(), None, None);
    rewound.add_message(Role::User, text("rewound"));
    rewound.save()?;

    // Opening a FIFO for append blocks until a reader arrives.
    let journal = session_journal_path("session_stalled_journal_test")?;
    assert!(
        jcode_env::command("mkfifo")
            .arg(&journal)
            .status()?
            .success()
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let wait = Duration::from_secs(5);
    let timer_runs = || {
        let (ping_tx, ping) = channel();
        runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let _ = ping_tx.send(());
        });
        ping.recv_timeout(wait).is_ok()
    };

    // First everything waits for the lock, as the second worker did.
    let lock = crate::session::persistence::REWIND_PERSIST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let (entered_tx, entered) = channel();
    let stalled_entered = entered_tx.clone();
    let load_entered = entered_tx.clone();
    let rewind_entered = entered_tx.clone();
    let stalled_save = runtime.spawn(async move {
        let _ = stalled_entered.send(());
        stalled.save()
    });
    let stalled_ran = entered.recv_timeout(wait).is_ok();
    let queued_save = runtime.spawn(async move {
        let _ = entered_tx.send(());
        queued.save()
    });
    let queued_ran = entered.recv_timeout(wait).is_ok();
    let load = runtime.spawn(async move {
        let _ = load_entered.send(());
        Session::load("session_rewound_test").map(|session| session.messages.len())
    });
    let load_ran = entered.recv_timeout(wait).is_ok();
    let rewind = runtime.spawn(async move {
        let _ = rewind_entered.send(());
        rewound.persist_conversation_rewind()
    });
    let rewind_ran = entered.recv_timeout(wait).is_ok();
    let timer_ran_during_lock_wait = timer_runs();
    let all_waited = !stalled_save.is_finished()
        && !queued_save.is_finished()
        && !load.is_finished()
        && !rewind.is_finished();
    drop(lock);
    // Then the first save sits in the journal open, as the first worker did.
    let timer_ran_during_open = timer_runs();
    let open_stalled = !stalled_save.is_finished();

    // Release the open, then stop the runtime, before anything can fail: a
    // dropped runtime waits forever for a worker that is still in `open`.
    let (line_tx, line) = channel();
    std::thread::spawn(move || line_tx.send(std::fs::read_to_string(journal)));
    let line = line.recv_timeout(wait);
    let results = runtime.block_on(async {
        tokio::time::timeout(wait, async {
            (
                stalled_save.await,
                queued_save.await,
                load.await,
                rewind.await,
            )
        })
        .await
    });
    runtime.shutdown_timeout(wait);

    assert!(stalled_ran, "the first save never started");
    assert!(
        queued_ran,
        "a save waiting for the lock held the only worker"
    );
    assert!(load_ran, "a queued save held the only worker");
    assert!(rewind_ran, "a waiting load held the only worker");
    assert!(timer_ran_during_lock_wait, "a rewind stopped the timer");
    assert!(all_waited, "something did not wait for the lock");
    assert!(timer_ran_during_open, "a stalled open stopped the timer");
    assert!(open_stalled, "the journal open did not stall");
    let (stalled_result, queued_result, load_result, rewind_result) = results?;
    stalled_result??;
    queued_result??;
    assert_eq!(load_result??, 1);
    rewind_result??;
    // The stalled save appended its one new message exactly once.
    let line = line??;
    assert_eq!(line.lines().count(), 1);
    let entry: serde_json::Value = serde_json::from_str(&line)?;
    let appended = entry["append_messages"].as_array().map(Vec::len);
    assert_eq!(appended, Some(1), "{line}");
    assert!(line.contains("second"));
    let loaded = Session::load("session_queued_save_test")?;
    assert_eq!(loaded.messages.len(), 1);
    assert_eq!(loaded.messages[0].content_preview(), "queued");
    Ok(())
}
