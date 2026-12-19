// Purpose: Exercise storage identity, prompt cleanup, memory search and the Jev candidate cap.
// Invariants: Preserve code spelling and scope while keeping genuine user text after context filtering.
// Outbound module/file tree:
// crates/jcode-base/src/memory_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/graph_store.rs
// ├── crates/jcode-base/src/memory/graph_tests.rs
// ├── crates/jcode-base/src/memory/pending_tests.rs
// ├── crates/jcode-base/src/memory/ranking.rs
// ├── crates/jcode-base/src/memory/ranking_tests.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/memory_jev.rs
// ├── crates/jcode-base/src/memory_prompt.rs
// ├── crates/jcode-base/src/memory_types.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/memory_tests.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/graph_tests.rs
// ├── crates/jcode-base/src/memory/pending/scoped_tests.rs
// ├── crates/jcode-base/src/memory/pending_tests.rs
// └── crates/jcode-base/src/memory/ranking_tests.rs
use super::*;

#[test]
fn manager_without_project_dir_does_not_use_process_cwd() {
    assert!(MemoryManager::new().get_project_dir().is_none());
}
use crate::message::{ContentBlock, Message, Role};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) static PENDING_MEMORY_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn jev_storage_preserves_code_spelling_and_scope_without_embeddings() {
    with_temp_home(|_| {
        let manager = MemoryManager::new().with_project_dir("/jev-storage");
        let first = manager
            .remember_project(MemoryEntry::new(MemoryCategory::Fact, "path: foo/bar"))
            .unwrap();
        let second = manager
            .remember_project(MemoryEntry::new(MemoryCategory::Fact, "path: foo-bar"))
            .unwrap();
        let third = manager
            .remember_project(MemoryEntry::new(MemoryCategory::Fact, "path: Foo/bar"))
            .unwrap();
        assert_ne!(first, second);
        assert_ne!(first, third);
        let repeated = manager
            .remember_project(MemoryEntry::new(MemoryCategory::Fact, "path: foo/bar"))
            .unwrap();
        assert_eq!(first, repeated);
        let global = manager
            .remember_global(MemoryEntry::new(MemoryCategory::Fact, "path: foo/bar"))
            .unwrap();
        assert_ne!(first, global);
        let all = manager.list_all().unwrap();
        assert_eq!(all.len(), 4);
        assert!(all.iter().all(|entry| entry.embedding.is_none()));
        assert_eq!(
            manager
                .load_project_graph()
                .unwrap()
                .get_memory(&first)
                .unwrap()
                .strength,
            2
        );
    });
}

#[test]
fn jev_project_write_without_scope_fails_instead_of_silently_losing_memory() {
    with_temp_home(|_| {
        let manager = MemoryManager::new();
        assert!(
            manager
                .remember_project(MemoryEntry::new(MemoryCategory::Fact, "fact"))
                .is_err()
        );
        assert!(
            manager
                .remember_global(MemoryEntry::new(MemoryCategory::Fact, "fact"))
                .is_ok()
        );
    });
}

