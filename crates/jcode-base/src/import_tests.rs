// Purpose: Check Claude block conversion, neutral tool history and durable reuse of cached imports.
// Invariants: A repeated external resume must not rewrite a saved continuation or depend on the source still existing.
// Outbound module/file tree:
// crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import/content_conversion.rs
// ├── crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/import/takeover_tests.rs
// ├── crates/jcode-base/src/import/transcript_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/import_tests.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import/takeover_tests.rs
// └── crates/jcode-base/src/import/transcript_tests.rs
use super::*;

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev.take() {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[test]
fn test_truncate_title() {
    assert_eq!(truncate_title("short"), "short");
    assert_eq!(truncate_title("line1\nline2"), "line1");

    let long = "a".repeat(100);
    let truncated = truncate_title(&long);
    assert!(truncated.ends_with("..."));
    assert!(truncated.len() <= 80);
}

#[test]
fn test_convert_text_content() {
    let content = ClaudeCodeContent::Text("hello".to_string());
    let blocks = convert_content_blocks(&content);
    assert_eq!(blocks.len(), 1);
    match &blocks[0] {
        ContentBlock::Text { text, .. } => assert_eq!(text, "hello"),
        _ => panic!("Expected text block"),
    }
}

#[test]
fn test_convert_empty_content() {
    let content = ClaudeCodeContent::Empty;
    let blocks = convert_content_blocks(&content);
    assert!(blocks.is_empty());
}

#[test]
fn test_convert_blocks_content() {
    let content = ClaudeCodeContent::Blocks(vec![
        ClaudeCodeContentBlock::Text {
            text: "hello".to_string(),
        },
        ClaudeCodeContentBlock::Thinking {
            thinking: "let me think".to_string(),
            _signature: None,
        },
        ClaudeCodeContentBlock::ToolUse {
            id: "tool1".to_string(),
            name: "bash".to_string(),
            input: serde_json::json!({"cmd": "ls"}),
        },
    ]);
    let blocks = convert_content_blocks(&content);
    assert_eq!(blocks.len(), 3);

    match &blocks[0] {
        ContentBlock::Text { text, .. } => assert_eq!(text, "hello"),
        _ => panic!("Expected text"),
    }
    match &blocks[1] {
        ContentBlock::Reasoning { text } => assert_eq!(text, "let me think"),
        _ => panic!("Expected reasoning"),
    }
    match &blocks[2] {
        ContentBlock::ToolUse { name, .. } => assert_eq!(name, "bash"),
        _ => panic!("Expected tool use"),
    }
}

#[test]
fn imported_tool_history_is_provider_neutral() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let transcript = temp.path().join("tool-history.jsonl");
    std::fs::write(
        &transcript,
        concat!(
            "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"safe-tools\",\"message\":{\"role\":\"user\",\"content\":\"inspect it\"},\"timestamp\":\"2026-07-13T10:00:00Z\"}\n",
            "{\"type\":\"assistant\",\"uuid\":\"a1\",\"sessionId\":\"safe-tools\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"thinking\",\"thinking\":\"hidden\"},{\"type\":\"tool_use\",\"id\":\"call/unsafe\",\"name\":\"mcp:read\",\"input\":{\"path\":\"a.txt\"}}]},\"timestamp\":\"2026-07-13T10:00:01Z\"}\n",
            "{\"type\":\"user\",\"uuid\":\"u2\",\"sessionId\":\"safe-tools\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"call/unsafe\",\"content\":\"contents\"}]},\"timestamp\":\"2026-07-13T10:00:02Z\"}\n"
        ),
    )
    .unwrap();

    let imported = import_session_from_file(&transcript, "safe-tools").unwrap();
    assert_eq!(imported.messages.len(), 3);
    assert!(imported.messages.iter().all(|message| {
        message
            .content
            .iter()
            .all(|block| matches!(block, ContentBlock::Text { .. }))
    }));
    let visible = imported
        .messages
        .iter()
        .flat_map(|message| message.content.iter())
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(visible.contains("[Imported tool call: mcp:read]"));
    assert!(visible.contains("[Imported tool result: call/unsafe]"));
    assert!(!visible.contains("hidden"));
}

