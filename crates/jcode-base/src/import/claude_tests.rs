// Purpose: Exercise transcript discovery, stale indexes, role filtering and repeated Claude resume.
// Invariants: Respect valid index metadata and retain Jcode-only continuation turns after a later import.
// Outbound module/file tree:
// crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import/discovery.rs
// ├── crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn message_role_prefilter_accepts_json_whitespace() {
    assert!(json_line_has_message_role(
        r#"{"payload":{"role" : "assistant"}}"#
    ));
    assert!(json_line_has_message_role(r#"{"role":"user"}"#));
    assert!(!json_line_has_message_role(
        r#"{"type":"reasoning","content":"role text only"}"#
    ));
}

#[test]
fn test_discover_projects_uses_sandboxed_external_home() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::write(
        project_dir.join("sessions-index.json"),
        r#"{"version":1,"entries":[]}"#,
    )
    .unwrap();

    let projects = discover_projects().unwrap();
    assert_eq!(projects, vec![project_dir.join("sessions-index.json")]);
}

#[test]
fn test_list_claude_code_sessions_uses_live_transcripts_when_index_is_stale() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();

    let indexed_session_path = project_dir.join("live-session-1.jsonl");
    std::fs::write(
            &indexed_session_path,
            concat!(
                "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"live-session-1\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"user\",\"content\":\"Investigate the login bug\"},\"timestamp\":\"2026-04-04T12:00:00Z\"}\n",
                "{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"u1\",\"sessionId\":\"live-session-1\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":\"I can help with that.\"},\"timestamp\":\"2026-04-04T12:05:00Z\"}\n"
            ),
        )
        .unwrap();

    let orphan_session_path = project_dir.join("orphan-session-2.jsonl");
    std::fs::write(
            &orphan_session_path,
            concat!(
                "{\"type\":\"user\",\"uuid\":\"u2\",\"sessionId\":\"orphan-session-2\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"user\",\"content\":\"Summarize the deployment issue\"},\"timestamp\":\"2026-04-05T09:00:00Z\"}\n",
                "{\"type\":\"assistant\",\"uuid\":\"a2\",\"parentUuid\":\"u2\",\"sessionId\":\"orphan-session-2\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":\"Here is the deployment summary.\"},\"timestamp\":\"2026-04-05T09:01:00Z\"}\n"
            ),
        )
        .unwrap();

    std::fs::write(
        project_dir.join("sessions-index.json"),
        concat!(
            "{\"version\":1,\"entries\":[",
            "{\"sessionId\":\"live-session-1\",",
            "\"fullPath\":\"/missing/live-session-1.jsonl\",",
            "\"firstPrompt\":\"Investigate the login bug\",",
            "\"summary\":\"Investigate the login bug\",",
            "\"messageCount\":2,",
            "\"created\":\"2026-04-04T12:00:00Z\",",
            "\"modified\":\"2026-04-04T12:05:00Z\",",
            "\"projectPath\":\"/tmp/demo-project\"",
            "}] }"
        ),
    )
    .unwrap();

    let sessions = list_claude_code_sessions().unwrap();

    let indexed = sessions
        .iter()
        .find(|session| session.session_id == "live-session-1")
        .expect("indexed live transcript should be discovered");
    assert_eq!(indexed.full_path, indexed_session_path.to_string_lossy());
    assert_eq!(
        indexed.summary.as_deref(),
        Some("Investigate the login bug")
    );
    assert_eq!(indexed.project_path.as_deref(), Some("/tmp/demo-project"));

    let orphan = sessions
        .iter()
        .find(|session| session.session_id == "orphan-session-2")
        .expect("orphan live transcript should be discovered");
    assert_eq!(orphan.full_path, orphan_session_path.to_string_lossy());
    assert_eq!(orphan.first_prompt, "Summarize the deployment issue");
    assert_eq!(orphan.message_count, 2);
}

