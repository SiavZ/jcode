// Purpose: Check reminder detection, short summaries, message token budgets and named completion and spike prompts.
// Invariants: Keep legacy synthetic turns hidden, leave genuine prompts alone and challenge only recorded extreme jumps.
// Outbound module/file tree:
// crates/jcode-todo-policy/src/messages/tests.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-task-types/src/lib.rs
// ├── crates/jcode-todo-policy/src/messages.rs
// ├── crates/jcode-todo-policy/src/quality.rs
// ├── crates/jcode-todo-policy/src/tests.rs
// └── external: serde_json [test]
use super::*;
use crate::{ConfidenceState, tests::todo};

#[test]
fn built_auto_poke_messages_are_detected() {
    assert!(is_auto_poke_message(&build_auto_poke_message(1)));
    assert!(is_auto_poke_message(&build_auto_poke_message(3)));
    assert!(is_auto_poke_message(
        TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE
    ));
    assert!(is_auto_poke_message(
        LEGACY_TODO_ALIGNMENT_CONTINUATION_MESSAGE
    ));
    assert!(is_auto_poke_message(
        TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE
    ));
    assert!(is_auto_poke_message(TODO_OWNERSHIP_CONTINUATION_MESSAGE));
    assert!(is_auto_poke_message(TODO_COMPLETION_CONTINUATION_MESSAGE));
    assert!(is_auto_poke_message(
        TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE
    ));
    assert!(is_auto_poke_message(
        TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE
    ));
    assert_eq!(
        auto_poke_display_summary(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE),
        Some("✅ Preparing the final response...")
    );
    assert!(is_auto_poke_message(LEGACY_TODO_CONFIDENCE_SUMMARY_PREFIX));
    assert!(is_auto_poke_message(LABELED_TODO_GATE_DIGEST_PREFIX));
}

#[test]
fn quality_continuations_are_actionable_without_private_calibration() {
    for (message, category) in [
        (
            TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE,
            "feedback loop isn't good enough",
        ),
        (
            TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE,
            "understand the user's intent better",
        ),
        (TODO_OWNERSHIP_CONTINUATION_MESSAGE, "continue the work"),
        (TODO_COMPLETION_CONTINUATION_MESSAGE, "more validation"),
        (
            TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE,
            "confidence jump",
        ),
    ] {
        let lower = message.to_ascii_lowercase();
        assert!(lower.contains(category));
        assert!(!message.chars().any(|ch| ch.is_ascii_digit()));
        for disclosure in ["threshold", "percent", "quality gate"] {
            assert!(
                !lower.contains(disclosure),
                "category-only continuation disclosed {disclosure}: {message}"
            );
        }
        if category != "alignment score" {
            assert!(
                !lower.contains("score"),
                "category-only continuation disclosed score: {message}"
            );
        }
    }

    assert!(TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE.contains("Think about"));
    assert!(TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE.contains("Try to avoid asking"));
    for message in [
        TODO_OWNERSHIP_CONTINUATION_MESSAGE,
        TODO_COMPLETION_CONTINUATION_MESSAGE,
    ] {
        let lower = message.to_ascii_lowercase();
        for evaluator_term in ["gate", "flagged", "failed", "threshold", "confidence"] {
            assert!(
                !lower.contains(evaluator_term),
                "disclosed {evaluator_term}: {message}"
            );
        }
    }
    let spike = TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE.to_ascii_lowercase();
    for evaluator_term in ["gate", "flagged", "failed", "threshold", "score"] {
        assert!(
            !spike.contains(evaluator_term),
            "disclosed {evaluator_term}"
        );
    }
}

#[test]
fn static_quality_gate_messages_stay_within_token_budget() {
    for (name, message) in [
        ("long session review", TODO_LONG_SESSION_REVIEW_MESSAGE),
        (
            "intent understanding",
            TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE,
        ),
        (
            "closed feedback loop",
            TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE,
        ),
        ("ownership", TODO_OWNERSHIP_CONTINUATION_MESSAGE),
        ("completion", TODO_COMPLETION_CONTINUATION_MESSAGE),
        (
            "confidence jump",
            TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE,
        ),
        ("final response", TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE),
        ("turn digest", TODO_GATE_DIGEST_PREFIX),
    ] {
        assert!(
            message.starts_with("[auto] "),
            "{name} quality gate does not use the compact automation prefix: {message}"
        );
        let tokens = jcode_core::util::estimate_tokens(message);
        assert!(
            tokens <= TODO_QUALITY_GATE_MAX_APPROX_TOKENS,
            "{name} quality-gate message is about {tokens} tokens; budget is {TODO_QUALITY_GATE_MAX_APPROX_TOKENS}: {message}"
        );
    }
}

