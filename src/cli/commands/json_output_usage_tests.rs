// Purpose: Check run usage totals and the JSON and NDJSON usage fields.
// Invariants: Resumed history stays out of the totals of this run.
// Outbound module/file tree:
// src/cli/commands/json_output_usage_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: serde_json [test]
// └── src/cli/commands_json_output.rs
use super::*;
use serde_json::json;

#[test]
fn json_and_ndjson_preserve_last_response_coverage_separately_from_run_usage() {
    use crate::protocol::{
        ServerEvent,
        UsagePricingStatus::{Metered, Partial, Unpriced},
    };
    let mut state = NdjsonRunState::default();
    for (prompt, pricing, expected) in [
        (None, Some(Partial), json!({"status":"partial"})),
        (Some(12), Some(Unpriced), json!({"status":"unpriced"})),
        (
            Some(12),
            Some(Metered { nanos: 0 }),
            json!({"status":"metered","nanos":0}),
        ),
        (
            Some(12),
            Some(Metered { nanos: u64::MAX }),
            json!({"status":"metered","nanos":u64::MAX}),
        ),
    ] {
        let mut bytes = Vec::new();
        let input = if prompt.is_some() { 10 } else { 0 };
        emit_ndjson_event(
            &mut bytes,
            &mut state,
            ServerEvent::TokenUsage {
                input,
                output: 1,
                response_only: false,
                prompt_tokens: prompt,
                pricing,
                cache_read_input: Some(2),
                cache_creation_input: None,
                cache_write_ttls: None,
                effective_budget: None,
            },
        )
        .unwrap();
        let streamed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(streamed.get("response_only").is_none());
        let report = RunCommandReport {
            session_id: "ses_test".into(),
            provider: "Claude".into(),
            model: "test".into(),
            text: "ok".into(),
            usage: crate::agent::TokenUsage {
                input_tokens: input,
                output_tokens: 1,
                prompt_tokens: prompt,
                cache_read_input_tokens: Some(2),
                cache_creation_input_tokens: None,
                pricing,
            },
            auto_poke_stopped: None,
            run_usage: None,
        };
        let mut terminal = Vec::new();
        state.write_done(&mut terminal, &report).unwrap();
        let done: serde_json::Value = serde_json::from_slice(&terminal).unwrap();
        let report = json!(report);
        assert_eq!(done["type"], "done");
        for (key, value) in report.as_object().unwrap() {
            assert_eq!(done.get(key), Some(value), "{key}");
        }
        for snapshot in [&streamed, &report["usage"]] {
            assert_eq!(snapshot["pricing"], expected);
            assert_eq!(
                snapshot.get("prompt_tokens"),
                prompt.map(|n| json!(n)).as_ref()
            );
        }
        assert!(report["run_usage"].is_null());
    }
}

