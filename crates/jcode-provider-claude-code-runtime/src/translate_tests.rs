// Purpose: Replay recorded CLI envelopes and verify translated deltas, tools, usage and errors.
// Invariants: Emit each content block once and retain account-specific failure information.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/translate_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/events.rs
// ├── crates/jcode-provider-claude-code-runtime/src/translate/limits.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fixtures/permission.jsonl
// ├── crates/jcode-provider-claude-code-runtime/tests/fixtures/sdk_mcp.jsonl
// ├── crates/jcode-provider-claude-code-runtime/tests/fixtures/simple.jsonl
// ├── crates/jcode-provider-claude-code-runtime/tests/fixtures/tool.jsonl
// └── external: serde_json [test]
use super::*;
use jcode_provider_core::usage_limit_resume::usage_limit_hint_from_text;
use serde_json::json;

const SIMPLE: &str = include_str!("../tests/fixtures/simple.jsonl");
const TOOL: &str = include_str!("../tests/fixtures/tool.jsonl");
const PERMISSION: &str = include_str!("../tests/fixtures/permission.jsonl");
const SDK_MCP: &str = include_str!("../tests/fixtures/sdk_mcp.jsonl");

fn clock() -> i64 {
    1_791_100_000
}

fn run(fixture: &str) -> (Vec<StreamEvent>, Vec<LineOutcome>) {
    let mut t = Translator::new("claude auth login", None).with_clock(clock);
    let mut events = Vec::new();
    let mut outcomes = Vec::new();
    for line in fixture.lines().filter(|l| !l.trim().is_empty()) {
        let value: Value = serde_json::from_str(line).unwrap();
        let ty = value.get("type").and_then(Value::as_str).unwrap_or("");
        if ty.starts_with("control_") {
            continue;
        }
        let outcome = t.handle(&value);
        events.extend(outcome.events.iter().cloned());
        outcomes.push(outcome);
    }
    (events, outcomes)
}

fn text(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn simple_turn_streams_text_once_and_ends() {
    let (events, outcomes) = run(SIMPLE);
    assert_eq!(
        text(&events),
        "OK",
        "snapshot text must not duplicate partials"
    );
    assert!(matches!(events.first(), Some(StreamEvent::ThinkingStart)));
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ThinkingEnd)));
    let usage: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, StreamEvent::TokenUsage { .. }))
        .collect();
    assert_eq!(usage.len(), 1, "message_delta usage only: {usage:?}");
    assert!(matches!(
        usage[0],
        StreamEvent::TokenUsage {
            output_tokens: Some(55),
            cache_read_input_tokens: Some(13803),
            ..
        }
    ));
    assert!(matches!(
        events.last(),
        Some(StreamEvent::MessageEnd { stop_reason: Some(r) }) if r == "end_turn"
    ));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::Error { .. }))
    );
    let finished: Vec<_> = outcomes.iter().filter(|o| o.turn_finished).collect();
    assert_eq!(finished.len(), 1);
    assert_eq!(
        finished[0].session_id.as_deref(),
        Some("8a32e911-d927-4172-9b1c-d4399dd50dc2")
    );
    assert!(
        outcomes
            .iter()
            .any(|o| o.session_id.is_some() && !o.turn_finished)
    );
    let limits = outcomes.iter().find_map(|o| o.rate_limits.clone()).unwrap();
    assert_eq!(limits.status, "allowed_warning");
    assert_eq!(limits.seven_day.unwrap().utilization, Some(0.89));
    assert_eq!(limits.five_hour.unwrap().resets_at, Some(1791123600));
    assert!(!outcomes.iter().any(|o| o.rate_limit_rejected));
}

