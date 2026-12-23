// Purpose: Round-trip per-assistant usage receipts through export, pacing edits and JSON.
// Invariants: Preserve absent and partial reports and avoid assigning a price to incomplete legacy data.
// Outbound module/file tree:
// crates/jcode-app-core/src/replay/tests/receipts.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-app-core/src/replay/export.rs
// ├── crates/jcode-app-core/src/replay/loading.rs
// ├── crates/jcode-app-core/src/replay/tests.rs
// ├── crates/jcode-base/src/session.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn replay_receipts_survive_export_auto_edit_and_json_per_assistant_round() {
    use serde_json::json;
    let session: Session = serde_json::from_value(json!({
        "id":"offline-receipts", "created_at":"2026-01-01T00:00:00Z",
        "updated_at":"2026-01-01T00:01:00Z", "messages":[
            {"id":"tool", "role":"assistant", "content":[
                {"type":"tool_use", "id":"t", "name":"read", "input":{}}
            ], "token_usage":{"input_tokens":42, "output_tokens":11,
                "cache_read_input_tokens":20, "cache_creation_input_tokens":0, "prompt_tokens":62,
                "metered_cost_nanos":u64::MAX}},
            {"id":"result", "role":"user", "content":[
                {"type":"tool_result", "tool_use_id":"t", "content":"ok"}
            ]},
            {"id":"partial", "role":"assistant", "content":[{"type":"text","text":"reply"}],
                "token_usage":{"input_tokens":0, "output_tokens":5, "partial":true}},
            {"id":"absent", "role":"assistant", "content":[]},
            {"id":"free", "role":"assistant", "content":[],
                "token_usage":{"input_tokens":0, "output_tokens":0, "metered_cost_nanos":0}},
            {"id":"legacy", "role":"assistant", "content":[],
                "token_usage":{"input_tokens":7, "output_tokens":1}}
        ]
    }))
    .unwrap();
    let timeline = auto_edit_timeline(&export_timeline(&session), &AutoEditOpts::default());
    let json = serde_json::to_value(&timeline).unwrap();
    let reports: Vec<_> = json
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["event"] == "token_usage")
        .collect();
    assert_eq!(reports.len(), 4, "no counters means no token event");
    assert_eq!(reports[0]["metered_cost_nanos"], u64::MAX);
    assert_eq!(reports[0]["prompt_tokens"], 62);
    assert_eq!(reports[0]["cache_read"], 20);
    assert_eq!(reports[0]["cache_creation"], 0);
    assert_eq!(reports[1]["partial"], true);
    assert_eq!(reports[2]["metered_cost_nanos"], 0);
    assert!(reports[3].get("partial").is_none());
    assert!(reports[3].get("metered_cost_nanos").is_none());

    let decoded: Vec<TimelineEvent> = serde_json::from_value(json).unwrap();
    let mut unavailable = Vec::new();
    let mut reports = Vec::new();
    for (_, event) in timeline_to_replay_events(&decoded) {
        match event {
            ReplayEvent::StartProcessing { usage_unavailable } => {
                unavailable.push(usage_unavailable);
            }
            ReplayEvent::Server(ServerEvent::TokenUsage {
                input,
                output,
                prompt_tokens,
                pricing,
                ..
            }) => reports.push((input, output, prompt_tokens, pricing)),
            _ => {}
        }
    }
    assert_eq!(unavailable, [false, false, true, false, false]);
    assert_eq!(
        reports,
        [
            (
                42,
                11,
                Some(62),
                Some(UsagePricingStatus::Metered { nanos: u64::MAX })
            ),
            (0, 5, None, Some(UsagePricingStatus::Partial)),
            (0, 0, None, Some(UsagePricingStatus::Metered { nanos: 0 })),
            (7, 1, None, None),
        ]
    );
}

#[test]
fn replay_receipts_omitted_response_without_a_later_reply_survives_auto_edit_and_json() {
    use serde_json::json;
    let mut session: Session = serde_json::from_value(json!({
        "id":"replay-gap", "created_at":"2026-01-01T00:00:00Z",
        "updated_at":"2026-01-01T00:01:00Z", "omitted_response_after":["q"],
        "messages":[{"id":"q", "role":"user", "content":[{"type":"text", "text":"hello"}]}]
    }))
    .unwrap();
    let timeline = auto_edit_timeline(&export_timeline(&session), &AutoEditOpts::default());
    let json = serde_json::to_value(timeline).unwrap();
    assert_eq!(json[1]["duration"], 0);
    let decoded: Vec<TimelineEvent> = serde_json::from_value(json).unwrap();
    assert!(matches!(
        timeline_to_replay_events(&decoded).as_slice(),
        [
            (_, ReplayEvent::UserMessage { .. }),
            (
                _,
                ReplayEvent::StartProcessing {
                    usage_unavailable: true
                }
            ),
            (_, ReplayEvent::Server(ServerEvent::Done { .. }))
        ]
    ));

    // A different row at the same index after a rewind has no gap.
    session.messages[0].id = "replacement".into();
    assert_eq!(export_timeline(&session).len(), 2);
}

#[test]
fn replay_receipts_do_not_price_legacy_or_contradictory_partial_reports() {
    let timeline: Vec<TimelineEvent> = serde_json::from_str(
        r#"[
        {"t":0,"event":"thinking"},
        {"t":1,"event":"token_usage","input":15,"output":1},
        {"t":2,"event":"token_usage","input":0,"output":2,"partial":true,"metered_cost_nanos":100}
    ]"#,
    )
    .unwrap();
    let events = timeline_to_replay_events(&timeline);
    assert!(matches!(
        events[1].1,
        ReplayEvent::Server(ServerEvent::TokenUsage { pricing: None, .. })
    ));
    assert!(matches!(
        events[2].1,
        ReplayEvent::Server(ServerEvent::TokenUsage {
            pricing: Some(UsagePricingStatus::Partial),
            ..
        })
    ));
}
