// Purpose: Exercise Pi, OpenCode, Codex and Cursor import through files and picker resume targets.
// Invariants: Recover expected IDs and conversation order and preserve local turns on repeated Pi resume.
// Outbound module/file tree:
// crates/jcode-base/src/import/transcript_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/import/opencode.rs
// ├── crates/jcode-base/src/import/transcripts.rs
// ├── crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_import_pi_session_creates_jcode_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let pi_dir = temp.path().join("external/.pi/agent/sessions/project");
    std::fs::create_dir_all(&pi_dir).unwrap();
    let session_path = pi_dir.join("session.jsonl");
    std::fs::write(
            &session_path,
            concat!(
                "{\"type\":\"session\",\"id\":\"pi-session-1\",\"timestamp\":\"2026-04-05T19:00:00Z\",\"cwd\":\"/tmp/pi-demo\"}\n",
                "{\"type\":\"model_change\",\"timestamp\":\"2026-04-05T19:00:01Z\",\"provider\":\"pi\",\"modelId\":\"pi-model\"}\n",
                "{\"type\":\"message\",\"timestamp\":\"2026-04-05T19:00:02Z\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hello pi\"}]}}\n",
                "{\"type\":\"message\",\"timestamp\":\"2026-04-05T19:00:03Z\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"hi back\"}]}}\n"
            ),
        )
        .unwrap();

    let imported = import_pi_session(&session_path.to_string_lossy()).unwrap();
    assert_eq!(
        imported.id,
        imported_pi_session_id(&session_path.to_string_lossy())
    );
    assert_eq!(imported.provider_key.as_deref(), Some("pi"));
    assert_eq!(imported.model.as_deref(), Some("pi-model"));
    assert_eq!(imported.working_dir.as_deref(), Some("/tmp/pi-demo"));
    assert_eq!(imported.messages.len(), 2);
}

#[test]
fn repeated_pi_path_resume_preserves_local_turn_after_bounded_import() -> Result<()> {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir()?;
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let path = temp.path().join("pi.jsonl");
    let turn = r#"{"type":"message","message":{"role":"user","content":"external"}}"#;
    let turns = format!("{turn}\n").repeat(200);
    std::fs::write(&path, format!("{{\"type\":\"session\"}}\n{turns}"))?;
    let path = path.to_str().unwrap();
    let id = import_external_resume_id(path)?.unwrap();
    let mut session = Session::load(&id)?;
    assert_eq!(session.messages.len(), IMPORT_HISTORY_MAX_MESSAGES + 1);
    append_text_message(&mut session, Role::User, "local turn".into(), None);
    session.save()?;

    assert_eq!(
        import_external_resume_id(path)?.as_deref(),
        Some(id.as_str())
    );
    let resumed = Session::load(&id)?;
    assert_eq!(
        resumed.messages.last().unwrap().content_preview(),
        "local turn"
    );
    assert_eq!(
        import_pi_session(path)?.messages.last().unwrap().id,
        resumed.messages.last().unwrap().id
    );
    std::fs::write(path, "")?;
    assert_eq!(import_external_resume_id(path)?, Some(id));
    Ok(())
}

#[test]
fn test_import_opencode_session_creates_jcode_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let session_dir = temp
        .path()
        .join("external/.local/share/opencode/storage/session/global");
    let message_dir = temp
        .path()
        .join("external/.local/share/opencode/storage/message/ses_test_opencode");
    let user_part_dir = temp
        .path()
        .join("external/.local/share/opencode/storage/part/msg-user");
    let assistant_part_dir = temp
        .path()
        .join("external/.local/share/opencode/storage/part/msg-assistant");
    std::fs::create_dir_all(&session_dir).unwrap();
    std::fs::create_dir_all(&message_dir).unwrap();
    std::fs::create_dir_all(&user_part_dir).unwrap();
    std::fs::create_dir_all(&assistant_part_dir).unwrap();

    std::fs::write(
        session_dir.join("ses_test_opencode.json"),
        concat!(
            "{",
            "\"id\":\"ses_test_opencode\",",
            "\"directory\":\"/tmp/opencode-demo\",",
            "\"title\":\"OpenCode imported\",",
            "\"time\":{\"created\":1775415600000,\"updated\":1775415605000}",
            "}"
        ),
    )
    .unwrap();

    std::fs::write(
        message_dir.join("msg-user.json"),
        concat!(
            "{",
            "\"id\":\"msg-user\",",
            "\"role\":\"user\",",
            "\"time\":{\"created\":1775415601000},",
            "\"model\":{\"providerID\":\"opencode\",\"modelID\":\"big-pickle\"}",
            "}"
        ),
    )
    .unwrap();

    std::fs::write(
        message_dir.join("msg-assistant.json"),
        concat!(
            "{",
            "\"id\":\"msg-assistant\",",
            "\"role\":\"assistant\",",
            "\"time\":{\"created\":1775415602000},",
            "\"providerID\":\"opencode\",",
            "\"modelID\":\"big-pickle\"",
            "}"
        ),
    )
    .unwrap();

    // Modern OpenCode (Go storage) keeps message body text in part files.
    std::fs::write(
        user_part_dir.join("prt-user.json"),
        concat!(
            "{",
            "\"id\":\"prt-user\",",
            "\"messageID\":\"msg-user\",",
            "\"type\":\"text\",",
            "\"text\":\"Investigate provider routing\"",
            "}"
        ),
    )
    .unwrap();

    std::fs::write(
        assistant_part_dir.join("prt-assistant.json"),
        concat!(
            "{",
            "\"id\":\"prt-assistant\",",
            "\"messageID\":\"msg-assistant\",",
            "\"type\":\"text\",",
            "\"text\":\"Found the bad provider switch\"",
            "}"
        ),
    )
    .unwrap();

    let imported = import_opencode_session("ses_test_opencode").unwrap();
    assert_eq!(
        imported.id,
        imported_opencode_session_id("ses_test_opencode")
    );
    assert_eq!(imported.provider_key.as_deref(), Some("opencode"));
    assert_eq!(imported.model.as_deref(), Some("big-pickle"));
    assert_eq!(imported.working_dir.as_deref(), Some("/tmp/opencode-demo"));
    assert_eq!(imported.messages.len(), 2);
    let all_text: String = imported
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("Investigate provider routing"),
        "expected user part text to be imported: {all_text:?}"
    );
    assert!(
        all_text.contains("Found the bad provider switch"),
        "expected assistant part text to be imported: {all_text:?}"
    );
}