#[test]
fn relay_usage_keeps_the_final_response_but_not_a_run_total() {
    let rows: Vec<session::StoredMessage> = serde_json::from_value(json!([
        {"id":"tool", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":100,"output_tokens":10}},
        {"id":"answer", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":200,"output_tokens":20,"response_only":true}}
    ]))
    .unwrap();
    let last = rows[1].token_usage.as_ref().unwrap();
    let mut state = NdjsonRunState::default();
    let mut bytes = Vec::new();
    emit_ndjson_event(
        &mut bytes,
        &mut state,
        crate::protocol::ServerEvent::TokenUsage {
            input: last.input_tokens,
            output: last.output_tokens,
            response_only: last.response_only,
            prompt_tokens: None,
            cache_read_input: None,
            cache_creation_input: None,
            cache_write_ttls: None,
            pricing: None,
            effective_budget: None,
        },
    )
    .unwrap();
    let streamed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(streamed["type"], "tokens");
    assert_eq!(streamed["response_only"], true);
    assert_eq!(streamed["input"], 200);
    assert_eq!(streamed["output"], 20);
    let report = RunCommandReport {
        session_id: "ses_test".into(),
        provider: "serverless".into(),
        model: "test".into(),
        text: "ok".into(),
        usage: crate::agent::TokenUsage {
            input_tokens: last.input_tokens,
            output_tokens: last.output_tokens,
            ..Default::default()
        },
        auto_poke_stopped: None,
        run_usage: RunUsage::from_messages(&rows, 0),
    };
    bytes.clear();
    state.write_done(&mut bytes, &report).unwrap();
    let done: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for result in [json!(report), done] {
        assert_eq!(result["usage"]["input_tokens"], 200);
        assert_eq!(result["usage"]["output_tokens"], 20);
        assert!(result["run_usage"].is_null());
    }
}

#[test]
fn run_usage_excludes_resumed_history_and_preserves_provider_prompt_counts() {
    let rows: Vec<session::StoredMessage> = serde_json::from_value(json!([
        {"id":"old", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":999,"output_tokens":999}},
        {"id":"q", "role":"user", "content":[]},
        {"id":"tool", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":10,"output_tokens":3,"prompt_tokens":25,
             "cache_read_input_tokens":10,"cache_creation_input_tokens":5,"metered_cost_nanos":12}},
        {"id":"result", "role":"user", "content":[]},
        {"id":"answer", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":40,"output_tokens":8,"prompt_tokens":40,
             "cache_read_input_tokens":20,"cache_creation_input_tokens":0,"metered_cost_nanos":30}}
    ]))
    .unwrap();
    let usage = RunUsage::from_messages(&rows, 1).unwrap();
    assert_eq!(
        json!(usage),
        json!({
            "input_tokens":50,"output_tokens":11,"prompt_tokens":65,
            "cache_read_input_tokens":30,"cache_creation_input_tokens":5,"metered_cost_nanos":42
        })
    );
    assert!(RunUsage::from_messages(&rows, rows.len()).is_none());
}

#[test]
fn run_usage_omitted_response_only_invalidates_the_invocation_with_the_anchor() {
    let usage = |anchor: &str| {
        let session: session::Session = serde_json::from_value(json!({
            "id":"run-gap", "created_at":"2026-01-01T00:00:00Z",
            "updated_at":"2026-01-01T00:01:00Z", "omitted_response_after":[anchor],
            "messages":[
                {"id":"previous", "role":"user", "content":[]},
                {"id":"prompt", "role":"user", "content":[]},
                {"id":"tool", "role":"assistant", "content":[],
                 "token_usage":{"input_tokens":10,"output_tokens":1,"metered_cost_nanos":3}},
                {"id":"result", "role":"user", "content":[]},
                {"id":"recovered", "role":"assistant", "content":[],
                 "token_usage":{"input_tokens":20,"output_tokens":2,"metered_cost_nanos":7}},
                {"id":"auto-poke", "role":"user", "content":[]}
            ]
        }))
        .unwrap();
        RunUsage::from_session(&session, 1)
    };
    for anchor in ["prompt", "result", "auto-poke"] {
        assert!(usage(anchor).is_none(), "{anchor}");
    }
    for anchor in ["previous", "rewound"] {
        let totals = usage(anchor).unwrap();
        assert_eq!((totals.input_tokens, totals.output_tokens), (30, 3));
        assert_eq!(totals.metered_cost_nanos, Some(10));
    }
}

#[test]
fn run_usage_never_reports_a_partial_or_overflowed_sum_as_a_total() {
    let mut rows: Vec<session::StoredMessage> = serde_json::from_value(json!([
        {"id":"first", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":5,"output_tokens":1,"cache_creation_input_tokens":0}},
        {"id":"second", "role":"assistant", "content":[],
         "token_usage":{"input_tokens":10,"output_tokens":2,"prompt_tokens":15,
             "cache_read_input_tokens":5,"cache_creation_input_tokens":0,"metered_cost_nanos":42}}
    ]))
    .unwrap();
    let usage = RunUsage::from_messages(&rows, 0).unwrap();
    assert_eq!(usage.prompt_tokens, None);
    assert_eq!(usage.cache_read_input_tokens, None);
    assert_eq!(usage.cache_creation_input_tokens, Some(0));
    assert!(json!(usage).get("metered_cost_nanos").is_none());
    let first = rows[0].token_usage.as_mut().unwrap();
    first.cache_creation_input_tokens = None;
    first.input_tokens = 0;
    first.output_tokens = 0;
    first.metered_cost_nanos = Some(0);
    let zero = RunUsage::from_messages(&rows[..1], 0).unwrap();
    assert_eq!(zero.input_tokens, 0);
    assert_eq!(zero.metered_cost_nanos, Some(0));
    rows[0].token_usage.as_mut().unwrap().metered_cost_nanos = Some(u64::MAX);
    assert_eq!(
        RunUsage::from_messages(&rows, 0)
            .unwrap()
            .metered_cost_nanos,
        None
    );
    rows[0].token_usage.as_mut().unwrap().input_tokens = u64::MAX;
    assert!(RunUsage::from_messages(&rows, 0).is_none());
    rows[0].token_usage.as_mut().unwrap().input_tokens = 0;
    rows[0].token_usage.as_mut().unwrap().partial = true;
    assert!(RunUsage::from_messages(&rows, 0).is_none());
    // A zero-valued relay response is not a full round even if the next
    // response comes from a provider with complete usage.
    let first = rows[0].token_usage.as_mut().unwrap();
    first.partial = false;
    first.response_only = true;
    assert!(RunUsage::from_messages(&rows, 0).is_none());
    assert!(RunUsage::from_messages(&rows, 1).is_some());
    rows[0].token_usage = None;
    assert!(RunUsage::from_messages(&rows, 0).is_none());
}

#[test]
fn ndjson_token_snapshots_are_not_accumulated_or_assigned_a_default_ttl() {
    let mut state = NdjsonRunState::default();
    let mut bytes = Vec::new();
    for ttls in [
        Some(crate::message::CacheWriteTtls {
            five_minutes: 2,
            one_hour: 3,
        }),
        None,
    ] {
        emit_ndjson_event(
            &mut bytes,
            &mut state,
            crate::protocol::ServerEvent::TokenUsage {
                prompt_tokens: None,
                input: 10,
                output: 4,
                response_only: false,
                cache_read_input: None,
                cache_creation_input: Some(5),
                cache_write_ttls: ttls,
                pricing: None,
                effective_budget: None,
            },
        )
        .unwrap();
    }
    let events: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&bytes)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        events[0]["cache_write_ttls"],
        json!({"five_minutes":2,"one_hour":3})
    );
    assert!(events[1].get("cache_write_ttls").is_none());
    assert_eq!(events[1]["input"], 10);
    assert_eq!(events[1]["cache_creation_input"], 5);
    assert!(events[1].get("prompt_tokens").is_none());
    assert!(events[1].get("pricing").is_none());
}