#[test]
fn tool_turn_without_partials_uses_snapshots() {
    let (events, _) = run(TOOL);
    let pos_start = events
        .iter()
        .position(|e| matches!(e, StreamEvent::ToolUseStart { id, name } if id == "toolu_015k6qhFR4NpzYda6vra2umD" && name == "Read"))
        .expect("tool start");
    assert!(
        matches!(&events[pos_start + 1], StreamEvent::ToolInputDelta(j) if j.contains("note.txt"))
    );
    assert!(matches!(events[pos_start + 2], StreamEvent::ToolUseEnd));
    assert!(events.iter().any(|e| matches!(e,
        StreamEvent::ToolResult { tool_use_id, content, is_error: false }
            if tool_use_id == "toolu_015k6qhFR4NpzYda6vra2umD" && content == "1\thello\n2\t")));
    assert_eq!(text(&events), "hello");
    // usage reported once per API message (two messages), not result total.
    let usage = events
        .iter()
        .filter(|e| matches!(e, StreamEvent::TokenUsage { .. }))
        .count();
    assert_eq!(usage, 2);
    assert!(matches!(
        events.last(),
        Some(StreamEvent::MessageEnd { .. })
    ));
}

#[test]
fn permission_fixture_reports_write_tool_and_result() {
    let (events, _) = run(PERMISSION);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolUseStart { name, .. } if name == "Write"))
    );
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolResult { content, .. } if content.starts_with("File created successfully"))));
    assert_eq!(text(&events), "Done.");
}

