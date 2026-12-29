// Purpose: Check what a failover does with work the spent account already did.
// Invariants: A tool that may have run is never replayed and partial text is rolled back before the replay.
use super::*;

/// The CLI already ran a tool (a `git commit`) when its next API call hit
/// the weekly limit. Nothing of that stream was saved, so a retry on
/// another account would replay the prompt and run the tool again.
#[test]
fn auth_never_again_claude_code_limit_after_a_tool_ran_is_not_replayed() {
    let (result, calls, pin, ..) = claude_code_spent_account_turn(
        ["cc-spent-c", "cc-ready-c"],
        Default::default(),
        BeforeLimit::Tool,
    );
    let error = crate::util::format_error_chain(&result.expect_err("no failover"));
    assert!(
        error.contains("Claude Code (cc-spent-c) weekly limit reached"),
        "{error}"
    );
    assert_eq!(calls, vec!["cc-spent-c"], "the prompt is not replayed");
    assert_eq!(pin.as_deref(), Some("cc-spent-c"));
}

/// The same when nothing proves the tool finished: one that still ran at the
/// limit, or one that an agent with its own loop never reported.
#[test]
fn auth_never_again_claude_code_limit_after_unfinished_or_unreported_work_is_not_replayed() {
    for before_limit in [BeforeLimit::RunningTool, BeforeLimit::UnreportedTool] {
        let (result, calls, ..) = claude_code_spent_account_turn(
            ["cc-spent-e", "cc-ready-e"],
            Default::default(),
            before_limit,
        );
        assert!(result.is_err());
        assert_eq!(
            calls,
            vec!["cc-spent-e"],
            "the prompt is not replayed: {result:?}"
        );
    }
}

/// The spent account streamed part of an answer before the limit. The
/// new account replays the turn from the top, so clients are told to
/// drop the partial text first, and history keeps only the new answer.
#[test]
fn auth_never_again_claude_code_partial_reply_is_rolled_back_on_failover() {
    let (result, calls, _, events, history, _) = claude_code_spent_account_turn(
        ["cc-spent-d", "cc-ready-d"],
        Default::default(),
        BeforeLimit::Text,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, vec!["cc-spent-d", "cc-ready-d"]);

    // What a client shows: deltas append, a rollback clears.
    let mut shown = String::new();
    let mut order = Vec::new();
    for event in &events {
        match event {
            ServerEvent::TextDelta { text } => {
                shown.push_str(text);
                order.push(text.clone());
            }
            ServerEvent::RetryRollback { .. } => {
                shown.clear();
                order.push("<rollback>".into());
            }
            _ => {}
        }
    }
    assert_eq!(
        order,
        vec!["partial answer, ", "<rollback>", "answered on cc-ready-d"],
        "the rollback comes between the partial text and the replay"
    );
    assert_eq!(shown, "answered on cc-ready-d");

    let texts: Vec<String> = history
        .iter()
        .filter(|message| message.role == crate::message::Role::Assistant)
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            crate::message::ContentBlock::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        vec!["answered on cc-ready-d"],
        "the partial text is never saved"
    );
}

/// Only a spent account is left. A follow-up that did nothing because its
/// account was overloaded waits there, although another account is ready.
#[test]
fn an_overloaded_follow_up_moves_to_no_other_account() {
    let (result, calls, pin, _, _, assigned) = claude_code_spent_account_turn(
        ["cc-spent-o", "cc-ready-o"],
        Default::default(),
        BeforeLimit::OverloadedFollowUp,
    );
    let error = result.expect_err("no failover");
    let decision = crate::server::usage_limit_resume::decide(&error, 0);
    assert!(
        matches!(
            decision,
            crate::server::usage_limit_resume::UsageLimitDecision::Resume(_)
        ),
        "it waits: {error:#}"
    );
    assert_eq!(calls, ["cc-spent-o"]);
    assert_eq!(pin.as_deref(), Some("cc-spent-o"));
    assert_eq!(assigned.and_then(|assigned| assigned.home), None);
}
