// Purpose: Check message previews, task labels, report limits, output tails and channel membership.
// Invariants: Retain the latest output within budget and place lane state before the final response.
// Outbound module/file tree:
// crates/jcode-swarm-core/src/tests.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-swarm-core/src/channels.rs
// └── crates/jcode-swarm-core/src/lib.rs
use super::*;

fn plan_item(id: &str, content: &str) -> PlanItem {
    PlanItem {
        id: id.to_string(),
        content: content.to_string(),
        status: "queued".to_string(),
        priority: "normal".to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: None,
    }
}

#[test]
fn truncate_detail_collapses_whitespace_and_ellipsizes() {
    assert_eq!(truncate_detail("hello   there\nworld", 11), "hello th...");
}

#[test]
fn validate_swarm_tldr_allows_short_body_without_tldr() {
    assert_eq!(validate_swarm_tldr(None, "quick note", "this DM"), Ok(None));
}

#[test]
fn validate_swarm_tldr_derives_preview_for_long_body() {
    for length in [241, 244, 4000] {
        let body = "界".repeat(length);
        for context in [
            "this DM",
            "this message",
            "this broadcast",
            "this channel message",
            "this report",
        ] {
            let preview = validate_swarm_tldr(None, &body, context).unwrap().unwrap();
            assert_eq!(
                preview,
                format!("{}...", "界".repeat(MAX_SWARM_TLDR_CHARS - 3))
            );
            assert_eq!(body.chars().count(), length);
        }
    }
}

#[test]
fn validate_swarm_tldr_fallback_collapses_whitespace() {
    let body = format!("  hello\n\tworld{}", " ".repeat(240));
    assert_eq!(
        validate_swarm_tldr(None, &body, "this DM"),
        Ok(Some("hello world".into()))
    );
    assert_eq!(
        validate_swarm_tldr(None, &" ".repeat(241), "this DM"),
        Ok(None)
    );
    assert_eq!(
        validate_swarm_tldr(None, &"界".repeat(240), "this DM"),
        Ok(None)
    );
}

#[test]
fn validate_swarm_tldr_normalizes_whitespace() {
    let body = "x".repeat(SWARM_TLDR_REQUIRED_OVER_CHARS + 1);
    assert_eq!(
        validate_swarm_tldr(Some("  did\nthe   thing  "), &body, "this report"),
        Ok(Some("did the thing".to_string()))
    );
}

#[test]
fn validate_swarm_tldr_preserves_overlong_tldr() {
    for summary_chars in [MAX_SWARM_TLDR_CHARS, MAX_SWARM_TLDR_CHARS + 1, 1000] {
        let tldr = "界".repeat(summary_chars);
        for body_chars in [4, SWARM_TLDR_REQUIRED_OVER_CHARS + 1] {
            let body = "x".repeat(body_chars);
            assert_eq!(
                validate_swarm_tldr(Some(&tldr), &body, "this message"),
                Ok(Some(tldr.clone()))
            );
        }
    }
}

#[test]
fn validate_swarm_tldr_normalizes_overlong_tldr() {
    let tldr = "summary".repeat(MAX_SWARM_TLDR_CHARS);
    assert_eq!(
        validate_swarm_tldr(Some(&format!("  {tldr}\n  done  ")), "body", "this report"),
        Ok(Some(format!("{tldr} done")))
    );
}

#[test]
fn validate_swarm_tldr_blank_tldr_counts_as_missing() {
    let body = "x".repeat(SWARM_TLDR_REQUIRED_OVER_CHARS + 1);
    assert_eq!(
        validate_swarm_tldr(Some(" \n\t "), &body, "this DM"),
        validate_swarm_tldr(None, &body, "this DM")
    );
    assert_eq!(
        validate_swarm_tldr(Some("   "), "short", "this DM"),
        Ok(None)
    );
}

#[test]
fn summarize_plan_items_limits_output() {
    let items = vec![
        plan_item("a", "first"),
        plan_item("b", "second"),
        plan_item("c", "third"),
    ];
    assert_eq!(summarize_plan_items(&items, 2), "first; second (+1 more)");
}

#[test]
fn output_tail_keeps_newest_chunks_within_token_budget() {
    assert_eq!(
        recent_output_tail(["old", "new", "last"].into_iter(), 3),
        Some("d\n\nnew\n\nlast".into())
    );
    assert_eq!(
        recent_output_tail(["prefix12345678"].into_iter(), 2),
        Some("12345678".into())
    );
    assert_eq!(recent_output_tail(["  ", ""].into_iter(), 100), None);
    assert_eq!(recent_output_tail(["text"].into_iter(), 0), None);
    for budget in 0..20 {
        let tail = recent_output_tail(["世界🦊éfin"].into_iter(), budget);
        if let Some(tail) = tail {
            assert!(tail.len() <= budget * 4);
            assert!("世界🦊éfin".ends_with(&tail));
        }
    }
}

