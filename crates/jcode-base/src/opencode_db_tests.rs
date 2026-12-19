// Purpose: Verify metadata, retained history, row ownership and SQL work for large text parts.
// Invariants: Filter invalid rows before applying retention and borrow the full part without per-chunk SQL work.
// Outbound module/file tree:
// crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/messages.rs
// ├── crates/jcode-base/src/opencode_db/retention.rs
// ├── crates/jcode-base/src/opencode_db/search_tests.rs
// ├── crates/jcode-base/src/opencode_db/wal_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: rusqlite [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/opencode_db_tests.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/opencode_db/search_tests.rs
// └── crates/jcode-base/src/opencode_db/wal_tests.rs
use super::*;

fn fixture_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("opencode.db")
}

#[test]
fn opencode_db_bounded_preview_filters_damage_before_limits() {
    for large in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture_path(&dir);
        let db = fixture::standard(&path);
        for n in 0..45 {
            let id = format!("preview_{n:02}");
            let text = if large {
                format!("healthy-{n:02} {}", "界".repeat(10_000))
            } else {
                format!("healthy-{n:02} λ")
            };
            db.message("ses_main", &id, "user", 1000 + n).text(
                "ses_main",
                &id,
                &format!("part_{n:02}"),
                &text,
            );
        }
        for n in 0..41 {
            let id = format!("broken_{n:02}");
            db.message("ses_main", &id, "user", 10_000 + n);
            db.0.execute("UPDATE message SET data = '{' WHERE id = ?1", [&id])
                .unwrap();
        }
        db.text("ses_main", "preview_44", "aaa_broken", "unused");
        db.0.execute("UPDATE part SET data = '{' WHERE id = 'aaa_broken'", [])
            .unwrap();
        db.text(
            "ses_old",
            "preview_44",
            "aaa_foreign",
            &"FOREIGN ".repeat(6000),
        );
        drop(db);
        let before = std::fs::read(&path).unwrap();
        let preview = load_preview_messages(&path, "ses_main")
            .expect("damaged newer rows must not hide the healthy preview tail");
        assert_eq!(preview.last().unwrap().id, "preview_44");
        assert!(preview.iter().all(|message| {
            message.text.starts_with("healthy-")
                && !message.text.contains("FOREIGN")
                && message.text.len() <= 16 * 1024
        }));
        assert!(
            preview
                .iter()
                .map(|message| message.text.len())
                .sum::<usize>()
                <= 128 * 1024
        );
        if large {
            assert!(!preview.is_empty() && preview.len() < 40);
        } else {
            assert_eq!(preview.len(), 40);
            assert_eq!(preview[0].id, "preview_05");
            assert_eq!(preview.last().unwrap().text, "healthy-44 λ");
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn opencode_db_metadata_fallback_skips_invalid_json() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::standard(&path);
    for (id, data) in [
        ("bad", "{"),
        ("missing", r#"{"role":"user"}"#),
        (
            "null",
            r#"{"role":"assistant","providerID":null,"modelID":null}"#,
        ),
    ] {
        db.message("ses_main", id, "user", 0);
        db.0.execute("UPDATE message SET data = ?1 WHERE id = ?2", [data, id])
            .unwrap();
    }
    for model in [None, Some("{"), Some(r#"{"providerID":null,"id":null}"#)] {
        db.0.execute(
            "UPDATE session SET model = ?1 WHERE id = 'ses_main'",
            [model],
        )
        .unwrap();
        let before = std::fs::read(&path).unwrap();
        let sessions = list_sessions(&path, 10).expect("damaged metadata must not hide sessions");
        assert_eq!(sessions.len(), 2);
        let session = load_session(&path, "ses_main").unwrap().unwrap();
        assert_eq!(session.provider_id.as_deref(), Some("p"));
        assert_eq!(session.model_id.as_deref(), Some("m"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn opencode_db_retention_skips_malformed_json_before_caps() {
    for broken_message in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture_path(&dir);
        let db = fixture::standard(&path);
        if broken_message {
            db.message("ses_main", "bad", "user", 300).text(
                "ses_main",
                "bad",
                "bad_part",
                "not a valid turn",
            );
            db.0.execute("UPDATE message SET data = '{' WHERE id = 'bad'", [])
                .unwrap();
        } else {
            db.text("ses_main", "msg_b", "bad_part", "unused");
            db.0.execute("UPDATE part SET data = '{' WHERE id = 'bad_part'", [])
                .unwrap();
        }
        drop(db);
        let before = std::fs::read(&path).unwrap();
        let retained = load_import_messages(&path, "ses_main", 1, 1024, 256)
            .expect("damaged JSON must not discard the retained tail");
        assert_eq!(retained.messages.len(), 1);
        assert_eq!(retained.messages[0].text, "hi from assistant");
        assert_eq!(retained.omitted, 1);
        let preview = load_messages(&path, "ses_main", Some(1)).unwrap();
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0].text, "hi from assistant");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn opencode_db_part_ownership_precedes_history_and_import_caps() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::standard(&path);
    db.text("ses_old", "msg_b", "aaa_foreign", &"FOREIGN ".repeat(1000));
    drop(db);
    let before = std::fs::read(&path).unwrap();
    for include_tools in [false, true] {
        let messages = load_search_messages(&path, "ses_main", include_tools).unwrap();
        assert_eq!(messages.len(), 2);
        assert!(
            messages
                .iter()
                .all(|message| !message.text.contains("FOREIGN"))
        );
    }
    let retained = load_import_messages(&path, "ses_main", 1, 1024, 256).unwrap();
    assert_eq!(retained.messages.len(), 1);
    assert_eq!(retained.messages[0].text, "hi from assistant");
    assert_eq!(retained.omitted, 1);
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn opencode_db_lists_top_level_unarchived_by_recency() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = fixture_path(&dir);
    drop(fixture::standard(&path));
    let sessions = list_sessions(&path, 50).unwrap();
    let ids: Vec<_> = sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["ses_main", "ses_old"]);
    let main = &sessions[0];
    assert_eq!(main.provider_id.as_deref(), Some("anthropic"));
    assert_eq!(main.model_id.as_deref(), Some("claude-x"));
    assert_eq!(main.directory.as_deref(), Some("/tmp/oc-main"));
    assert_eq!(main.title.as_deref(), Some("Main task"));
    assert_eq!(main.message_count, 2);
    assert_eq!(main.updated_at.timestamp_millis(), 3_000_000);
    assert_eq!(list_sessions(&path, 1).unwrap().len(), 1);
}

#[test]
fn opencode_db_messages_keep_only_real_text_parts_in_order() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = fixture_path(&dir);
    drop(fixture::standard(&path));
    let messages = load_messages(&path, "ses_main", None).unwrap();
    let got: Vec<_> = messages
        .iter()
        .map(|m| (m.role.as_str(), m.text.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("user", "hello opencode"),
            ("assistant", "hi from assistant")
        ]
    );
    let preview = load_messages(&path, "ses_main", Some(1)).unwrap();
    assert_eq!(preview.len(), 1);
    assert!(load_session(&path, "ses_main").unwrap().is_some());
    assert!(load_session(&path, "nope").unwrap().is_none());
}

/// Live check against a copy of a real OpenCode database. Run with
/// `OPENCODE_DB_LIVE=/path/to/copy/opencode.db cargo test -p jcode-base --lib -- --ignored opencode_db_live`.
#[test]
#[ignore]
fn opencode_db_live_snapshot() {
    let Some(path) = jcode_env::var_os("OPENCODE_DB_LIVE").map(PathBuf::from) else {
        return;
    };
    let start = std::time::Instant::now();
    let sessions = list_sessions(&path, 10_000).unwrap();
    let list_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = std::time::Instant::now();
    let _ = list_sessions(&path, 100).unwrap();
    let list100_ms = start.elapsed().as_secs_f64() * 1000.0;
    let pick = sessions.iter().max_by_key(|s| s.message_count).unwrap();
    let start = std::time::Instant::now();
    let session = crate::import::import_opencode_db_session(&path, &pick.id).unwrap();
    let import_ms = start.elapsed().as_secs_f64() * 1000.0;
    let messages = load_messages(&path, &pick.id, None).unwrap();
    let with_text = messages
        .iter()
        .filter(|m| !m.text.trim().is_empty())
        .count();
    eprintln!(
        "LIVE listed={} list_ms={list_ms:.1} list100_ms={list100_ms:.1} session={} db_message_count={} loaded_user_assistant={} imported_messages={} with_text={} import_ms={import_ms:.1}",
        sessions.len(),
        pick.id,
        pick.message_count,
        messages.len(),
        session.messages.len(),
        with_text
    );
}

#[test]
fn large_part_scan_uses_constant_sql_work_and_borrows_the_full_payload() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::Fixture::create(&path);
    db.session("scale", None, "Scale", "/fixture", "p", "m", 1, None)
        .message("scale", "message", "user", 1);
    for (id, bytes) in [("small", 1024 * 1024), ("large", 4 * 1024 * 1024)] {
        db.text("scale", "message", id, &"x".repeat(bytes));
    }
    let mut statement =
        db.0.prepare("SELECT CAST(json_extract(data, '$.text') AS BLOB) FROM part WHERE id = ?1")
            .unwrap();
    let mut work = Vec::new();
    for (id, expected) in [("small", 1024 * 1024), ("large", 4 * 1024 * 1024)] {
        let before = statement.get_status(rusqlite::StatementStatus::VmStep);
        let mut visits = 0;
        scan_import_part(&mut statement, id, |text| {
            visits += 1;
            assert_eq!(text.len(), expected);
            assert!(text.bytes().all(|byte| byte == b'x'));
        })
        .unwrap();
        assert_eq!(
            visits, 1,
            "one extraction per scan, independent of part size"
        );
        work.push(statement.get_status(rusqlite::StatementStatus::VmStep) - before);
    }
    assert!(
        work[1] <= work[0] + 10,
        "SQL steps grew with payload: {work:?}"
    );
}

#[test]
fn opencode_db_preview_skips_malformed_messages_before_applying_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::standard(&path);
    db.message("ses_main", "msg_bad", "user", 300).text(
        "ses_main",
        "msg_bad",
        "prt_bad",
        "invalid message",
    );
    db.0.execute(
        "UPDATE message SET data = 'not-json' WHERE id = 'msg_bad'",
        [],
    )
    .unwrap();
    drop(db);
    let before = std::fs::read(&path).unwrap();
    let messages = load_messages(&path, "ses_main", Some(1))
        .expect("malformed message metadata must not discard the valid preview");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].id, "msg_b");
    assert_eq!(messages[0].text, "hi from assistant");
    for include_tools in [false, true] {
        let messages = load_search_messages(&path, "ses_main", include_tools).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text, "hello opencode");
        assert!(messages[1].text.contains("hi from assistant"));
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn opencode_db_optional_metadata_requires_strings_without_losing_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = fixture_path(&dir);
    let db = fixture::standard(&path);
    db.0.execute(
        "UPDATE session SET model = ?1 WHERE id = 'ses_main'",
        [r#"{"id":17,"providerID":{}}"#],
    )
    .unwrap();
    db.0.execute(
        "UPDATE message SET data = ?1 WHERE id = 'msg_a'",
        [r#"{"role":"user","providerID":false,"modelID":["invalid"]}"#],
    )
    .unwrap();
    drop(db);
    let session = load_session(&path, "ses_main").unwrap().unwrap();
    assert_eq!(session.provider_id.as_deref(), Some("p"));
    assert_eq!(session.model_id.as_deref(), Some("m"));
    assert_eq!(list_sessions(&path, 50).unwrap().len(), 2);
    for messages in [
        load_messages(&path, "ses_main", None).unwrap(),
        load_preview_messages(&path, "ses_main").unwrap(),
        load_search_messages(&path, "ses_main", true).unwrap(),
        load_import_messages(&path, "ses_main", 40, 128 * 1024, 16 * 1024)
            .unwrap()
            .messages,
    ] {
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].text, "hello opencode");
        assert_eq!(messages[0].provider_id, None);
        assert_eq!(messages[0].model_id, None);
    }
}

#[path = "opencode_db/search_tests.rs"]
mod search_tests;
#[path = "opencode_db/wal_tests.rs"]
mod wal_tests;