#[test]
fn test_list_claude_code_sessions_uses_index_metadata_without_parsing_transcript() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();

    let transcript_path = project_dir.join("indexed-session.jsonl");
    std::fs::write(&transcript_path, "{this is not valid jsonl}\n").unwrap();

    std::fs::write(
        project_dir.join("sessions-index.json"),
        format!(
            concat!(
                "{{\"version\":1,\"entries\":[",
                "{{\"sessionId\":\"indexed-session\",",
                "\"fullPath\":\"{}\",",
                "\"firstPrompt\":\"Investigate the login bug\",",
                "\"summary\":\"Investigate the login bug\",",
                "\"messageCount\":2,",
                "\"created\":\"2026-04-04T12:00:00Z\",",
                "\"modified\":\"2026-04-04T12:05:00Z\",",
                "\"projectPath\":\"/tmp/demo-project\"",
                "}}]}}"
            ),
            transcript_path.display()
        ),
    )
    .unwrap();

    let sessions = list_claude_code_sessions().unwrap();
    let session = sessions
        .iter()
        .find(|session| session.session_id == "indexed-session")
        .expect("indexed session should be listed from index metadata");

    assert_eq!(session.message_count, 2);
    assert_eq!(
        session.summary.as_deref(),
        Some("Investigate the login bug")
    );
    assert_eq!(session.first_prompt, "Investigate the login bug");
}

#[test]
fn test_list_claude_code_sessions_skips_empty_index_entries_without_messages() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();

    let transcript_path = project_dir.join("empty-session.jsonl");
    std::fs::write(
        &transcript_path,
        "{\"type\":\"system\",\"sessionId\":\"empty-session\"}\n",
    )
    .unwrap();

    std::fs::write(
        project_dir.join("sessions-index.json"),
        format!(
            concat!(
                "{{\"version\":1,\"entries\":[",
                "{{\"sessionId\":\"empty-session\",",
                "\"fullPath\":\"{}\",",
                "\"firstPrompt\":\"\",",
                "\"summary\":\"\",",
                "\"messageCount\":0",
                "}}]}}"
            ),
            transcript_path.display()
        ),
    )
    .unwrap();

    let sessions = list_claude_code_sessions().unwrap();
    assert!(
        sessions.is_empty(),
        "empty placeholder sessions should be hidden"
    );
}

#[test]
fn test_import_claude_session_uses_recovered_live_transcript() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();

    let transcript_path = project_dir.join("live-session-1.jsonl");
    std::fs::write(
            &transcript_path,
            concat!(
                "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"live-session-1\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"user\",\"content\":\"Investigate the login bug\"},\"timestamp\":\"2026-04-04T12:00:00Z\"}\n",
                "{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"u1\",\"sessionId\":\"live-session-1\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":\"I can help with that.\"},\"timestamp\":\"2026-04-04T12:05:00Z\"}\n"
            ),
        )
        .unwrap();

    std::fs::write(
        project_dir.join("sessions-index.json"),
        concat!(
            "{\"version\":1,\"entries\":[",
            "{\"sessionId\":\"live-session-1\",",
            "\"fullPath\":\"/missing/live-session-1.jsonl\",",
            "\"firstPrompt\":\"Investigate the login bug\",",
            "\"summary\":\"Investigate the login bug\",",
            "\"messageCount\":2,",
            "\"created\":\"2026-04-04T12:00:00Z\",",
            "\"modified\":\"2026-04-04T12:05:00Z\",",
            "\"projectPath\":\"/tmp/demo-project\"",
            "}] }"
        ),
    )
    .unwrap();

    let imported = import_session("live-session-1").unwrap();
    assert_eq!(
        imported.id,
        imported_claude_code_session_id("live-session-1")
    );
    assert_eq!(imported.provider_key.as_deref(), Some("claude-code"));
    assert_eq!(imported.working_dir.as_deref(), Some("/tmp/demo-project"));
    assert_eq!(imported.model.as_deref(), Some("claude-sonnet-4-6"));
    assert_eq!(imported.messages.len(), 2);
}

