// Purpose: Exercise SQLite session conversion and cross-store fallback after database read failures.
// Invariants: A damaged store must not suppress a valid alternative or silently hide a final import failure.
// Outbound module/file tree:
// crates/jcode-base/src/import/sqlite_resume_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import_sqlite_budget_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/opencode_db.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: rusqlite [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn unreadable_opencode_db_does_not_block_other_store_resumes() {
    let _lock = crate::storage::lock_test_env();
    for wal in [false, true] {
        let temp = tempfile::TempDir::new().unwrap();
        let _home = HomeGuard::set(temp.path());
        let external = temp.path().join("external");
        let db = external.join(".local/share/opencode/opencode.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        if wal {
            let writer = temp.path().join("writer/opencode.db");
            let f = fixture(&writer);
            f.0.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
            add(&f, 0, "committed only in WAL");
            std::fs::copy(&writer, &db).unwrap();
            std::fs::copy(
                writer.with_file_name("opencode.db-wal"),
                db.with_file_name("opencode.db-wal"),
            )
            .unwrap();
        } else {
            std::fs::write(&db, b"this is not a sqlite database").unwrap();
        }
        let session_id = "22222222-3333-4444-5555-666666666666";
        let transcript = external.join(format!(
            ".cursor/projects/tmp-fallback/agent-transcripts/{session_id}/{session_id}.jsonl"
        ));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"cursor fallthrough\"}]}}\n").unwrap();
        assert_eq!(
            import_external_resume_id(session_id).unwrap(),
            Some(imported_cursor_session_id(session_id))
        );

        let legacy =
            external.join(".local/share/opencode/storage/session/global/ses_fallback.json");
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(
            &legacy,
            r#"{"id":"ses_fallback","directory":"/tmp/demo","title":"Legacy"}"#,
        )
        .unwrap();
        assert_eq!(
            import_external_resume_id("ses_fallback").unwrap(),
            Some(imported_opencode_session_id("ses_fallback"))
        );
        assert_eq!(
            import_opencode_session("ses_fallback").unwrap().id,
            imported_opencode_session_id("ses_fallback")
        );

        let pi = external.join(".pi/agent/sessions/project/fallback.jsonl");
        std::fs::create_dir_all(pi.parent().unwrap()).unwrap();
        std::fs::write(&pi, concat!(
            "{\"type\":\"session\",\"id\":\"pi-fallback\",\"timestamp\":\"2026-04-05T19:00:00Z\",\"cwd\":\"/tmp/pi\"}\n",
            "{\"type\":\"message\",\"timestamp\":\"2026-04-05T19:00:02Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hello pi\"}]}}\n"
        )).unwrap();
        let pi_path = pi.to_str().unwrap();
        assert_eq!(
            import_external_resume_id(pi_path).unwrap(),
            Some(imported_pi_session_id(pi_path))
        );
        for error in [
            import_external_resume_id("ses_missing").unwrap_err(),
            import_opencode_session("ses_missing").unwrap_err(),
        ] {
            let detail = format!("{error:#}");
            assert!(
                detail.contains(if wal { "nonempty WAL" } else { "database" }),
                "{detail}"
            );
        }
        assert!(!db.with_file_name("opencode.db-shm").exists());
    }
}

fn opencode_text_messages(session: &Session) -> Vec<(Role, String)> {
    session
        .messages
        .iter()
        .map(|m| {
            let text = m
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            (m.role.clone(), text)
        })
        .collect()
}

#[test]
fn test_import_opencode_sqlite_session() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = HomeGuard::set(temp.path());
    let db = temp
        .path()
        .join("external/.local/share/opencode/opencode.db");
    drop(crate::opencode_db::fixture::standard(&db));

    let imported = import_opencode_session("ses_main").unwrap();
    assert_eq!(imported.id, imported_opencode_session_id("ses_main"));
    assert_eq!(imported.provider_key.as_deref(), Some("anthropic"));
    assert_eq!(imported.model.as_deref(), Some("claude-x"));
    assert_eq!(imported.working_dir.as_deref(), Some("/tmp/oc-main"));
    assert_eq!(imported.title.as_deref(), Some("Main task"));
    assert_eq!(
        opencode_text_messages(&imported),
        vec![
            (Role::User, "hello opencode".to_string()),
            (Role::Assistant, "hi from assistant".to_string()),
        ]
    );

    // Resume targets pointing at the database path route to the DB loader.
    let target = jcode_session_types::ResumeTarget::OpenCodeSession {
        session_id: "ses_old".to_string(),
        session_path: db.to_string_lossy().to_string(),
    };
    let resolved = resolve_resume_target_to_jcode(&target).unwrap();
    assert_eq!(
        resolved,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_opencode_session_id("ses_old")
        }
    );
    assert_eq!(
        import_external_resume_id("ses_main").unwrap(),
        Some(imported_opencode_session_id("ses_main"))
    );
}