#[test]
fn completion_report_normalization_trims_and_truncates() {
    assert_eq!(
        normalize_completion_report(Some("  done  ".to_string())),
        Some("done".to_string())
    );
    assert_eq!(normalize_completion_report(Some("   ".to_string())), None);
    let long = "x".repeat(MAX_SWARM_COMPLETION_REPORT_CHARS + 100);
    let normalized = normalize_completion_report(Some(long)).unwrap();
    assert_eq!(
        normalized.chars().count(),
        MAX_SWARM_COMPLETION_REPORT_CHARS
    );
    assert!(normalized.starts_with("[Earlier response text truncated by jcode.]"));
    let long = format!(
        "{}世界🦊 final result",
        "x".repeat(MAX_SWARM_COMPLETION_REPORT_CHARS)
    );
    let normalized = normalize_completion_report(Some(long)).unwrap();
    assert!(normalized.ends_with("世界🦊 final result"));
    assert_eq!(
        normalized.chars().count(),
        MAX_SWARM_COMPLETION_REPORT_CHARS
    );
}

#[test]
fn completion_handoff_puts_lane_state_before_final_response() {
    let message = completion_notification_with_lane_plan(
        "jaguar",
        "ready",
        Some("Implemented checks. Live acceptance unverified."),
        Some(
            "Phase 1 · security: 1/2 completed\n- [completed] Offline checks\n- [pending] Live acceptance",
        ),
    );
    assert!(message.find("Lane plan:").unwrap() < message.find("Final response:").unwrap());
    assert!(message.contains("[pending] Live acceptance"));
    assert!(!message.contains("Recent output"));
    assert!(!message.contains("Use assign_task"));
    let empty = completion_notification_message("owl", "failed", None);
    assert!(!empty.contains("Lane plan:"));
    assert!(empty.contains("No report captured."));
    assert!(!message.contains("[completed] Offline checks"));

    let no_report = completion_notification_with_lane_plan(
        "tulip",
        "ready",
        None,
        Some(
            "Phase 1 · controlled-compare: 1/1 completed\n- [completed] Implement sealed-image controlled comparison",
        ),
    );
    assert!(no_report.contains("Implement sealed-image controlled comparison"));
    assert!(no_report.contains("No report captured."));
    assert!(!no_report.contains("No lane plan available."));
    let redundant = completion_notification_with_lane_plan(
        "tulip",
        "ready",
        Some("Implemented and tested."),
        Some(
            "Phase 1 · controlled-compare: 1/1 completed\n- [completed] Implement sealed-image controlled comparison",
        ),
    );
    assert!(!redundant.contains("Implement sealed-image controlled comparison"));
    assert!(redundant.contains("controlled-compare: 1/1 completed"));
    assert!(redundant.contains("Implemented and tested."));
    assert!(redundant.len() < no_report.len());
}

#[test]
fn channel_index_keeps_bidirectional_maps_in_sync() {
    let mut index = ChannelIndex::default();
    index.subscribe("worker-1", "swarm-a", "build");
    index.subscribe("worker-1", "swarm-a", "tests");
    index.subscribe("worker-2", "swarm-a", "build");

    assert_eq!(
        index.members("swarm-a", "build"),
        vec!["worker-1", "worker-2"]
    );
    assert_eq!(
        index.channels_for_session("worker-1", "swarm-a"),
        vec!["build", "tests"]
    );

    index.unsubscribe("worker-1", "swarm-a", "build");
    assert_eq!(index.members("swarm-a", "build"), vec!["worker-2"]);

    index.remove_session("worker-1");
    assert!(index.channels_for_session("worker-1", "swarm-a").is_empty());
    assert_eq!(index.members("swarm-a", "tests"), Vec::<String>::new());
}

#[test]
fn task_label_takes_first_line_strips_prefixes_and_collapses_whitespace() {
    assert_eq!(
        derive_swarm_task_label("Fix the   parser\n\nMore detail here"),
        Some("Fix the parser".to_string())
    );
    assert_eq!(
        derive_swarm_task_label("\n\n  ## Investigate flaky test:  \nbody"),
        Some("Investigate flaky test".to_string())
    );
    assert_eq!(
        derive_swarm_task_label("- review PR #42"),
        Some("review PR #42".to_string())
    );
}

#[test]
fn task_label_truncates_long_prompts_with_ellipsis() {
    let long = "implement the entire authentication subsystem including oauth flows";
    let label = derive_swarm_task_label(long).unwrap();
    assert!(label.chars().count() <= MAX_SWARM_TASK_LABEL_CHARS);
    assert!(label.ends_with('…'), "got: {label}");
}

#[test]
fn task_label_rejects_empty_or_marker_only_text() {
    assert_eq!(derive_swarm_task_label(""), None);
    assert_eq!(derive_swarm_task_label("   \n\t\n"), None);
    assert_eq!(derive_swarm_task_label("###"), None);
}
