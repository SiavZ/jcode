use super::*;
use crate::plan::PlanItem;
use crate::protocol::SwarmMemberStatus;
use crate::session::{StoredReplayEvent, StoredReplayEventKind};
use chrono::{Duration, Utc};
use std::ffi::OsString;

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvVarGuard {
    key: &'static str,
    prev: Option<OsString>,
}

impl EnvVarGuard {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = &self.prev {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

fn thinking(duration: u64) -> TimelineEventKind {
    TimelineEventKind::Thinking {
        duration,
        usage_unavailable: false,
    }
}

#[test]
fn test_timeline_roundtrip() {
    let events = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::UserMessage {
                text: "hello".to_string(),
            },
        },
        TimelineEvent {
            t: 500,
            kind: thinking(1000),
        },
        TimelineEvent {
            t: 1500,
            kind: TimelineEventKind::StreamText {
                text: "Hi there!".to_string(),
                speed: 80,
            },
        },
        TimelineEvent {
            t: 2000,
            kind: TimelineEventKind::Done,
        },
    ];

    // Serialize to JSON
    let json = serde_json::to_string_pretty(&events).unwrap();
    assert!(json.contains("user_message"));
    assert!(json.contains("stream_text"));

    // Deserialize back
    let parsed: Vec<TimelineEvent> = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed.len(), 4);
    assert_eq!(parsed[0].t, 0);
    assert_eq!(parsed[2].t, 1500);
}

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

#[test]
fn test_timeline_to_replay_events() {
    let events = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::StreamText {
                text: "Hello world".to_string(),
                speed: 80,
            },
        },
        TimelineEvent {
            t: 500,
            kind: TimelineEventKind::Done,
        },
    ];

    let replay_events = timeline_to_replay_events(&events);
    assert!(!replay_events.is_empty());

    // First event should be a Server(TextDelta)
    match &replay_events[0].1 {
        ReplayEvent::Server(ServerEvent::TextDelta { text }) => assert!(!text.is_empty()),
        _ => panic!("Expected Server(TextDelta)"),
    }

    // Last event should be Server(Done)
    match &replay_events.last().unwrap().1 {
        ReplayEvent::Server(ServerEvent::Done { .. }) => {}
        _ => panic!("Expected Server(Done)"),
    }
}

#[test]
fn test_timeline_to_replay_events_caps_initial_idle() {
    let events = vec![
        TimelineEvent {
            t: 8_000,
            kind: TimelineEventKind::UserMessage {
                text: "hello".to_string(),
            },
        },
        TimelineEvent {
            t: 8_500,
            kind: thinking(800),
        },
    ];

    let replay_events = timeline_to_replay_events(&events);
    assert_eq!(replay_events[0].0, 0);
    assert!(matches!(
        replay_events[0].1,
        ReplayEvent::UserMessage { .. }
    ));
}

#[test]
fn test_cap_initial_replay_idle_shifts_timeline_start() {
    let mut events = vec![
        TimelineEvent {
            t: 8_000,
            kind: TimelineEventKind::UserMessage {
                text: "hello".to_string(),
            },
        },
        TimelineEvent {
            t: 8_750,
            kind: thinking(800),
        },
    ];

    cap_initial_replay_idle(&mut events);
    assert_eq!(events[0].t, 0);
    assert_eq!(events[1].t, 750);
}

#[test]
fn test_tool_events() {
    let events = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::ToolStart {
                name: "file_read".to_string(),
                input: serde_json::json!({"file_path": "/tmp/test.rs"}),
            },
        },
        TimelineEvent {
            t: 500,
            kind: TimelineEventKind::ToolDone {
                name: "file_read".to_string(),
                output: "fn main() {}".to_string(),
                is_error: false,
            },
        },
    ];

    let replay_events = timeline_to_replay_events(&events);
    let types: Vec<&str> = replay_events
        .iter()
        .filter_map(|(_, e)| match e {
            ReplayEvent::Server(se) => Some(match se {
                ServerEvent::ToolStart { .. } => "start",
                ServerEvent::ToolInput { .. } => "input",
                ServerEvent::ToolExec { .. } => "exec",
                ServerEvent::ToolDone { .. } => "done",
                _ => "other",
            }),
            _ => None,
        })
        .collect();
    assert!(types.contains(&"start"));
    assert!(types.contains(&"exec"));
    assert!(types.contains(&"done"));
}

