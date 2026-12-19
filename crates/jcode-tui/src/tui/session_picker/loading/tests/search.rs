// Purpose: Check system reminder recognition, long-message UTF-8 sampling and native and external full-text fallback.
// Invariants: Retain late turns under the initial byte budget and check both positive and negative transcript matches.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/loading/tests/search.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/inventory.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/messages.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_search_text.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading_tests.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn raw_content_system_reminder_detection_handles_arrays_strings_and_unicode() {
    let raw_string: Box<serde_json::value::RawValue> =
        serde_json::from_str(r#""   <system-reminder>\nlegacy""#).expect("raw string");
    assert!(raw_content_starts_with_system_reminder(&raw_string));

    let raw_content_array: Box<serde_json::value::RawValue> =
        serde_json::from_str(r#"[{"type":"text","text":"<system-reminder>\n# Session Context"}]"#)
            .expect("raw array");
    assert!(raw_content_starts_with_system_reminder(&raw_content_array));

    let long_unicode = "─".repeat(3000);
    let raw_long_tool_result: Box<serde_json::value::RawValue> = serde_json::from_str(&format!(
        r#"[{{"type":"tool_result","content":{}}}]"#,
        serde_json::to_string(&long_unicode).expect("json string")
    ))
    .expect("raw long unicode");
    assert!(!raw_content_starts_with_system_reminder(
        &raw_long_tool_result
    ));
}

#[test]
fn session_matches_query_searches_jcode_transcript_contents() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let mut session = Session::create_with_id(
        "session_transcript_search".to_string(),
        Some("/tmp/transcript-search".to_string()),
        Some("Transcript Search".to_string()),
    );
    session.append_stored_message(crate::session::StoredMessage {
        id: "msg1".to_string(),
        role: crate::message::Role::User,
        content: vec![crate::message::ContentBlock::Text {
            text: "please find the zebra needle hidden in transcript text".to_string(),
            cache_control: None,
        }]
        .into(),
        display_role: None,
        timestamp: None,
        tool_duration_ms: None,
        token_usage: None,
    });
    session.save().expect("save session");

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|candidate| candidate.id == "session_transcript_search")
        .expect("session present");

    assert!(loaded.search_index.contains("zebra needle"));
    assert!(loaded.messages_preview.is_empty());
    assert!(session_matches_query(loaded, "zebra needle"));
    assert!(session_matches_query(loaded, "ZEBRA NEEDLE"));
    assert!(!session_matches_query(loaded, "missing transcript phrase"));
}

#[test]
fn jcode_search_index_keeps_late_turns_after_reaching_its_budget() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    invalidate_session_list_cache();

    let mut session = Session::create_with_id(
        "session_late_transcript_search".to_string(),
        Some("/tmp/transcript-search".to_string()),
        Some("Late Transcript Search".to_string()),
    );
    for index in 0..12 {
        let text = if index == 11 {
            format!("{} final-turn-platypus", "x".repeat(7_500))
        } else {
            format!("turn-{index} {}", "x".repeat(7_500))
        };
        session.append_stored_message(crate::session::StoredMessage {
            id: format!("msg{index}"),
            role: crate::message::Role::User,
            content: vec![crate::message::ContentBlock::Text {
                text,
                cache_control: None,
            }]
            .into(),
            display_role: None,
            timestamp: None,
            tool_duration_ms: None,
            token_usage: None,
        });
    }
    session.save().expect("save session");

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|candidate| candidate.id == "session_late_transcript_search")
        .expect("session present");
    assert!(loaded.search_index.len() <= INITIAL_TRANSCRIPT_SEARCH_BUDGET_BYTES + 256);
    assert!(session_matches_picker_query(loaded, "final-turn-platypus"));
    invalidate_session_list_cache();
}

#[test]
fn raw_search_excerpt_samples_suffix_of_one_long_message_without_splitting_utf8() {
    let prefix = "opening-message-needle";
    let suffix = "晚い-message-needle";
    let raw: Box<serde_json::value::RawValue> = serde_json::from_str(
        &serde_json::to_string(&format!("{prefix} {} {suffix}", "─".repeat(6_000)))
            .expect("serialize content")
            .to_string(),
    )
    .expect("raw value");

    let excerpt =
        raw_value_search_excerpt(&raw, MESSAGE_SEARCH_EXCERPT_BYTES).expect("search excerpt");
    assert!(excerpt.contains(prefix));
    assert!(excerpt.contains(suffix));
    assert!(excerpt.len() <= MESSAGE_SEARCH_EXCERPT_BYTES);
}

#[test]
fn session_matches_query_searches_external_codex_transcript_contents() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("temp dir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let codex_dir = temp.path().join("external/.codex/sessions/2026/04/19");
    std::fs::create_dir_all(&codex_dir).expect("create codex dir");

    let transcript_path = codex_dir.join("transcript-search.jsonl");
    std::fs::write(
        &transcript_path,
        concat!(
            "{\"timestamp\":\"2026-04-19T04:00:00Z\",\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-transcript-search\",\"timestamp\":\"2026-04-19T03:59:00Z\",\"cwd\":\"/tmp/codex-search\"}}\n",
            "{\"timestamp\":\"2026-04-19T04:00:01Z\",\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"the kiwi comet bug is only mentioned in transcript content\"}]}}\n"
        ),
    )
    .expect("write codex transcript");

    let sessions = load_sessions().expect("load sessions");
    let loaded = sessions
        .iter()
        .find(|candidate| candidate.id == "codex:codex-transcript-search")
        .expect("codex session present");

    assert!(!loaded.search_index.contains("kiwi comet"));
    assert!(loaded.messages_preview.is_empty());
    assert!(session_matches_query(loaded, "kiwi comet"));
    assert!(!session_matches_query(loaded, "dragonfruit meteor"));
}