fn with_temp_home<F, T>(f: F) -> T
where
    F: FnOnce(&Path) -> T,
{
    let _guard = crate::storage::lock_test_env();
    let old = jcode_env::var("JCODE_HOME").ok();
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("time went backwards")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("jcode-test-{}", unique));
    fs::create_dir_all(&dir).expect("create temp dir");
    crate::env::set_var("JCODE_HOME", &dir);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&dir)));

    match old {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    let _ = fs::remove_dir_all(&dir);

    match result {
        Ok(value) => value,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

#[test]
fn format_context_includes_roles_and_tools() {
    let messages = vec![
        Message::user("Hello world"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "memory".to_string(),
                input: json!({"action": "list"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message::tool_result("tool-1", "ok", false),
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "tool-2".to_string(),
                content: "boom".to_string(),
                is_error: Some(true),
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
    ];

    let context = format_context_for_relevance(&messages);
    assert!(context.contains("User:\nHello world"));
    assert!(context.contains("[Tool: memory]"));
    assert!(!context.contains("[Tool result: ok]"));
    assert!(context.contains("[Tool error: boom]"));
}

#[test]
fn extraction_context_keeps_tool_io_details() {
    let messages = vec![
        Message::user("Hello world"),
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolUse {
                id: "tool-1".to_string(),
                name: "memory".to_string(),
                input: json!({"action": "list"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message::tool_result("tool-1", "ok", false),
    ];

    let context = format_context_for_extraction(&messages);
    assert!(context.contains("[Tool: memory input:"));
    assert!(context.contains("[Tool result: ok]"));
}

#[test]
fn memory_store_format_groups_by_category() {
    let mut store = MemoryStore::new();
    let now = Utc::now();
    let mut correction = MemoryEntry::new(MemoryCategory::Correction, "Fix lint rules");
    correction.updated_at = now;
    let mut fact = MemoryEntry::new(MemoryCategory::Fact, "Uses tokio");
    fact.updated_at = now;
    let mut preference = MemoryEntry::new(MemoryCategory::Preference, "Prefers ASCII-only edits");
    preference.updated_at = now;
    let mut entity = MemoryEntry::new(MemoryCategory::Entity, "Jeremy");
    entity.updated_at = now;
    let mut custom = MemoryEntry::new(MemoryCategory::Custom("team".to_string()), "Platform");
    custom.updated_at = now;

    store.add(correction);
    store.add(fact);
    store.add(preference);
    store.add(entity);
    store.add(custom);

    let output = store.format_for_prompt(10).expect("formatted output");
    let correction_idx = output.find("## Corrections").expect("correction heading");
    let fact_idx = output.find("## Facts").expect("fact heading");
    let preference_idx = output.find("## Preferences").expect("preference heading");
    let entity_idx = output.find("## Entities").expect("entity heading");
    let custom_idx = output.find("## team").expect("custom heading");

    assert!(correction_idx < fact_idx);
    assert!(fact_idx < preference_idx);
    assert!(preference_idx < entity_idx);
    assert!(entity_idx < custom_idx);
}

#[test]
fn memory_store_search_matches_content_and_tags() {
    let mut store = MemoryStore::new();
    let entry = MemoryEntry::new(MemoryCategory::Fact, "Uses Tokio runtime")
        .with_tags(vec!["async".to_string()]);
    store.add(entry);

    let content_hits = store.search("tokio");
    assert_eq!(content_hits.len(), 1);

    let tag_hits = store.search("ASYNC");
    assert_eq!(tag_hits.len(), 1);
}

#[test]
fn memory_search_normalizes_whitespace_and_separators() {
    let mut store = MemoryStore::new();
    let entry = MemoryEntry::new(MemoryCategory::Fact, "Uses side panel layout")
        .with_tags(vec!["build_cache".to_string()]);
    store.add(entry);

    assert_eq!(store.search("  side-panel  ").len(), 1);
    assert_eq!(store.search("BUILD.CACHE").len(), 1);
    assert!(store.search("   ").is_empty());
}

#[test]
fn focus_query_text_strips_noise_and_leads_with_user_intent() {
    let raw = "\
<system-reminder>\n# Session Context\nDate: 2026-06-14\n</system-reminder>\n\
User:\n\
how do I fix the scroll bug in navigation.rs\n\
Assistant:\n\
Let me look at the handler.\n\
[Tool: read]\n\
[Result: fn handle_scroll() { ... }]\n\
Assistant:\n\
The bug is in the mouse delta calc.";

    let focused = super::focus_query_text(raw);

    // System-reminder block is gone.
    assert!(
        !focused.contains("Session Context"),
        "reminder not stripped: {focused}"
    );
    assert!(!focused.contains("<system-reminder>"));
    // Tool noise is gone.
    assert!(
        !focused.contains("[Tool:"),
        "tool marker not stripped: {focused}"
    );
    assert!(!focused.contains("[Result:"));
    // Role markers are gone.
    assert!(!focused.contains("User:"));
    assert!(!focused.contains("Assistant:"));
    // Real prose is kept.
    assert!(focused.contains("scroll bug in navigation.rs"));
    assert!(focused.contains("mouse delta calc"));
    // Leads with the latest user intent.
    assert!(
        focused.starts_with("how do I fix the scroll bug in navigation.rs"),
        "should lead with latest user message: {focused}"
    );
}

#[test]
fn focused_query_excludes_multiline_tool_errors_but_keeps_later_user_prose() {
    let messages = vec![Message {
        role: Role::User,
        content: vec![
            ContentBlock::ToolResult {
                tool_use_id: "tool-1".to_string(),
                content: "This command was not run.\nUNIQUE_MULTILINE_ERROR_PAYLOAD\nThe target cannot be confirmed.\nThe operation is irreversible."
                    .to_string(),
                is_error: Some(true),
            },
            ContentBlock::Text {
                text: "Keep the token rotation behavior unchanged.".to_string(),
                cache_control: None,
            },
        ].into(),
        timestamp: None,
        tool_duration_ms: None,
    }];

    let focused = format_focused_query_for_relevance(&messages);

    assert!(!focused.contains("This command was not run"), "{focused}");
    assert!(
        !focused.contains("UNIQUE_MULTILINE_ERROR_PAYLOAD"),
        "arbitrary error payload leaked: {focused}"
    );
    assert!(!focused.contains("cannot be confirmed"), "{focused}");
    assert!(!focused.contains("irreversible"), "{focused}");
    assert!(
        focused.contains("Keep the token rotation behavior unchanged."),
        "subsequent user prose was lost: {focused}"
    );
}

#[test]
fn focus_query_text_falls_back_when_all_stripped() {
    let raw = "<system-reminder>\nonly boilerplate\n</system-reminder>\n[Tool: read]";
    let focused = super::focus_query_text(raw);
    // Nothing substantive survives -> fall back to raw rather than empty.
    assert_eq!(focused, raw);
}

#[test]
fn jev_recall_prefilter_bounds_candidates_and_keeps_relevant_memories() {
    let mut entries: Vec<MemoryEntry> = (0..2000)
        .map(|i| {
            MemoryEntry::new(
                MemoryCategory::Fact,
                format!("unrelated note number {i} about gardening"),
            )
        })
        .collect();
    entries.push(MemoryEntry::new(
        MemoryCategory::Fact,
        "The fundraising CRM lives on Bookface and uses a 40M post-money SAFE cap",
    ));
    let kept = prefilter_for_jev(entries, "update the fundraising CRM notes for the SAFE");
    assert!(kept.len() <= MAX_JEV_RECALL_CANDIDATES);
    assert!(kept.iter().any(|e| e.content.contains("fundraising CRM")));
    // At most three Jev batches of 24 per recall instead of ~84 for this store.
    assert!(kept.len().div_ceil(crate::memory_jev::MAX_BATCH_ENTRIES) <= 3);
}

#[test]
fn jev_recall_prefilter_leaves_small_stores_untouched() {
    let entries: Vec<MemoryEntry> = (0..10)
        .map(|i| MemoryEntry::new(MemoryCategory::Fact, format!("note {i}")))
        .collect();
    assert_eq!(
        prefilter_for_jev(entries, "completely different words").len(),
        10
    );
}

#[path = "memory/graph_tests.rs"]
mod graph_tests;
#[path = "memory/pending_tests.rs"]
mod pending_tests;
#[path = "memory/ranking_tests.rs"]
mod ranking_tests;
