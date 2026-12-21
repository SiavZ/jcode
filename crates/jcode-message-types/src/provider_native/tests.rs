// Purpose: Check Anthropic and OpenAI search lifecycle, fallback rendering and corrected text offsets.
// Invariants: Pair concurrent calls by ID, clear rollback state and keep authoritative completions in replay order.
// Outbound module/file tree:
// crates/jcode-message-types/src/provider_native/tests.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/provider_native.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn suffix_correction_keeps_native_item_end_offsets_in_sync() {
    let mut items = ProviderNativeItems::default();
    let mut text = "Earlier.raw".to_string();
    items.push(
        "Earlier.".len(),
        "openai".into(),
        serde_json::json!({"id":"before"}),
    );
    items.push(
        text.len(),
        "openai".into(),
        serde_json::json!({"id":"after"}),
    );
    assert!(items.replace_text_suffix(&mut text, "raw", "longer source link"));
    let blocks = items.interleave(&text);
    assert!(matches!(&blocks[..], [
        crate::ContentBlock::Text { text: a, .. }, crate::ContentBlock::ProviderNative { .. },
        crate::ContentBlock::Text { text: b, .. }, crate::ContentBlock::ProviderNative { .. },
    ] if a == "Earlier." && b == "longer source link"));
    assert!(!items.replace_text_suffix(&mut text, "raw", "stale"));
}

#[test]
fn suffix_correction_rejects_ambiguous_native_item_inside_message() {
    let mut items = ProviderNativeItems::default();
    let mut text = "Earlier.raw".to_string();
    items.push(
        text.len() - 1,
        "openai".into(),
        serde_json::json!({"id":"inside"}),
    );
    assert!(!items.replace_text_suffix(&mut text, "raw", "source"));
    assert_eq!(text, "Earlier.raw");
}
use serde_json::json;

#[test]
fn anthropic_server_tool_use_is_a_call_start() {
    let item = json!({
        "type": "server_tool_use",
        "id": "srvtoolu_1",
        "name": "web_search",
        "input": {"query": "rust 2024 edition"}
    });
    let display = provider_native_display("anthropic", &item).unwrap();
    assert_eq!(display.id, "srvtoolu_1");
    assert_eq!(display.name, "web_search");
    assert_eq!(display.input, Some(json!({"query": "rust 2024 edition"})));
    assert!(display.output.is_none());
}

#[test]
fn anthropic_result_lists_titles_and_urls() {
    let item = json!({
        "type": "web_search_tool_result",
        "tool_use_id": "srvtoolu_1",
        "content": [
            {"type": "web_search_result", "url": "https://a.example", "title": "A", "encrypted_content": "x"},
            {"type": "web_search_result", "url": "https://b.example", "title": "", "encrypted_content": "y"}
        ]
    });
    let display = provider_native_display("anthropic", &item).unwrap();
    assert_eq!(display.id, "srvtoolu_1");
    assert!(!display.is_error);
    assert_eq!(
        display.output.as_deref(),
        Some("1. A\n   https://a.example\n2. https://b.example")
    );
}

#[test]
fn anthropic_result_error_is_flagged() {
    let item = json!({
        "type": "web_search_tool_result",
        "tool_use_id": "srvtoolu_1",
        "content": {"type": "web_search_tool_result_error", "error_code": "max_uses_exceeded"}
    });
    let display = provider_native_display("anthropic", &item).unwrap();
    assert!(display.is_error);
    assert_eq!(
        display.output.as_deref(),
        Some("Web search failed: max_uses_exceeded")
    );
}

#[test]
fn openai_web_search_call_is_call_and_result() {
    let item = json!({
        "type": "web_search_call",
        "id": "ws_1",
        "status": "completed",
        "action": {"type": "search", "query": "jcode"}
    });
    let display = provider_native_display("openai", &item).unwrap();
    assert_eq!(display.id, "ws_1");
    assert_eq!(display.input, Some(json!({"query": "jcode"})));
    assert_eq!(display.output.as_deref(), Some("Searched: jcode"));
}

#[test]
fn hosted_search_projects_only_real_arguments_and_explicit_intent() {
    for (item, expected) in [
        (json!({"status":"in_progress"}), None),
        (
            json!({"status":"failed", "action":{"query":"  ", "queries":[], "intent":" "}}),
            None,
        ),
        (
            json!({"action":{"query":" ", "queries":["one", "", 7, "two"],
                "intent":" Check releases ", "sources":[{"url":"https://a.test"}]}}),
            Some(json!({"query":"one, two", "queries":["one","two"], "intent":"Check releases"})),
        ),
        (
            json!({"action":{"type":"open_page", "url":"https://a.test"}, "intent":"Read docs"}),
            Some(json!({"query":"https://a.test", "url":"https://a.test", "intent":"Read docs"})),
        ),
        (
            json!({"action":{"type":"find_in_page", "url":"https://a.test", "pattern":"versions"}}),
            Some(json!({"query":"https://a.test", "url":"https://a.test", "pattern":"versions"})),
        ),
        (
            json!({"action":{"type":"find", "pattern":"versions"}, "input":{"intent":"Check dates"}}),
            Some(json!({"query":"versions", "pattern":"versions", "intent":"Check dates"})),
        ),
    ] {
        let mut item = item;
        item["type"] = "web_search_call".into();
        item["id"] = "ws_test".into();
        let display = provider_native_display("openai", &item).unwrap();
        assert_eq!(display.input, expected, "{item}");
    }
}

