// Purpose: Reconcile daemon cache misses with local usage samples and prefix evidence.
// Invariants: Upgrade only the matching call and retain counters even when notices are disabled.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_request.rs
// ├── crates/jcode-tui/src/tui/app/remote/kv_cache_miss_tests/refresh_notices.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/cache_miss.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;
use crate::tui::app::tests::create_test_app;
use crate::tui::backend::RemoteConnection;

fn miss(reason: &str) -> ServerEvent {
    ServerEvent::KvCacheMiss {
        reason: reason.into(),
        harness_caused: false,
        missed_tokens: 8_000,
        expected_tokens: 10_000,
        read_tokens: 2_000,
        documented_cause: None,
        message: "daemon KV cache miss".into(),
    }
}

#[test]
fn remote_prefix_tag_upgrades_provisional_notice_once_and_preserves_counters() {
    for reason in [
        KvCacheMissReason::LowRead,
        KvCacheMissReason::HarnessToolsChanged,
    ] {
        let mut app = create_test_app();
        app.kv_cache.kv_cache_turn_number = Some(2);
        app.kv_cache.kv_cache_turn_call_index = 3;
        app.kv_cache.kv_cache_miss_samples.push(KvCacheMissSample {
            turn_number: 2,
            call_index: 3,
            missed_tokens: 15_618,
            reason,
        });
        let content = format!(
            "ℹ️ KV cache miss [{}] turn 2 call 3: 4.35K cached / 20K expected tokens: ~15.6K tokens resent (provisional).",
            reason.label()
        );
        app.push_display_message(DisplayMessage::system(content.clone()));
        let count = app.display_messages.len();
        let daemon = "KV cache miss [low_read] [prefix unchanged]: ~15.6K tokens resent";
        let expected_upgrade = reason == KvCacheMissReason::LowRead;
        assert_eq!(
            handle_kv_cache_miss(&mut app, "low_read", 15_618, daemon.into(), true),
            expected_upgrade
        );
        assert_eq!(app.display_messages.len(), count);
        let notice = &app.display_messages[count - 1].content;
        assert_eq!(notice.contains("[agent prefix matched]"), expected_upgrade);
        assert!(!notice.contains("[prefix unchanged]"));
        assert!(notice.contains("turn 2 call 3: 4.35K cached / 20K expected tokens"));
        if !expected_upgrade {
            assert_eq!(notice, &content);
        }
        assert!(!handle_kv_cache_miss(
            &mut app,
            "low_read",
            15_618,
            daemon.into(),
            true
        ));
        assert_eq!(app.display_messages.len(), count);
        if expected_upgrade {
            let updated =
                "KV cache miss [low_read] [wire prefix matched] [WS reused]: ~15.6K tokens resent";
            assert!(handle_kv_cache_miss(
                &mut app,
                "low_read",
                15_618,
                updated.into(),
                true
            ));
            let notice = &app.display_messages[count - 1].content;
            assert!(
                notice.contains("[wire prefix matched] [WS reused] turn 2 call 3: 4.35K cached")
            );
            assert!(!notice.contains("agent prefix"));
            assert_eq!(app.display_messages.len(), count);
        }
    }
}

#[test]
fn remote_prefix_tag_is_revoked_by_authoritative_harness_change() {
    for (reason, expected) in [
        ("system_changed", KvCacheMissReason::HarnessSystemChanged),
        ("tools_changed", KvCacheMissReason::HarnessToolsChanged),
        ("prefix_changed", KvCacheMissReason::HarnessPrefixChanged),
    ] {
        let mut app = create_test_app();
        app.kv_cache.kv_cache_turn_number = Some(2);
        app.kv_cache.kv_cache_turn_call_index = 3;
        app.kv_cache.kv_cache_miss_samples.push(KvCacheMissSample {
            turn_number: 2,
            call_index: 3,
            missed_tokens: 15_618,
            reason: KvCacheMissReason::LowRead,
        });
        app.push_display_message(DisplayMessage::system(
            "ℹ️ KV cache miss [low read] [prefix unchanged] turn 2 call 3: provisional",
        ));
        let count = app.display_messages.len();
        let corrected = format!("KV cache miss [{reason}]: ~15.6K tokens resent");
        assert!(handle_kv_cache_miss(
            &mut app,
            reason,
            15_618,
            corrected.clone(),
            true
        ));
        assert_eq!(app.display_messages.len(), count);
        assert_eq!(app.display_messages[count - 1].content, corrected);
        assert_eq!(app.kv_cache.kv_cache_miss_samples[0].reason, expected);
    }
}

#[test]
fn remote_kv_cache_miss_without_baseline_is_visible_in_order() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    app.streaming.streaming_text = "preceding assistant text".into();
    assert!(app.kv_cache.kv_cache_baseline.is_none());
    assert!(handle_server_event(&mut app, miss("expired"), &mut remote));
    let last = app.display_messages.len() - 1;
    assert_eq!(app.display_messages[last].role, "system");
    assert_eq!(app.display_messages[last].content, "daemon KV cache miss");
    assert_eq!(
        app.display_messages[last - 1].content,
        "preceding assistant text"
    );
    assert!(app.streaming.streaming_text.is_empty());
}