#[test]
fn sdk_mcp_tool_names_are_stripped_for_display() {
    let (events, _) = run(SDK_MCP);
    let names: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::ToolUseStart { name, .. } => Some(name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(names, vec!["ToolSearch", "echo"]);
    assert!(events.iter().any(|e| matches!(e, StreamEvent::ToolResult { content, .. } if content == "[tool loaded: mcp__jcode__echo]")));
    assert!(
        events.iter().any(
            |e| matches!(e, StreamEvent::ToolResult { content, .. } if content == "echo:MCPOK")
        )
    );
    assert_eq!(text(&events), "echo:MCPOK");
}

#[test]
fn display_names_never_hit_reexecuted_tools() {
    assert_eq!(display_tool_name("mcp__jcode__memory"), "memory");
    assert_eq!(
        display_tool_name("mcp__jcode__selfdev"),
        "mcp__jcode__selfdev"
    );
    assert_eq!(display_tool_name("communicate"), "claude_code_communicate");
    assert_eq!(display_tool_name("Bash"), "Bash");
}

#[test]
fn subagent_partials_are_ignored() {
    let mut t = Translator::new("x", None);
    let out = t.handle(&json!({"type":"stream_event","parent_tool_use_id":"toolu_1",
        "event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"inner"}}}));
    assert!(out.events.is_empty());
    let out = t.handle(&json!({"type":"assistant","parent_tool_use_id":"toolu_1",
        "message":{"id":"m","content":[{"type":"tool_use","id":"t2","name":"Grep","input":{}}]}}));
    assert!(
        matches!(&out.events[..], [StreamEvent::StatusDetail { detail }] if detail == "Subagent: Grep")
    );
    let out = t.handle(&json!({"type":"user","parent_tool_use_id":"toolu_1",
        "message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"x"}]}}));
    assert!(out.events.is_empty());
}

#[test]
fn captured_rate_limit_event_becomes_account_usage_windows() {
    let (_, outcomes) = run(SIMPLE);
    let limits = outcomes
        .into_iter()
        .find_map(|o| o.rate_limits)
        .expect("fixture has a rate_limit_event");
    let usage = limits.account_usage("Claude Code".into()).unwrap();
    assert_eq!(
        serde_json::to_value(&usage).unwrap(),
        json!({
            "provider": "anthropic", "label": "Claude Code", "exhausted": false,
            "checkedAt": "2026-10-04T07:46:40Z",
            "windows": [
                {"id": "five_hour", "kind": "session", "label": "5h", "usedPercent": 6.0,
                 "resetsAt": "2026-10-04T14:20:00Z", "windowDurationMins": 300},
                {"id": "seven_day", "kind": "weekly", "label": "7d", "usedPercent": 89.0,
                 "resetsAt": "2026-10-09T20:00:00Z", "windowDurationMins": 10080}
            ]
        })
    );
}

#[test]
fn account_usage_keeps_only_reported_windows() {
    // A per-model limit that `unifiedWindows` does not carry is added as `other`.
    let limits = ClaudeCodeRateLimits::from_event(
        &json!({"status":"rejected","rateLimitType":"seven_day_opus","utilization":1.0,
            "resetsAt": clock() + 3600,"isUsingOverage":false,
            "unifiedWindows":{"five_hour":{"utilization":0.2}}}),
        clock(),
    );
    let usage = limits.account_usage("Claude Code".into()).unwrap();
    assert!(usage.exhausted);
    let windows: Vec<_> = usage
        .windows
        .iter()
        .map(|w| {
            (
                w.id.as_str(),
                w.kind.as_str(),
                w.label.as_str(),
                w.used_percent,
            )
        })
        .collect();
    assert_eq!(
        windows,
        [
            ("five_hour", "session", "5h", 20.0),
            ("seven_day_opus", "other", "weekly Opus", 100.0)
        ]
    );
    assert_eq!(usage.windows[0].resets_at, None, "no reset was reported");

    // No utilization and no rejection: nothing to report, so no entry.
    let empty = ClaudeCodeRateLimits::from_event(&json!({"status":"allowed"}), clock());
    assert_eq!(empty.account_usage("Claude Code".into()), None);
}

#[test]
fn rate_limit_rejected_yields_retry_after() {
    let mut t = Translator::new("x", None).with_clock(clock);
    let out = t.handle(&json!({"type":"rate_limit_event","rate_limit_info":{
        "status":"rejected","resetsAt": clock() + 7200,"rateLimitType":"five_hour",
        "utilization":1.0,"isUsingOverage":false}}));
    assert!(out.rate_limit_rejected);
    match &out.events[..] {
        [
            StreamEvent::Error {
                message,
                retry_after_secs,
            },
        ] => {
            assert_eq!(*retry_after_secs, Some(7200));
            assert!(message.contains("5-hour limit reached"), "{message}");
            assert!(message.contains("2h 0m"));
            assert!(message.contains("[account-usage-limit resets_at="));
        }
        other => panic!("unexpected {other:?}"),
    }
}

/// Resumable, but no reason to switch accounts, whatever window it names.
#[test]
fn short_rate_limit_is_a_usage_limit_but_no_exhaustion() {
    use jcode_provider_core::{FailoverDecision, classify_failover_error_message};
    for kind in ["five_hour", "seven_day", "seven_day_opus", "overage", "new"] {
        let error = rate_limit_error(&rejected(kind, 120), clock(), "Claude Code");
        let StreamEvent::Error {
            message,
            retry_after_secs,
        } = error
        else {
            unreachable!()
        };
        assert_eq!(retry_after_secs, Some(120));
        assert!(!message.contains("[account-usage-limit"), "{message}");
        let decision = classify_failover_error_message(&message);
        assert_eq!(decision, FailoverDecision::None, "{message}");
        let hint = usage_limit_hint_from_text(&message, clock()).expect(&message);
        assert!(hint.reset_in_secs() >= Some(120), "{message}");
    }
}

#[test]
fn authentication_failure_is_actionable() {
    let mut t = Translator::new("CLAUDE_CONFIG_DIR=/h claude auth login", None);
    t.handle(&json!({"type":"assistant","error":"authentication_failed",
        "message":{"id":"m1","content":[{"type":"text","text":"Invalid API key · Please run /login"}]}}));
    assert!(t.auth_failed());
    let out = t.handle(&json!({"type":"result","subtype":"success","is_error":true,
        "result":"Invalid API key","session_id":"s"}));
    assert!(out.turn_finished);
    assert!(
        out.events
            .iter()
            .any(|e| matches!(e, StreamEvent::Error { message, .. }
        if message.contains("CLAUDE_CONFIG_DIR=/h claude auth login")))
    );
}

#[test]
fn overloaded_and_error_subtypes() {
    let mut t = Translator::new("x", None);
    let out = t.handle(&json!({"type":"result","subtype":"success","is_error":true,
        "api_error_status":529,"result":"overloaded"}));
    assert!(out.events.iter().any(
        |e| matches!(e, StreamEvent::Error { message, .. } if message.contains("overloaded (529)"))
    ));

    let mut t = Translator::new("x", None);
    let out = t.handle(
        &json!({"type":"result","subtype":"error_max_turns","is_error":true,
        "errors":["[ede_diagnostic] hidden","Reached max turns"]}),
    );
    let msg = out
        .events
        .iter()
        .find_map(|e| match e {
            StreamEvent::Error { message, .. } => Some(message.clone()),
            _ => None,
        })
        .unwrap();
    assert!(msg.contains("Reached max turns") && !msg.contains("ede_diagnostic"));

    let mut t = Translator::new("x", None);
    let out = t.handle(
        &json!({"type":"result","subtype":"error_during_execution","is_error":true,
        "terminal_reason":"aborted_streaming","errors":["Request was aborted"]}),
    );
    assert!(
        !out.events
            .iter()
            .any(|e| matches!(e, StreamEvent::Error { .. }))
    );
    assert!(out.turn_finished);
}

#[test]
fn result_for_other_turn_is_ignored() {
    let mut t = Translator::new("x", Some("turn-a".into()));
    let out =
        t.handle(&json!({"type":"result","subtype":"success","user_message_uuids":["turn-b"]}));
    assert!(!out.turn_finished && out.events.is_empty());
    let out =
        t.handle(&json!({"type":"result","subtype":"success","user_message_uuids":["turn-a"]}));
    assert!(out.turn_finished);
}

#[test]
fn compaction_and_retry_status() {
    let mut t = Translator::new("x", None);
    let out = t.handle(&json!({"type":"system","subtype":"compact_boundary",
        "compact_metadata":{"trigger":"manual","pre_tokens":12345}}));
    assert!(
        matches!(&out.events[..], [StreamEvent::Compaction { trigger, pre_tokens: Some(12345), .. }] if trigger == "manual")
    );
    let out = t.handle(&json!({"type":"system","subtype":"api_retry","attempt":2,"max_retries":10,"error_status":500}));
    assert!(
        matches!(&out.events[..], [StreamEvent::StatusDetail { detail }] if detail == "Claude API retry 2/10 (500)")
    );
}

#[test]
fn separate_messages_get_paragraph_break() {
    let mut t = Translator::new("x", None);
    let a = t.handle(
        &json!({"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"one"}]}}),
    );
    let b = t.handle(
        &json!({"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"two"}]}}),
    );
    let all: Vec<_> = a.events.into_iter().chain(b.events).collect();
    assert_eq!(text(&all), "one\n\ntwo");
}

const OPUS: &str = "claude-opus-4-8";
const NO_RESET: &str =
    "Claude Code usage limit reached. Send the message again once the limit resets.";

fn rejected(kind: &str, resets_in: i64) -> ClaudeCodeRateLimits {
    ClaudeCodeRateLimits {
        status: "rejected".into(),
        rate_limit_type: Some(kind.into()),
        resets_at: Some(clock() + resets_in),
        ..Default::default()
    }
}

type Limits = Option<ClaudeCodeRateLimits>;

/// The one error of a turn on a child that last reported `known` and runs
/// `model`. After `first`, Claude Code rejects the turn with no
/// `rate_limit_event` of its own.
fn repeated_rejection(known: Limits, model: &str, first: Value) -> (String, Option<u64>) {
    let limit = json!({"type":"assistant","error":"rate_limit","message":{"id":"m","content":[]}});
    let result = json!({"type":"result","is_error":true,"api_error_status":429});
    turn_error(known, model, &[first, limit, result])
}

fn turn_error(known: Limits, model: &str, lines: &[Value]) -> (String, Option<u64>) {
    let mut t = Translator::new("x", None)
        .with_clock(clock)
        .with_known_limits(known, model.into());
    let events = lines.iter().flat_map(|line| t.handle(line).events);
    let errors: Vec<_> = events
        .filter_map(|event| match event {
            StreamEvent::Error {
                message,
                retry_after_secs,
            } => Some((message, retry_after_secs)),
            _ => None,
        })
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    errors[0].clone()
}

#[test]
fn repeated_rejection_keeps_the_known_reset() {
    let sonnet = "claude-sonnet-5";
    for (kind, model) in [
        ("five_hour", sonnet),
        ("seven_day", OPUS),
        ("seven_day_opus", OPUS),
        ("seven_day_sonnet", sonnet),
    ] {
        let (message, retry) = repeated_rejection(Some(rejected(kind, 7200)), model, json!({}));
        assert_eq!(retry, Some(7200), "{message}");
        let marker = format!("[account-usage-limit resets_at={}]", clock() + 7200);
        assert!(message.contains(&marker), "{message}");
    }
}

#[test]
fn repeated_rejection_never_borrows_a_reset_that_does_not_apply() {
    let changes: [fn(&mut ClaudeCodeRateLimits); 8] = [
        |l| l.resets_at = Some(clock()),
        |l| l.status = "allowed".into(),
        |l| l.is_using_overage = true,
        |l| l.rate_limit_type = None,
        // Windows of unknown reach, and another model's.
        |l| l.rate_limit_type = Some("overage".into()),
        |l| l.rate_limit_type = Some("seven_day_sonnet".into()),
        // Not model families, though the model id contains them.
        |l| l.rate_limit_type = Some("seven_day_a".into()),
        |l| l.rate_limit_type = Some("seven_day_claude".into()),
    ];
    let mut cases = vec![None];
    cases.extend(changes.map(|change| {
        let mut limits = rejected("five_hour", 7200);
        change(&mut limits);
        Some(limits)
    }));
    let no_reset = (NO_RESET.to_string(), None);
    for known in cases {
        let error = repeated_rejection(known.clone(), OPUS, json!({}));
        assert_eq!(error, no_reset, "{known:?}");
    }
    // A fresh report in this turn outranks the known rejection.
    let allowed = json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}});
    let known = Some(rejected("five_hour", 7200));
    assert_eq!(repeated_rejection(known, OPUS, allowed), no_reset);
}

#[test]
fn a_known_limit_leaves_other_errors_alone() {
    let failed = json!({"type":"result","subtype":"error_during_execution","is_error":true,
        "errors":["boom"]});
    let error = turn_error(Some(rejected("five_hour", 7200)), OPUS, &[failed]);
    assert_eq!(error, ("Claude Code error: boom".to_string(), None));
}

/// A subagent's limit is not the main turn's: a later top-level failure keeps
/// its own cause. The main turn's own repeat still counts, with or without a
/// status.
#[test]
fn only_a_top_level_rejection_marks_the_turn_limited() {
    let failed = json!({"type":"result","subtype":"error_during_execution","is_error":true,
        "errors":["boom"]});
    let known = Some(rejected("five_hour", 7200));
    let boom = ("Claude Code error: boom".to_string(), None);
    for (parent, limited) in [(json!("toolu_1"), false), (Value::Null, true)] {
        let limit = json!({"type":"assistant","parent_tool_use_id":parent,"error":"rate_limit",
            "message":{"id":"m","content":[]}});
        let error = turn_error(known.clone(), OPUS, &[limit, failed.clone()]);
        assert_eq!(error.1, limited.then_some(7200), "{error:?}");
        assert_eq!(error == boom, !limited, "{error:?}");
    }
}