#[test]
fn test_resolve_resume_target_to_jcode_imports_codex_session() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let codex_dir = temp.path().join("external/.codex/sessions/2026/04/05");
    std::fs::create_dir_all(&codex_dir).unwrap();
    std::fs::write(
            codex_dir.join("rollout.jsonl"),
            concat!(
                "{\"timestamp\":\"2026-04-05T19:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-resolve-test\",\"timestamp\":\"2026-04-05T18:59:00Z\",\"cwd\":\"/tmp/codex-resolve\"}}\n",
                "{\"timestamp\":\"2026-04-05T19:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"Fix codex resume\"}]}}\n",
                "{\"timestamp\":\"2026-04-05T19:00:02Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Done\"}]}}\n"
            ),
        )
        .unwrap();

    let resolved =
        resolve_resume_target_to_jcode(&jcode_session_types::ResumeTarget::CodexSession {
            session_id: "codex-resolve-test".to_string(),
            session_path: codex_dir
                .join("rollout.jsonl")
                .to_string_lossy()
                .to_string(),
        })
        .unwrap();

    assert_eq!(
        resolved,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_codex_session_id("codex-resolve-test"),
        }
    );
    let loaded = Session::load(&imported_codex_session_id("codex-resolve-test")).unwrap();
    assert_eq!(loaded.messages.len(), 2);
}

#[test]
fn test_import_cursor_session_creates_jcode_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    // Cursor stores transcripts at
    // ~/.cursor/projects/<project>/agent-transcripts/<uuid>/<uuid>.jsonl where the
    // project dir encodes the cwd with `-` separators.
    let session_id = "11111111-2222-3333-4444-555555555555";
    let transcript_dir = temp.path().join(format!(
        "external/.cursor/projects/tmp-cursor-demo/agent-transcripts/{session_id}"
    ));
    std::fs::create_dir_all(&transcript_dir).unwrap();
    let transcript_path = transcript_dir.join(format!("{session_id}.jsonl"));
    std::fs::write(
        &transcript_path,
        concat!(
            "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"CURSOR_USER_MARKER refactor router\"}]}}\n",
            "{\"role\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"CURSOR_ASSISTANT_MARKER done\"}]}}\n",
        ),
    )
    .unwrap();

    let imported = import_cursor_session(session_id).unwrap();
    assert_eq!(imported.id, imported_cursor_session_id(session_id));
    assert_eq!(imported.provider_key.as_deref(), Some("cursor"));
    assert_eq!(imported.messages.len(), 2);
    let all_text: String = imported
        .messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        all_text.contains("CURSOR_USER_MARKER refactor router"),
        "expected user text to import: {all_text:?}"
    );
    assert!(
        all_text.contains("CURSOR_ASSISTANT_MARKER done"),
        "expected assistant text to import: {all_text:?}"
    );

    // Resolving the resume target should import and remap to the jcode snapshot.
    let resumed = crate::import::resolve_resume_target_to_jcode(
        &jcode_session_types::ResumeTarget::CursorSession {
            session_id: session_id.to_string(),
            session_path: transcript_path.to_string_lossy().to_string(),
        },
    )
    .unwrap();
    assert_eq!(
        resumed,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_cursor_session_id(session_id),
        }
    );
}
