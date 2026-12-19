// Purpose: Check the conversation search tool name, stats, empty searches and turn ranges against a saved temporary session, and snippet extraction around multibyte text.
// Invariants: Snippets never split multibyte characters, map lowercased match offsets back to the original text and stay short for very large messages.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/conversation_search/tests.rs
// ├── crates/jcode-app-core/src/tool/conversation_search.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::compaction::CompactionManager;
use std::time::{SystemTime, UNIX_EPOCH};

fn create_test_tool() -> ConversationSearchTool {
    let manager = Arc::new(RwLock::new(CompactionManager::new()));
    ConversationSearchTool::new(manager)
}

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

fn setup_session(messages: Vec<Message>) -> (ToolContext, std::path::PathBuf, Option<String>) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let base = std::env::temp_dir().join(format!("jcode-test-{}", nonce));
    let _ = std::fs::create_dir_all(base.join("sessions"));

    let previous_home = jcode_env::var("JCODE_HOME").ok();
    crate::env::set_var("JCODE_HOME", &base);

    let session_id = format!("test-session-{}", nonce);
    let mut session = Session::create_with_id(session_id.clone(), None, None);
    for msg in messages {
        session.add_message(msg.role.clone(), msg.content.clone());
    }
    session.save().unwrap();

    let ctx = ToolContext {
        session_id,
        message_id: "test-message".to_string(),
        tool_call_id: "test-tool-call".to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: crate::tool::ToolExecutionMode::Direct,
    };

    (ctx, base, previous_home)
}

fn restore_env(base: std::path::PathBuf, previous_home: Option<String>) {
    if let Some(prev) = previous_home {
        crate::env::set_var("JCODE_HOME", prev);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn test_tool_name() {
    let tool = create_test_tool();
    assert_eq!(tool.name(), "conversation_search");
}

#[tokio::test]
async fn test_stats() {
    let _guard = env_lock();
    let tool = create_test_tool();
    let (ctx, base, previous_home) = setup_session(Vec::new());
    let input = json!({"stats": true});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("Conversation Stats"));
    assert!(result.output.contains("Total turns"));
    restore_env(base, previous_home);
}

#[tokio::test]
async fn test_empty_search() {
    let _guard = env_lock();
    let tool = create_test_tool();
    let (ctx, base, previous_home) = setup_session(Vec::new());
    let input = json!({"query": "nonexistent"});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("No results found"));
    restore_env(base, previous_home);
}

#[tokio::test]
async fn test_empty_turns() {
    let _guard = env_lock();
    let tool = create_test_tool();
    let (ctx, base, previous_home) = setup_session(Vec::new());
    let input = json!({"turns": {"start": 0, "end": 5}});

    let result = tool.execute(input, ctx).await.unwrap();
    assert!(result.output.contains("No turns found"));
    restore_env(base, previous_home);
}

/// Snippet windows used to be cut at raw byte offsets and panicked when
/// they landed inside a multi-byte char (seen live on a '·' in tool
/// output). Every offset around the match must slice cleanly.
#[test]
fn snippet_never_splits_multibyte_chars() {
    // Pad right next to the match on each side so the 50-byte window
    // edges sweep every byte offset of the 7-byte "a · b " pattern,
    // including the middle of the 2-byte '·'.
    for before in 0..7 {
        for after in 0..7 {
            let text = format!(
                "{}{}apiduck{}{}",
                "a · b ".repeat(20),
                "x".repeat(before),
                "y".repeat(after),
                " · end".repeat(20)
            );
            let snippet = extract_snippet(&text, "apiduck");
            assert!(snippet.contains("apiduck"), "{before}/{after}: {snippet}");
            assert!(snippet.starts_with("..."), "{before}/{after}");
            assert!(snippet.ends_with("..."), "{before}/{after}");
        }
    }
    // Lowercasing can change byte lengths ('İ' is 2 bytes, 3 lowercased),
    // so an offset found in the lowercased copy is not an offset in the
    // original text. The match must still map back to it.
    let text = format!("{}Needle{}", "İ".repeat(100), "İ".repeat(40));
    let snippet = extract_snippet(&text, "needle");
    assert!(snippet.contains("Needle"), "{snippet}");
    assert_eq!(extract_snippet("no match here", "zzz"), "no match here");
}

#[test]
fn snippet_finds_word_final_sigma_like_search() {
    // The search lowercases the whole message, so "ΟΔΟΣ" becomes "οδος"
    // with a word-final 'ς'. Lowercasing char by char would give "οδοσ"
    // instead, and the snippet would fall back to the first 100 chars.
    let text = format!("{} ΟΔΟΣ {}", "x".repeat(200), "y".repeat(200));
    let query = "ος".to_lowercase();
    assert!(text.to_lowercase().contains(&query));
    let snippet = extract_snippet(&text, &query);
    assert!(snippet.contains("ΟΔΟΣ"), "{snippet}");
    assert!(snippet.starts_with("...") && snippet.ends_with("..."));
}

#[test]
fn snippet_from_large_message_is_short_and_contains_hit() {
    // 4 MiB of mixed-width text with the hit in the middle. The offset
    // mapping walks chars with O(1) extra state instead of building a
    // per-byte table, so this stays cheap in memory.
    let half = "ab·İΣ ".repeat(4 * 1024 * 1024 / 2 / 9);
    let text = format!("{half}HiddenNeedle{half}");
    let snippet = extract_snippet(&text, "hiddenneedle");
    assert!(snippet.contains("HiddenNeedle"), "{snippet}");
    assert!(snippet.len() < 200, "{}", snippet.len());
}