#[test]
fn openai_search_lifecycle_handles_concurrent_failure_and_rollback() {
    let mut tracker = ProviderNativeTracker::default();
    let mut items = ProviderNativeItems::default();
    for (id, status) in [("ws_a", "in_progress"), ("ws_b", "searching")] {
        let item = json!({"type":"web_search_call", "id":id, "status":status});
        assert!(matches!(tracker.observe("openai", &item),
            Some(ProviderNativeToolEvent::Started { id: got, .. }) if got == id));
        assert!(provider_native_text_fallback("openai", &item, None).is_none());
        items.push(0, "openai".into(), item);
    }
    assert!(items.is_empty());
    let failed = json!({"type":"web_search_call", "id":"ws_b", "status":"failed"});
    assert!(matches!(tracker.observe("openai", &failed),
        Some(ProviderNativeToolEvent::Completed { id, is_error: true, output, .. })
        if id == "ws_b" && output == "Web search failed"));
    assert!(tracker.is_started("ws_a"));
    assert!(!tracker.is_started("ws_b"));
    items.push(0, "openai".into(), failed.clone());
    assert!(matches!(items.interleave("").as_slice(),
        [crate::ContentBlock::ProviderNative { item, .. }] if item == &failed));
    tracker.clear();
    assert!(!tracker.is_started("ws_a"));
}

#[test]
fn openai_completed_only_search_still_finishes_with_query_and_sources() {
    for status in [Some("completed"), None] {
        let mut item = json!({"type":"web_search_call", "id":"ws_legacy",
            "action":{"type":"search", "queries":["one", "two"],
                "sources":[{"title":"Source", "url":"https://example.test"}]}});
        if let Some(status) = status {
            item["status"] = status.into();
        }
        let mut tracker = ProviderNativeTracker::default();
        assert!(matches!(tracker.observe("openai", &item),
            Some(ProviderNativeToolEvent::Completed { input, output, is_error: false, .. })
            if input["query"] == "one, two" && output.contains("https://example.test")));
        let mut items = ProviderNativeItems::default();
        items.push(0, "openai".into(), item.clone());
        assert!(matches!(items.interleave("").as_slice(),
            [crate::ContentBlock::ProviderNative { item: saved, .. }] if saved == &item));
    }
}

#[test]
fn tracker_pairs_start_with_result() {
    let mut tracker = ProviderNativeTracker::default();
    let start = json!({
        "type": "server_tool_use", "id": "srvtoolu_1", "name": "web_search",
        "input": {"query": "q"}
    });
    let result = json!({
        "type": "web_search_tool_result", "tool_use_id": "srvtoolu_1",
        "content": [{"type": "web_search_result", "url": "https://a.example", "title": "A"}]
    });
    assert!(matches!(
        tracker.observe("anthropic", &start),
        Some(ProviderNativeToolEvent::Started { .. })
    ));
    assert!(tracker.is_started("srvtoolu_1"));
    match tracker.observe("anthropic", &result) {
        Some(ProviderNativeToolEvent::Completed { id, input, .. }) => {
            assert_eq!(id, "srvtoolu_1");
            assert_eq!(input, json!({"query": "q"}));
        }
        other => panic!("expected completion, got {other:?}"),
    }
    assert!(!tracker.is_started("srvtoolu_1"));
}

#[test]
fn text_fallback_keeps_query_and_results() {
    let item = json!({
        "type": "web_search_call", "id": "ws_1", "status": "completed",
        "action": {"type": "search", "query": "jcode"}
    });
    assert_eq!(
        provider_native_text_fallback("openai", &item, None).as_deref(),
        Some(
            "[web_search for \"jcode\"] (summary of an earlier provider-side search; page contents are no longer available)\nSearched: jcode"
        )
    );
    let start = json!({"type": "server_tool_use", "id": "s", "name": "web_search", "input": {}});
    assert!(provider_native_text_fallback("anthropic", &start, None).is_none());
    let result = json!({"type": "web_search_tool_result", "tool_use_id": "s", "content": []});
    assert_eq!(
        provider_native_text_fallback("anthropic", &result, Some(&json!({"query": "q"})))
            .as_deref(),
        Some(
            "[web_search for \"q\"] (summary of an earlier provider-side search; page contents are no longer available)\nNo results"
        )
    );
}

#[test]
fn interleave_places_items_at_arrival_offsets() {
    let mut items = ProviderNativeItems::default();
    let start = json!({"type": "server_tool_use", "id": "s", "name": "web_search", "input": {}});
    let result = json!({"type": "web_search_tool_result", "tool_use_id": "s", "content": []});
    items.push(9, "anthropic".into(), start.clone());
    items.push(9, "anthropic".into(), result.clone());
    let blocks = items.interleave("Searching. Found it.");
    let kinds: Vec<String> = blocks
        .iter()
        .map(|block| match block {
            crate::ContentBlock::Text { text, .. } => format!("text:{text}"),
            crate::ContentBlock::ProviderNative { item, .. } => {
                item["type"].as_str().unwrap().to_string()
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "text:Searching",
            "server_tool_use",
            "web_search_tool_result",
            "text:. Found it."
        ]
    );
}

#[test]
fn interleave_without_items_is_plain_text() {
    let blocks = ProviderNativeItems::default().interleave("hello");
    assert_eq!(blocks.len(), 1);
    assert!(ProviderNativeItems::default().interleave("  ").is_empty());
    let mut items = ProviderNativeItems::default();
    items.push(99, "openai".into(), json!({"type": "web_search_call"}));
    assert_eq!(items.interleave("é").len(), 2);
}

#[test]
fn unknown_items_have_no_display() {
    assert!(provider_native_display("anthropic", &json!({"type": "text"})).is_none());
    assert!(provider_native_display("gemini", &json!({"type": "server_tool_use"})).is_none());
}