#[test]
fn imported_history_is_bounded_for_fast_initial_render() {
    let mut session = Session::create_with_id("imported_test_bounded".to_string(), None, None);
    for index in 0..(IMPORT_HISTORY_MAX_MESSAGES + 80) {
        session.append_stored_message(StoredMessage {
            id: format!("message-{index}"),
            role: if index % 2 == 0 {
                Role::User
            } else {
                Role::Assistant
            },
            content: vec![ContentBlock::Text {
                text: format!("message {index} {}", "x".repeat(4096)),
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
    }

    assert!(normalize_imported_history(&mut session, true));
    assert!(session.messages.len() <= IMPORT_HISTORY_MAX_MESSAGES + 1);
    let text_bytes = session
        .messages
        .iter()
        .flat_map(|message| message.content.iter())
        .map(|block| match block {
            ContentBlock::Text { text, .. } => text.len(),
            _ => 0,
        })
        .sum::<usize>();
    assert!(text_bytes <= IMPORT_HISTORY_MAX_TEXT_BYTES + 512);
    assert!(matches!(
        session.messages[0].content.first(),
        Some(ContentBlock::Text { text, .. }) if text.contains("older messages were omitted")
    ));
}

#[test]
fn repeated_external_resume_reuses_the_imported_snapshot() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let transcript = temp.path().join("cached.jsonl");
    std::fs::write(
        &transcript,
        "{\"type\":\"user\",\"uuid\":\"u1\",\"sessionId\":\"cached\",\"message\":{\"role\":\"user\",\"content\":\"hello\"},\"timestamp\":\"2026-07-13T10:00:00Z\"}\n",
    )
    .unwrap();
    let target = jcode_session_types::ResumeTarget::ClaudeCodeSession {
        session_id: "cached".to_string(),
        session_path: transcript.to_string_lossy().to_string(),
    };

    let first = resolve_resume_target_to_jcode(&target).unwrap();
    std::fs::remove_file(&transcript).unwrap();
    let second = resolve_resume_target_to_jcode(&target).unwrap();
    assert_eq!(first, second);
    assert!(Session::load(&imported_claude_code_session_id("cached")).is_ok());
}

#[test]
fn cached_imported_session_preserves_existing_history_verbatim() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let imported_id = imported_codex_session_id("legacy-tools");
    let mut legacy = Session::create_with_id(imported_id.clone(), None, None);
    legacy.append_stored_message(StoredMessage {
        id: "assistant-tool".to_string(),
        role: Role::Assistant,
        content: vec![ContentBlock::ToolUse {
            id: "legacy/call".to_string(),
            name: "legacy:tool".to_string(),
            input: serde_json::json!({"value": 1}),
            thought_signature: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    legacy.append_stored_message(StoredMessage {
        id: "user-result".to_string(),
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            tool_use_id: "legacy/call".to_string(),
            content: "done".to_string(),
            is_error: Some(false),
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    legacy.append_stored_message(StoredMessage {
        id: "jcode-continuation".to_string(),
        role: Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "continued inside jcode".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    legacy.save().unwrap();

    let resolved =
        resolve_resume_target_to_jcode(&jcode_session_types::ResumeTarget::CodexSession {
            session_id: "legacy-tools".to_string(),
            session_path: temp
                .path()
                .join("source-no-longer-present.jsonl")
                .to_string_lossy()
                .to_string(),
        })
        .unwrap();
    assert_eq!(
        resolved,
        jcode_session_types::ResumeTarget::JcodeSession {
            session_id: imported_id.clone(),
        }
    );
    let preserved = Session::load(&imported_id).unwrap();
    assert_eq!(
        serde_json::to_value(&preserved.messages).unwrap(),
        serde_json::to_value(&legacy.messages).unwrap()
    );
}

#[path = "import/claude_tests.rs"]
mod claude_tests;
#[cfg(target_os = "linux")]
#[path = "import/takeover_tests.rs"]
mod takeover_tests;
#[path = "import/transcript_tests.rs"]
mod transcript_tests;
