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

/// One save sat in a journal `open` and the whole daemon stopped answering.
/// Only access to that session may wait, and never on a Tokio worker.
#[cfg(unix)]
#[test]
fn stalled_journal_open_only_delays_its_own_session() -> Result<()> {
    use std::sync::mpsc::channel;
    use std::time::Duration;

    let _env_lock = lock_env();
    let temp_home = tempfile::Builder::new()
        .prefix("jcode-session-stalled-save-test-")
        .tempdir()
        .map_err(|e| anyhow!(e))?;
    let _home = EnvVarGuard::set("JCODE_HOME", temp_home.path().as_os_str());
    let session = |id: &str| {
        let mut session = Session::create_with_id(id.to_string(), None, None);
        add_text(&mut session, "first");
        session
    };

    let mut stalled = session("session_stalled_test");
    stalled.save()?;
    let mut copy = stalled.clone();
    let mut rewound = stalled.clone();
    add_text(&mut stalled, "second");
    let mut unrelated = session("session_unrelated_test");
    unrelated.save()?;
    add_text(&mut unrelated, "second");

    // Opening a FIFO for append blocks until a reader arrives.
    let journal = session_journal_path("session_stalled_test")?;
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

    let stalled_save = runtime.spawn(async move { stalled.save() });
    let ran_during_open = timer_runs();
    // The same session waits, whichever way it is reached.
    let same_load = runtime.spawn(async {
        Session::load("session_stalled_test").map(|session| session.messages.len())
    });
    let ran_during_load = timer_runs();
    let same_save = runtime.spawn(async move { copy.save() });
    let ran_during_save = timer_runs();
    let same_rewind = runtime.spawn(async move { rewound.persist_conversation_rewind() });
    let ran_during_rewind = timer_runs();
    // Another session saves and loads as usual.
    let (other_tx, other) = channel();
    runtime.spawn(async move {
        let result = unrelated
            .save()
            .and_then(|()| Session::load("session_unrelated_test"))
            .map(|session| session.messages.len());
        let _ = other_tx.send(result);
    });
    let other = other.recv_timeout(wait);
    let same_session_waited = !stalled_save.is_finished()
        && !same_load.is_finished()
        && !same_save.is_finished()
        && !same_rewind.is_finished();

    // Release the open, then stop the runtime, before anything can fail: a
    // dropped runtime waits forever for a worker that is still in `open`.
    // Moving the FIFO away first gives the waiting accesses a normal journal.
    let released = journal.with_extension("released");
    std::fs::rename(&journal, &released)?;
    let (line_tx, line) = channel();
    std::thread::spawn(move || line_tx.send(std::fs::read_to_string(released)));
    let line = line.recv_timeout(wait);
    let results = runtime.block_on(async {
        tokio::time::timeout(wait, async {
            (
                stalled_save.await,
                same_load.await,
                same_save.await,
                same_rewind.await,
            )
        })
        .await
    });
    runtime.shutdown_timeout(wait);

    assert!(ran_during_open, "a stalled open stopped the timer");
    assert!(ran_during_load, "a waiting load stopped the timer");
    assert!(ran_during_save, "a waiting save stopped the timer");
    assert!(ran_during_rewind, "a waiting rewind stopped the timer");
    assert!(
        same_session_waited,
        "the stalled session was accessed concurrently"
    );
    let other = other.expect("a stalled save blocked an unrelated session");
    assert_eq!(other?, 2);
    let (stalled_result, load_result, save_result, rewind_result) = results?;
    stalled_result??;
    load_result??;
    save_result??;
    rewind_result??;
    // Each save appended its one new message exactly once.
    let unrelated_line = std::fs::read_to_string(session_journal_path("session_unrelated_test")?)?;
    for line in [line??, unrelated_line] {
        assert_eq!(line.lines().count(), 1);
        let entry: serde_json::Value = serde_json::from_str(&line)?;
        let appended = entry["append_messages"].as_array().map(Vec::len);
        assert_eq!(appended, Some(1), "{line}");
        assert!(line.contains("second"));
    }
    Ok(())
}

#[cfg(unix)]
fn add_text(session: &mut Session, text: &str) {
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: text.to_string(),
            cache_control: None,
        }],
    );
}