/// The resume picker builds a `ClaudeCodeSession` target with id `claude:<id>`
/// and a transcript path; selecting it routes through
/// `resolve_resume_target_to_jcode`, which must import the transcript and hand
/// back a resumable `imported_cc_<id>` jcode session. This guards the full
/// detect -> import -> resume round-trip for Claude Code (previously only Codex
/// had coverage here).
#[test]
fn test_resolve_resume_target_to_jcode_imports_claude_code_session() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let transcript_path = project_dir.join("claude-resolve-test.jsonl");
    std::fs::write(
            &transcript_path,
            concat!(
                "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"claude-resolve-test\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"user\",\"content\":\"Fix the resume round-trip\"},\"timestamp\":\"2026-04-04T12:00:00Z\"}\n",
                "{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"u1\",\"sessionId\":\"claude-resolve-test\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":\"On it.\"},\"timestamp\":\"2026-04-04T12:01:00Z\"}\n"
            ),
        )
        .unwrap();

    let resolved =
        resolve_resume_target_to_jcode(&jcode_session_types::ResumeTarget::ClaudeCodeSession {
            session_id: "claude-resolve-test".to_string(),
            session_path: transcript_path.to_string_lossy().to_string(),
        })
        .unwrap();

    let imported_id = imported_claude_code_session_id("claude-resolve-test");
    assert_eq!(
        resolved,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_id.clone(),
        }
    );

    // The id the picker would also derive via `imported_session_id_for_target`
    // must match the snapshot actually written to disk.
    assert_eq!(
        imported_session_id_for_target(&jcode_session_types::ResumeTarget::ClaudeCodeSession {
            session_id: "claude-resolve-test".to_string(),
            session_path: transcript_path.to_string_lossy().to_string(),
        }),
        Some(imported_id.clone())
    );

    let loaded = Session::load(&imported_id).unwrap();
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(
        loaded.provider_session_id.as_deref(),
        Some("claude-resolve-test")
    );
    assert_eq!(loaded.provider_key.as_deref(), Some("claude-code"));
}

/// Regression for silent data loss: the picker hides the imported jcode session
/// (any `imported_*` stem) and only shows the external `claude:<id>` entry, so
/// re-selecting a Claude session re-enters `import_session_from_file`. If the
/// user already resumed and continued that imported session inside jcode, a
/// blind re-import previously overwrote the snapshot and dropped the jcode-side
/// messages. The continuation must be preserved instead.
#[test]
fn test_reimporting_claude_session_preserves_jcode_continuation() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let project_dir = temp.path().join("external/.claude/projects/demo-project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let transcript_path = project_dir.join("claude-continued.jsonl");
    std::fs::write(
            &transcript_path,
            concat!(
                "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"claude-continued\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"user\",\"content\":\"original prompt\"},\"timestamp\":\"2026-04-04T12:00:00Z\"}\n",
                "{\"type\":\"assistant\",\"uuid\":\"a1\",\"parentUuid\":\"u1\",\"sessionId\":\"claude-continued\",\"cwd\":\"/tmp/demo-project\",\"message\":{\"role\":\"assistant\",\"content\":\"original reply\"},\"timestamp\":\"2026-04-04T12:01:00Z\"}\n"
            ),
        )
        .unwrap();

    // First selection imports the transcript.
    let imported = import_session_from_file(&transcript_path, "claude-continued").unwrap();
    assert_eq!(imported.messages.len(), 2);
    let imported_id = imported_claude_code_session_id("claude-continued");

    // User resumes inside jcode and appends a jcode-only follow-up message.
    let mut session = Session::load(&imported_id).unwrap();
    session.append_stored_message(StoredMessage {
        id: "jcode-continuation".to_string(),
        role: Role::User,
        content: vec![ContentBlock::Text {
            text: "jcode-only follow up".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().unwrap();
    assert_eq!(Session::load(&imported_id).unwrap().messages.len(), 3);

    // Re-selecting the external entry re-enters import; the continuation must survive.
    let resumed =
        resolve_resume_target_to_jcode(&jcode_session_types::ResumeTarget::ClaudeCodeSession {
            session_id: "claude-continued".to_string(),
            session_path: transcript_path.to_string_lossy().to_string(),
        })
        .unwrap();
    assert_eq!(
        resumed,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_id.clone(),
        }
    );

    let after = Session::load(&imported_id).unwrap();
    assert_eq!(
        after.messages.len(),
        3,
        "jcode-side continuation must not be clobbered by re-import"
    );
    let preserved = after.messages.iter().flat_map(|m| m.content.iter()).any(
        |block| matches!(block, ContentBlock::Text { text, .. } if text == "jcode-only follow up"),
    );
    assert!(
        preserved,
        "the jcode-only follow up message must be preserved"
    );
}