#[test]
fn working_quality_gates_remind_the_model_to_update_todos() {
    for (name, message) in [
        ("long session review", TODO_LONG_SESSION_REVIEW_MESSAGE),
        (
            "intent understanding",
            TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE,
        ),
        (
            "closed feedback loop",
            TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE,
        ),
        ("ownership", TODO_OWNERSHIP_CONTINUATION_MESSAGE),
        ("completion", TODO_COMPLETION_CONTINUATION_MESSAGE),
        (
            "confidence jump",
            TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE,
        ),
    ] {
        assert!(
            message.to_ascii_lowercase().contains("todo"),
            "{name} quality gate does not remind the model to update the todo: {message}"
        );
    }
}

/// The model must be told which items it should recheck, otherwise the
/// nudge is a guess-the-weak-spot puzzle. Scores stay private.
#[test]
fn completion_continuation_names_the_failing_todos() {
    let mut missing = todo("write the parser", "completed", None);
    missing.completion_confidence = None;
    let mut weak = todo("wire up the CLI flag", "completed", None);
    weak.completion_confidence = Some(ConfidenceState::Plausible);
    let mut strong = todo("rename the module", "completed", None);
    strong.completion_confidence = Some(ConfidenceState::Validated);
    let open = todo("ship it", "in_progress", None);

    let message =
        build_todo_completion_continuation_message(&[missing, weak, strong.clone(), open]);
    assert!(message.starts_with(TODO_COMPLETION_CONTINUATION_MESSAGE));
    assert!(message.contains("\"write the parser\""));
    assert!(message.contains("\"wire up the CLI flag\""));
    // Passing and unfinished todos are not what the gate is asking about.
    assert!(!message.contains("\"rename the module\""));
    assert!(!message.contains("\"ship it\""));
    for disclosure in ["70", "99", "threshold"] {
        assert!(!message.contains(disclosure), "disclosed {disclosure}");
    }

    // Only the weighted average failed: no individual item is nameable, so
    // the fallback still tells the model what to do.
    let average_only = build_todo_completion_continuation_message(&[strong]);
    assert!(average_only.starts_with(TODO_COMPLETION_CONTINUATION_MESSAGE));
    assert!(average_only.contains("Validate further:"));
    assert!(average_only.contains("rename the module"));
}

#[test]
fn spike_continuation_names_the_spiked_todos() {
    let mut spiked = todo("port the tests", "completed", None);
    spiked.completion_confidence = Some(ConfidenceState::Verified);
    spiked.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];
    let mut steady = todo("update docs", "completed", None);
    steady.completion_confidence = Some(ConfidenceState::Validated);
    steady.confidence_history = vec![ConfidenceState::Plausible, ConfidenceState::Validated];

    let message = build_todo_confidence_spike_continuation_message(&[spiked, steady]);
    assert!(message.starts_with(TODO_CONFIDENCE_SPIKE_CONTINUATION_MESSAGE));
    assert!(message.contains("\"port the tests\""));
    assert!(!message.contains("\"update docs\""));
}

/// A 40-item plan must not turn one gate nudge into a wall of text.
#[test]
fn completion_continuation_caps_named_todos() {
    let todos: Vec<TodoItem> = (0..40)
        .map(|index| {
            let mut item = todo(&format!("task {index}"), "completed", None);
            item.completion_confidence = None;
            item
        })
        .collect();
    let message = build_todo_completion_continuation_message(&todos);
    assert!(message.contains("\"task 0\""));
    assert!(!message.contains("\"task 30\""));
    assert!(message.contains(&format!("(and {} more)", 40 - GATE_NAMED_TODO_LIMIT)));
}

#[test]
fn detailed_gate_continuations_are_not_mistaken_for_user_messages() {
    let mut item = todo("do the thing", "completed", None);
    item.completion_confidence = Some(ConfidenceState::Speculative);
    item.confidence_history = vec![ConfidenceState::Speculative];
    let todos = [item];
    assert!(is_auto_poke_message(
        &build_todo_completion_continuation_message(&todos)
    ));
    assert!(is_auto_poke_message(
        &build_todo_confidence_spike_continuation_message(&todos)
    ));
}

/// The transcript must not replay model-facing gate instructions at the
/// user; they get a short "we are checking" line instead.
#[test]
fn gate_continuations_have_short_user_facing_summaries() {
    let mut item = todo("do the thing", "completed", None);
    item.completion_confidence = Some(ConfidenceState::Speculative);
    item.confidence_history = vec![ConfidenceState::Speculative];
    let todos = [item];

    for message in [
        build_todo_completion_continuation_message(&todos),
        build_todo_confidence_spike_continuation_message(&todos),
        TODO_OWNERSHIP_CONTINUATION_MESSAGE.to_string(),
        TODO_INTENT_UNDERSTANDING_CONTINUATION_MESSAGE.to_string(),
        TODO_CLOSED_FEEDBACK_LOOP_CONTINUATION_MESSAGE.to_string(),
    ] {
        let summary = auto_poke_display_summary(&message).expect("summary");
        assert!(summary.chars().count() < 70, "too long: {summary}");
        assert!(!summary.contains("do the thing"));
        assert!(!summary.contains("completion_confidence"));
    }

    // The incomplete-todos poke is already short and its count is useful.
    assert!(auto_poke_display_summary(&build_auto_poke_message(3)).is_none());
    // Real user prompts are never rewritten.
    assert!(auto_poke_display_summary("fix the login bug").is_none());
}

