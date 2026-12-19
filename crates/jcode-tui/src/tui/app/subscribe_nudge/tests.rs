// Purpose: Check cooldowns, completion confidence, slow build detection and contextual subscription copy.
// Invariants: Exclude unrelated commands and keep compact status notices on one line.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/subscribe_nudge/tests.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-task-types/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// └── external: serde_json [test]
use super::*;

fn todo(
    status: &str,
    completion_confidence: Option<crate::todo::ConfidenceState>,
) -> crate::todo::TodoItem {
    crate::todo::TodoItem {
        content: "task".to_string(),
        status: status.to_string(),
        priority: "high".to_string(),
        id: "t1".to_string(),
        completion_confidence,
        ..Default::default()
    }
}

#[test]
fn weekly_gate_blocks_within_a_week_and_allows_after() {
    let week = NUDGE_INTERVAL.as_secs();
    // Fresh state (never shown, last_shown 0) allows immediately.
    assert!(weekly_gate_allows(0, week));
    assert!(weekly_gate_allows(0, u64::MAX));
    assert!(weekly_gate_allows(1_000, 1_000 + week));
    assert!(!weekly_gate_allows(1_000, 1_000 + week - 1));
    // `now` before `last_shown` must saturate rather than wrap into
    // "a week has passed" (clock skew / restored backup).
    assert!(!weekly_gate_allows(1_000, 0));
}

#[test]
fn long_task_qualification_requires_all_completed_and_gated_confidence() {
    let gate = crate::todo::ConfidenceState::Validated;
    // Empty list never qualifies.
    assert!(!long_task_todos_qualify(&[]));
    // Incomplete item disqualifies.
    assert!(!long_task_todos_qualify(&[
        todo("completed", Some(gate)),
        todo("in_progress", Some(gate)),
    ]));
    // Low completion confidence disqualifies ("quality gate failed").
    assert!(!long_task_todos_qualify(&[todo(
        "completed",
        Some(crate::todo::ConfidenceState::Plausible)
    )]));
    // Missing confidence disqualifies.
    assert!(!long_task_todos_qualify(&[todo("completed", None)]));
    // All completed at/above the gate qualifies.
    assert!(long_task_todos_qualify(&[
        todo("completed", Some(gate)),
        todo("completed", Some(crate::todo::ConfidenceState::Verified)),
    ]));
}

#[test]
fn long_task_message_reads_support_wording_with_elapsed() {
    let message = long_task_message(Duration::from_secs(60 * 83));
    assert_eq!(
        message,
        "✦ jcode just worked 1h 23m for you. Try Jcode hosted models: /hosted"
    );
    assert!(long_task_message(Duration::from_secs(3600)).contains("worked 1h for you"));
    assert!(long_task_message(Duration::from_secs(59 * 60)).contains("worked 59m for you"));
}

#[test]
fn rate_limit_copy_leads_with_the_hosted_model_value_prop() {
    assert!(RATE_LIMIT_NUDGE_LINE.starts_with("Avoid provider rate limits"));
    assert!(RATE_LIMIT_NUDGE_LINE.contains("/hosted"));
}

#[test]
fn pitch_explains_limits_warnings_tranches_and_next_step() {
    let pitch = subscribe_pitch_markdown();
    assert!(pitch.contains("No subscription"));
    assert!(pitch.contains("monthly spending limit"));
    assert!(pitch.contains("warnings without slowing"));
    assert!(pitch.contains("$20"));
    assert!(pitch.contains("progressively larger tranches"));
    assert!(pitch.contains("month end"));
    assert!(pitch.contains("open source"));
    assert!(pitch.contains("/login jcode"));
    assert!(pitch.contains("/usage"));
    for model in crate::subscription_catalog::curated_models() {
        assert!(pitch.contains(model.display_name));
    }
}

#[test]
fn elapsed_formatting_covers_minute_and_hour_shapes() {
    assert_eq!(format_elapsed(Duration::from_secs(60 * 61)), "1h 1m");
    assert_eq!(format_elapsed(Duration::from_secs(7200)), "2h");
    assert_eq!(format_elapsed(Duration::from_secs(60 * 45)), "45m");
}

#[test]
fn slow_or_oom_cargo_detection_matches_only_local_cargo_compiles() {
    let bash_call = |cmd: &str| crate::message::ToolCall {
        id: "1".to_string(),
        name: "bash".to_string(),
        input: serde_json::json!({ "command": cmd }),
        intent: None,
        thought_signature: None,
    };
    assert!(is_slow_or_oom_cargo_build(
        &bash_call("cargo build --release"),
        Some(50.0),
        "",
        false
    ));
    assert!(!is_slow_or_oom_cargo_build(
        &bash_call("cargo build"),
        Some(12.0),
        "",
        false
    ));
    assert!(is_slow_or_oom_cargo_build(
        &bash_call("cargo test -p jcode"),
        Some(10.0),
        "error: process didn't exit successfully (signal: 9, SIGKILL: kill)",
        true
    ));
    assert!(!is_slow_or_oom_cargo_build(
        &bash_call("justrust test -p jcode"),
        Some(90.0),
        "",
        false
    ));
    assert!(!is_slow_or_oom_cargo_build(
        &bash_call("ls -la"),
        Some(60.0),
        "",
        false
    ));
}

#[test]
fn contextual_subscribe_pitch_explains_subscribe_and_use_steps() {
    let pricing = crate::subscription_catalog::JCODE_PRICING_URL;

    let inference = subscribe_pitch_for_trigger(Some(SubscribeNudgeTrigger::RateLimited));
    assert!(inference.contains("Jcode Inference"));
    assert!(inference.contains(pricing));
    assert!(inference.contains("/model"));

    let cloud = subscribe_pitch_for_trigger(Some(SubscribeNudgeTrigger::TurnInterrupted));
    assert!(cloud.contains("Jcode Cloud"));
    assert!(cloud.contains(pricing));
    assert!(cloud.contains("/cloud"));

    let justrust = subscribe_pitch_for_trigger(Some(SubscribeNudgeTrigger::SlowRustBuild));
    assert!(justrust.contains("justrust"));
    assert!(justrust.contains(pricing));
    assert!(justrust.contains("justrust check"));

    assert_eq!(
        subscribe_pitch_for_trigger(None),
        subscribe_pitch_markdown()
    );
}

#[test]
fn contextual_status_notices_are_single_line_and_compact() {
    for notice in [
        RATE_LIMIT_NUDGE_NOTICE,
        CLOUD_DISCONNECT_NUDGE_NOTICE,
        SLOW_RUST_BUILD_NUDGE_NOTICE,
    ] {
        assert!(
            !notice.contains('\n'),
            "notice must be single-line: {notice}"
        );
        assert!(
            notice.len() <= 75,
            "notice too wide ({} chars): {notice}",
            notice.len()
        );
    }
}