#[test]
fn unreadable_opencode_db_does_not_block_other_stores() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = HomeGuard::set(temp.path());
    let external = temp.path().join("external");
    let db = external.join(".local/share/opencode/opencode.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, b"not a sqlite database").unwrap();
    let session_id = "22222222-3333-4444-5555-666666666666";
    let transcript = external.join(format!(
        ".cursor/projects/tmp-demo/agent-transcripts/{session_id}/{session_id}.jsonl"
    ));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(
        &transcript,
        "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    assert_eq!(
        import_external_resume_id(session_id).unwrap(),
        Some(imported_cursor_session_id(session_id))
    );
    let legacy = external.join(".local/share/opencode/storage/session/global");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(
        legacy.join("ses_legacy.json"),
        r#"{"id":"ses_legacy","directory":"/tmp/demo","title":"Legacy"}"#,
    )
    .unwrap();
    assert_eq!(
        import_opencode_session("ses_legacy").unwrap().id,
        imported_opencode_session_id("ses_legacy")
    );
    // With no other match, the database error still surfaces.
    assert!(import_external_resume_id("ses_missing").is_err());
    assert!(import_opencode_session("ses_missing").is_err());
}

#[test]
fn sqlite_history_read_failure_falls_back_and_is_preserved_when_no_copy_exists() {
    let _guard = crate::storage::lock_test_env();
    let id = "22222222-3333-4444-5555-666666666666";
    for source in ["legacy", "cursor", "missing"] {
        let temp = tempfile::tempdir().unwrap();
        let _home = HomeGuard::set(temp.path());
        let external = temp.path().join("external");
        let db = crate::opencode_db::db_path().unwrap();
        let f = Fixture::create(&db);
        f.session(id, None, "Broken history", "/fixture", "p", "m", 1, None)
            .message(id, "broken-message", "user", 1);
        f.0.execute_batch("DROP TABLE part").unwrap();
        drop(f);
        assert!(crate::opencode_db::load_session(&db, id).unwrap().is_some());
        assert!(format!("{:#}", import_opencode_db_session(&db, id).unwrap_err()).contains("part"));
        if source == "legacy" {
            let store = external.join(".local/share/opencode/storage");
            for (relative, value) in [
                (
                    format!("session/global/{id}.json"),
                    json!({"id":id,"title":"Readable legacy"}),
                ),
                (
                    format!("message/{id}/message.json"),
                    json!({"id":"legacy-message","role":"user"}),
                ),
                (
                    "part/legacy-message/part.json".into(),
                    json!({"type":"text","text":"legacy history survives"}),
                ),
            ] {
                let path = store.join(relative);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, value.to_string()).unwrap();
            }
            assert_eq!(
                import_external_resume_id(id).unwrap(),
                Some(imported_opencode_session_id(id))
            );
            let session = import_opencode_session(id).unwrap();
            assert!(
                texts(&session)
                    .iter()
                    .any(|text| text.contains("legacy history survives"))
            );
        } else if source == "cursor" {
            let path = external.join(format!(
                ".cursor/projects/fallback/agent-transcripts/{id}/{id}.jsonl"
            ));
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"cursor history survives\"}]}}\n").unwrap();
            assert_eq!(
                import_external_resume_id(id).unwrap(),
                Some(imported_cursor_session_id(id))
            );
        } else {
            for error in [
                import_external_resume_id(id).unwrap_err(),
                import_opencode_session(id).unwrap_err(),
            ] {
                assert!(format!("{error:#}").contains("part"));
            }
            assert!(Session::load(&imported_opencode_session_id(id)).is_err());
        }
    }
}