#[test]
fn confidence_spike_classifier_distinguishes_bulk_stamp_from_stepped_rise() {
    let mut bulk = todo("bulk", "completed", None);
    bulk.confidence = Some(ConfidenceState::Speculative);
    bulk.completion_confidence = Some(ConfidenceState::Verified);
    bulk.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];

    let mut stepped = todo("stepped", "completed", None);
    stepped.confidence = Some(ConfidenceState::Verified);
    stepped.completion_confidence = Some(ConfidenceState::Verified);
    stepped.confidence_history = vec![
        ConfidenceState::Plausible,
        ConfidenceState::Validated,
        ConfidenceState::Verified,
    ];

    let todos = [bulk, stepped];
    let spiked = spike_completed_todos(&todos);
    assert_eq!(spiked.len(), 1);
    assert_eq!(spiked[0].content, "bulk");
}

#[test]
fn confidence_spike_classifier_requires_extreme_recorded_jump() {
    let mut boundary = todo("boundary", "completed", None);
    boundary.confidence = Some(ConfidenceState::Speculative);
    boundary.completion_confidence = Some(ConfidenceState::Verified);
    boundary.confidence_history = vec![ConfidenceState::Speculative, ConfidenceState::Verified];

    let mut legacy = todo("legacy", "completed", None);
    legacy.confidence = Some(ConfidenceState::Speculative);
    legacy.completion_confidence = Some(ConfidenceState::Verified);

    let todos = [boundary, legacy];
    let spiked = spike_completed_todos(&todos);
    assert_eq!(
        spiked
            .iter()
            .map(|todo| todo.content.as_str())
            .collect::<Vec<_>>(),
        vec!["boundary"]
    );
}

#[test]
fn confidence_spikes_ignore_normal_validation_gains_and_stale_history() {
    use ConfidenceState::*;
    for (history, completion) in [
        (vec![Plausible, Verified], Some(Verified)),
        (vec![Speculative, Validated], Some(Validated)),
        (vec![Speculative, Validated, Verified], Some(Verified)),
        (vec![Verified], Some(Verified)),
        (vec![], Some(Verified)),
        (vec![Speculative, Verified], Some(Validated)),
        (vec![Speculative, Verified], None),
        (vec![Verified, Speculative], Some(Speculative)),
    ] {
        let mut item = todo("validated normally", "completed", None);
        item.confidence = Some(Speculative);
        item.completion_confidence = completion;
        item.confidence_history = history;
        assert!(spike_completed_todos(&[item]).is_empty());
    }
    for status in ["pending", "in_progress", "cancelled"] {
        let mut item = todo("not completed", status, None);
        item.completion_confidence = Some(Verified);
        item.confidence_history = vec![Speculative, Verified];
        assert!(spike_completed_todos(&[item]).is_empty());
    }
}

#[test]
fn real_user_prompts_are_not_detected_as_pokes() {
    assert!(!is_auto_poke_message("fix the login bug"));
    assert!(!is_auto_poke_message(
        "You have 2 incomplete todos. Keep working on them.\n\nalso please fix the tests"
    ));
    assert!(!is_auto_poke_message(""));
}

#[test]
fn final_handoff_preserves_limitations_and_legacy_transcript_classification() {
    assert!(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.contains("Clean up only your task's"));
    assert!(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.contains("KEEP-marked evidence"));
    assert!(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.contains("user data and other agents' work"));
    assert!(TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.contains("limitations or blockers"));
    assert!(!TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE.contains("checks passed"));
    for message in [
        TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE,
        PRE_CLEANUP_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE,
        PRE_NARROWED_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE,
        PRE_COMPACT_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE,
        PRE_BUDGET_TODO_FINAL_RESPONSE_CONTINUATION_MESSAGE,
    ] {
        assert!(is_auto_poke_message(message));
        assert_eq!(
            auto_poke_display_summary(message),
            Some("✅ Preparing the final response...")
        );
    }
}

#[test]
fn incomplete_poke_is_tagged_as_system_reminder() {
    let todo: TodoItem = serde_json::from_value(serde_json::json!({
        "content": "Ship it", "status": "pending", "priority": "high", "id": "1"
    }))
    .unwrap();
    for message in [
        build_auto_poke_message(2),
        build_actionable_poke_message(&[todo]),
    ] {
        assert!(message.starts_with("<system-reminder>\n"));
        assert!(message.ends_with("\n</system-reminder>"));
        assert!(message.contains(AUTO_POKE_AUTOMATED_NOTE));
        assert!(is_auto_poke_message(&message));
        assert!(unwrap_auto_poke_reminder(&message).starts_with("You have "));
    }
    // Legacy untagged transcripts still classify.
    assert!(is_auto_poke_message(
        "You have 1 incomplete todo. Keep working on them."
    ));
}