#[test]
fn test_user_message_and_thinking() {
    let events = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::UserMessage {
                text: "hello".to_string(),
            },
        },
        TimelineEvent {
            t: 500,
            kind: thinking(800),
        },
        TimelineEvent {
            t: 1300,
            kind: TimelineEventKind::StreamText {
                text: "Hi!".to_string(),
                speed: 80,
            },
        },
    ];

    let replay_events = timeline_to_replay_events(&events);

    // First should be UserMessage
    assert!(matches!(
        &replay_events[0].1,
        ReplayEvent::UserMessage { .. }
    ));

    // Second should be StartProcessing
    assert!(matches!(
        &replay_events[1].1,
        ReplayEvent::StartProcessing {
            usage_unavailable: false
        }
    ));

    // Third should be Server(TextDelta)
    assert!(matches!(
        &replay_events[2].1,
        ReplayEvent::Server(ServerEvent::TextDelta { .. })
    ));
}

#[test]
fn test_tool_ids_match_between_start_and_done() {
    let events = vec![
        TimelineEvent {
            t: 0,
            kind: TimelineEventKind::ToolStart {
                name: "file_read".to_string(),
                input: serde_json::json!({"file_path": "/tmp/test.rs"}),
            },
        },
        TimelineEvent {
            t: 500,
            kind: TimelineEventKind::ToolDone {
                name: "file_read".to_string(),
                output: "fn main() {}".to_string(),
                is_error: false,
            },
        },
    ];

    let replay_events = timeline_to_replay_events(&events);

    let start_id = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolStart { id, .. }) => Some(id.clone()),
        _ => None,
    });
    let exec_id = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolExec { id, .. }) => Some(id.clone()),
        _ => None,
    });
    let done_id = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolDone { id, .. }) => Some(id.clone()),
        _ => None,
    });

    assert!(start_id.is_some(), "Should have ToolStart");
    assert_eq!(start_id, exec_id, "ToolStart and ToolExec IDs must match");
    assert_eq!(start_id, done_id, "ToolStart and ToolDone IDs must match");
}

#[test]
fn test_batch_tool_input_preserved() {
    let batch_input = serde_json::json!({
        "tool_calls": [
            {"tool": "file_read", "parameters": {"file_path": "/tmp/a.rs"}},
            {"tool": "file_read", "parameters": {"file_path": "/tmp/b.rs"}},
            {"tool": "file_grep", "parameters": {"pattern": "foo"}},
        ]
    });

    let events = vec![
            TimelineEvent {
                t: 0,
                kind: TimelineEventKind::ToolStart {
                    name: "batch".to_string(),
                    input: batch_input.clone(),
                },
            },
            TimelineEvent {
                t: 1000,
                kind: TimelineEventKind::ToolDone {
                    name: "batch".to_string(),
                    output: "--- [1] file_read ---\nok\n--- [2] file_read ---\nok\n--- [3] file_grep ---\nok".to_string(),
                    is_error: false,
                },
            },
        ];

    let replay_events = timeline_to_replay_events(&events);

    // Verify the ToolInput delta contains the batch input
    let input_delta = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolInput { delta, .. }) => Some(delta.clone()),
        _ => None,
    });
    assert!(
        input_delta.is_some(),
        "Should have ToolInput with batch params"
    );
    let parsed: serde_json::Value = serde_json::from_str(&input_delta.unwrap()).unwrap();
    let tool_calls = parsed.get("tool_calls").and_then(|v| v.as_array());
    assert_eq!(
        tool_calls.map(|a| a.len()),
        Some(3),
        "Batch should have 3 tool calls"
    );

    // Verify IDs match
    let start_id = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolStart { id, .. }) => Some(id.clone()),
        _ => None,
    });
    let done_id = replay_events.iter().find_map(|(_, e)| match e {
        ReplayEvent::Server(ServerEvent::ToolDone { id, .. }) => Some(id.clone()),
        _ => None,
    });
    assert_eq!(
        start_id, done_id,
        "Batch ToolStart and ToolDone IDs must match"
    );
}
mod pacing;
mod swarm;