#[test]
fn remote_kv_cache_miss_maps_sample_and_deduplicates_current_call_only() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    app.kv_cache.kv_cache_turn_number = Some(3);
    app.kv_cache.kv_cache_turn_call_index = 2;
    app.kv_cache.kv_cache_miss_samples.push(KvCacheMissSample {
        turn_number: 3,
        call_index: 1,
        missed_tokens: 1_500,
        reason: KvCacheMissReason::ZeroRead,
    });
    assert!(handle_server_event(
        &mut app,
        miss("tools_changed"),
        &mut remote
    ));
    let sample = app.kv_cache.kv_cache_miss_samples.last().unwrap();
    assert_eq!(sample.reason, KvCacheMissReason::HarnessToolsChanged);
    assert_eq!(
        (sample.turn_number, sample.call_index, sample.missed_tokens),
        (3, 2, 8_000)
    );
    let messages = app.display_messages.len();
    assert!(!handle_server_event(
        &mut app,
        miss("tools_changed"),
        &mut remote
    ));
    assert_eq!(app.display_messages.len(), messages);
    assert_eq!(app.kv_cache.kv_cache_miss_samples.len(), 2);
}

#[test]
fn remote_kv_cache_miss_deduplicates_token_usage_local_classification() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = RemoteConnection::dummy();
    let messages = vec![crate::message::Message::user("prompt")];
    app.begin_kv_cache_request(&messages, &[], "system", "");
    handle_server_event(
        &mut app,
        ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 10_000,
            output: 10,
            cache_read_input: Some(0),
            cache_creation_input: None,
        },
        &mut remote,
    );
    app.kv_cache.current_api_usage_recorded = false;
    app.begin_kv_cache_request(&messages, &[], "system", "");
    handle_server_event(
        &mut app,
        ServerEvent::TokenUsage {
            response_only: false,
            prompt_tokens: None,
            pricing: None,
            cache_write_ttls: None,
            effective_budget: None,
            input: 10_000,
            output: 10,
            cache_read_input: Some(0),
            cache_creation_input: None,
        },
        &mut remote,
    );
    assert!(!app.kv_cache.kv_cache_miss_samples.is_empty());
    let count = app.display_messages.len();
    assert!(!handle_server_event(
        &mut app,
        miss("zero_read"),
        &mut remote
    ));
    assert_eq!(app.display_messages.len(), count);
}

#[test]
fn remote_kv_cache_miss_disabled_suppresses_notice_but_retains_widget_sample() {
    let mut app = create_test_app();
    app.kv_cache.kv_cache_turn_number = Some(1);
    app.kv_cache.kv_cache_turn_call_index = 1;
    let count = app.display_messages.len();
    assert!(!handle_kv_cache_miss(
        &mut app,
        "future_reason",
        8_000,
        "hidden".into(),
        false
    ));
    assert_eq!(app.display_messages.len(), count);
    assert_eq!(
        app.kv_cache.kv_cache_miss_samples[0].reason,
        KvCacheMissReason::Unknown
    );
}

#[test]
fn remote_kv_cache_miss_uses_wire_verdict_and_only_this_calls_socket() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.is_remote = true;
    app.runtime_mode = app_mod::AppRuntimeMode::RemoteClient;
    app.remote_provider_name = Some("openai-api".into());
    app.remote_provider_model = Some("gpt-6.3-astra".into());
    let mut remote = RemoteConnection::dummy();
    let mut requests = Vec::new();
    for call in 0..4 {
        requests.push(crate::message::Message::user("unchanged agent prefix"));
        app.begin_remote_kv_cache_request(App::kv_cache_request_signature(
            &requests,
            &[],
            "system",
            "",
        ));
        let connection = match call {
            0 => Some(
                serde_json::json!({"type":"connection_type", "connection":"websocket/persistent-fresh"}),
            ),
            1 => Some(
                serde_json::json!({"type":"connection_type", "connection":"websocket/persistent-fresh",
                "cache":{"prefix":{"input_changed":{"index":3}}, "ws_reset":"prefix_changed"}}),
            ),
            2 => Some(
                serde_json::json!({"type":"connection_type", "connection":"websocket/persistent-reuse",
                "cache":{"prefix":"matched"}}),
            ),
            _ => None,
        };
        if let Some(event) = connection {
            handle_server_event(
                &mut app,
                serde_json::from_value(event).unwrap(),
                &mut remote,
            );
        }
        handle_server_event(
            &mut app,
            ServerEvent::TokenUsage {
                response_only: false,
                prompt_tokens: None,
                pricing: None,
                cache_write_ttls: None,
                effective_budget: None,
                input: 20_000,
                output: 10,
                cache_read_input: Some(4_000),
                cache_creation_input: None,
            },
            &mut remote,
        );
        if call == 0 {
            // A config reload from a parallel test lands in the process-wide
            // invalidation journal. Date this baseline after any such entry.
            app.kv_cache
                .kv_cache_baseline
                .as_mut()
                .unwrap()
                .completed_at += std::time::Duration::from_secs(3600);
            continue;
        }
        let count = app.display_messages.len();
        let notice = &app.display_messages[count - 1].content;
        assert!(
            notice.contains("4K cached / 20K expected tokens"),
            "{notice}"
        );
        assert!(!notice.contains("prefix unchanged"), "{notice}");
        match call {
            1 => {
                assert!(
                    notice.contains("[wire prefix changed #4] [WS reset → new]"),
                    "{notice}"
                );
                assert!(!notice.contains("matched"));
                assert_eq!(
                    app.kv_cache.kv_cache_miss_samples.last().unwrap().reason,
                    KvCacheMissReason::HarnessPrefixChanged
                );
                assert!(!handle_server_event(
                    &mut app,
                    miss("prefix_changed"),
                    &mut remote
                ));
            }
            2 => assert!(
                notice.contains("[wire prefix matched] [WS reused]"),
                "{notice}"
            ),
            _ => {
                assert!(notice.contains("[agent prefix matched]"), "{notice}");
                assert!(!notice.contains("WS"), "{notice}");
            }
        }
        assert_eq!(app.display_messages.len(), count);
    }
}

#[path = "kv_cache_miss_tests/refresh_notices.rs"]
mod refresh_notices;
