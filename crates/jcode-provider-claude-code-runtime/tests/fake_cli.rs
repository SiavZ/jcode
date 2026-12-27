// Purpose: Verify live discovery, turn adoption, wake routing and cancellation through ClaudeCodeProvider.
// Invariants: Keep the original test paths and assert observed child inputs as well as stream output.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/crash.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/failed_restart.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/file_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/follow_up.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/init_timeout.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/late_host.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/own_settings.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/profile_sources.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/replay.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/rewind.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/steer.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/text_exit.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/history_continuity/mod.rs
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
//! End-to-end tests of the Claude Code runtime against a fake `claude`
//! (`tests/fake_claude.py`) that speaks the Agent SDK stream-json protocol.
// The env lock serialises tests that set process-wide variables across awaits.
#![allow(clippy::await_holding_lock)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use jcode_provider_claude_code_runtime::ClaudeCodeProvider;
use jcode_provider_claude_code_runtime::prompt::JCODE_APPEND_SYSTEM_PROMPT;
use jcode_provider_claude_code_runtime::settings::{ClaudeCodeInstance, ClaudeCodeSettings};
use jcode_provider_core::{AccountPin, AccountProviderKind, NativeToolResult, Provider};
use serde_json::{Value, json};

#[path = "cases/account_refresh.rs"]
mod account_refresh;
#[path = "cases/agent_hook.rs"]
mod agent_hook;
#[path = "cases/crash.rs"]
mod crash;
#[path = "cases/failed_restart.rs"]
mod failed_restart;
#[path = "cases/file_routing.rs"]
mod file_routing;
#[path = "cases/harness.rs"]
mod harness;
mod history_continuity;
#[cfg(unix)]
#[path = "cases/init_timeout.rs"]
mod init_timeout;
#[path = "cases/late_host.rs"]
mod late_host;
#[path = "cases/own_settings.rs"]
mod own_settings;
#[path = "cases/profile_sources.rs"]
mod profile_sources;
#[path = "cases/replay.rs"]
mod replay;
#[path = "cases/rewind.rs"]
mod rewind;
#[path = "cases/text_exit.rs"]
mod text_exit;
#[path = "cases/unfinished.rs"]
mod unfinished;
#[path = "cases/usage_lifecycle.rs"]
mod usage_lifecycle;
use harness::*;

#[path = "cases/catalog.rs"]
mod catalog;
#[path = "cases/follow_up.rs"]
mod follow_up;
#[path = "cases/steer.rs"]
mod steer;

#[tokio::test]
async fn model_catalog_prefetch_and_forced_refresh_preserve_live_turns_and_last_good_models() {
    let fake = Fake::new();
    let provider = fake.provider();
    let first_model = "claude-future-catalog-2099-alpha";
    let second_model = "claude-future-catalog-2099-beta";
    catalog::refresh_live_catalog(&fake, &provider, first_model, second_model).await;
    std::fs::write(fake.root.join("initialize.json"), "{").unwrap();
    assert!(provider.refresh_model_catalog().await.is_err());
    assert_eq!(provider.available_models_display(), vec![second_model]);
    assert_eq!(follow_up::sent_prompts(&fake).len(), 2);
    provider.shutdown().await;
}

/// Each daemon session builds its own provider; a new one must start on the
/// catalog an earlier one discovered instead of the fallback list.
#[tokio::test]
async fn a_new_provider_starts_on_the_catalog_another_one_discovered() {
    let fake = Fake::new();
    let model = "claude-future-shared-2099";
    fake.catalog(model);
    fake.provider().prefetch_models().await.unwrap();
    assert_eq!(fake.launches().len(), 1);

    let next = fake.provider();
    assert_eq!(next.available_models_display(), vec![model]);
    next.prefetch_models().await.unwrap();
    assert_eq!(
        fake.launches().len(),
        1,
        "a fresh shared catalog skips the probe"
    );
    assert_eq!(
        next.probe_identity(&next.active_instance())
            .await
            .unwrap()
            .models,
        vec![model]
    );
    assert_eq!(fake.launches().len(), 1, "the identity probe is shared too");
}

#[tokio::test]
async fn model_catalog_is_scoped_to_instance_environment_even_with_the_same_home() {
    let fake = Fake::new();
    let personal = catalog::scoped_routes(&fake, ["work", "personal"]).await;
    assert_eq!(personal, vec!["claude-after-failure-2102"]);
}

#[tokio::test]
async fn text_turn_streams_once_and_reuses_the_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    follow_up::run_two_prompts(&provider).await;
    assert_eq!(fake.launches().len(), 1);

    // The CLI's model list replaces the fallback catalog.
    assert_eq!(
        provider.available_models_display(),
        vec!["claude-opus-5-5".to_string(), "claude-sonnet-5".to_string()]
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn background_task_rows_follow_claude_code_between_turns() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_session("session-fake-bg");
    follow_up::assert_task_lifecycle(&provider, "session-fake-bg").await;
}

#[tokio::test]
async fn queued_turn_shows_claude_codes_own_follow_up_turn() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("queued")], None).await;
    // The follow-up turn ahead of ours is shown and its tool request served,
    // but its result does not end ours.
    assert_eq!(text(&events), "follow-up\n\nfollow-up tool allow\n\nanswer");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// A limit rejection of Claude Code's own turn, queued ahead of ours, does
/// not end ours.
#[tokio::test]
async fn rejected_follow_up_does_not_end_the_queued_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("queuedlimit")], None).await;
    assert!(text(&events).ends_with("answer"), "{events:?}");
    // The server ends a request at any error.
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// Claude Code acknowledges each prompt before its output. Once it has, a
/// limit rejection that lands before ours is acknowledged is its own turn's.
#[tokio::test]
async fn rejection_before_the_prompt_is_acknowledged_is_not_ours() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("acked")], None).await;
    let messages = [
        Message::user("acked"),
        Message::assistant_text("answer"),
        Message::user("preack"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "answer", "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// A prompt cancelled while queued waits for its own cancellation, not the
/// unnamed result of the CLI's turn ahead of it, so nothing leaks onward.
#[tokio::test]
async fn cancelling_a_queued_prompt_waits_for_its_own_end() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = follow_up::cancel_queued_prompt(&provider).await;
    assert_eq!(text(&events), "Hello from fake claude", "{events:?}");
    assert_eq!(fake.launches().len(), 1, "the child is kept");
    provider.shutdown().await;
}

/// A subagent's jcode tool call still open at the turn's end gets an answer,
/// or Claude Code would wait on it forever.
#[tokio::test]
async fn open_jcode_tool_call_is_answered_when_the_turn_ends() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("lateresult")], None).await;
    assert_eq!(text(&events), "ended");
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, StreamEvent::NativeToolCall { .. }))
            .count(),
        1,
        "a second control request for the same pending tool must not execute"
    );
    let reply = follow_up::pending_tool_reply(&fake).await;
    assert!(fake.inputs().iter().any(|row| {
        let response = &row["message"]["response"];
        response["error"] == "Empty or duplicate MCP tool call ID"
            && response["request_id"] != reply["message"]["response"]["request_id"]
    }));
    let result = &reply["message"]["response"]["response"]["mcp_response"]["result"];
    assert_eq!(result["isError"], true, "{result}");
    provider.shutdown().await;
}

/// A wake whose turn a prompt already showed ends cleanly and sends nothing.
#[tokio::test]
async fn stale_wake_ends_with_message_end_and_sends_nothing() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-stale", "selfdone").await;
    assert!(!provider.is_stale_wake(&wake), "its output is still held");
    follow_up::drain_stale_wake(&provider, &wake).await;
    let prompts = follow_up::sent_prompts(&fake).len();
    assert_eq!(prompts, 2, "the stale wake is not sent to Claude Code");
    provider.shutdown().await;
}

/// A wake from a child that died with its follow-up unshown is still known to
/// the replacement. The resumed session holds the notification but answers
/// nothing by itself, so it is asked to continue (never sent the wake).
#[tokio::test]
async fn wake_from_an_exited_child_continues_the_resumed_session() {
    follow_up::wake_from_an_exited_child(false).await;
}

/// When the session cannot be resumed the new one lacks the follow-up: it is
/// seeded from jcode's history and asked to check the state and continue.
#[tokio::test]
async fn wake_from_an_exited_child_is_not_sent_to_a_new_session() {
    follow_up::wake_from_an_exited_child(true).await;
}

/// A lost wake beside a real prompt does not stop the prompt, but says so.
#[tokio::test]
async fn lost_wake_beside_a_prompt_is_reported() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-exit-mixed", "selfexit").await;
    let events = follow_up::lost_beside_prompt(&provider, &wake).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(
        events.iter().any(|event| matches!(event,
            StreamEvent::StatusDetail { detail } if detail.contains("restarted"))),
        "{events:?}"
    );
    provider.shutdown().await;
}

/// A child stopped with its follow-up still held loses that follow-up; the
/// next child must not take the wake as its own, and is asked to continue.
#[tokio::test]
async fn wake_from_a_stopped_child_continues_the_resumed_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-stopped", "selfdone").await;
    provider.shutdown().await;
    let events = follow_up::adopt_wake(&provider, &wake, "selfdone").await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(text(&events).contains("unknown command A"), "{events:?}");
    assert_eq!(fake.launches().len(), 2, "resumed once");
    provider.shutdown().await;
}

/// A launch option changes while Claude Code runs its own follow-up. The
/// adopting turn keeps the child that holds it; the next turn restarts.
#[tokio::test]
async fn follow_up_keeps_its_child_when_the_launch_shape_changed() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-shape", "selfturn").await;
    let events = follow_up::change_effort(&provider, &wake, &fake).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(
        fake.launches().len(),
        2,
        "the changed effort applies next turn"
    );
    provider.shutdown().await;
}

/// A wake drained beside a real follow-up is stripped from the prompt; the
/// prompt's turn shows the held output.
#[tokio::test]
async fn wake_beside_a_prompt_is_not_sent() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-mixed", "selfdone").await;
    let prompts = follow_up::mixed_prompts(&provider, &wake, &fake).await;
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts[1].contains("text") && !prompts[1].contains("(wake "),
        "{prompts:?}"
    );
    assert!(provider.is_stale_wake(&wake));
    provider.shutdown().await;
}

/// A child that dies in the adopted follow-up after it used a tool reports a
/// failure, not a quiet end: the partial reply is no finished turn, and the
/// tool may have acted, also when it was still open or being written.
#[tokio::test]
async fn exit_after_adopted_output_is_an_error() {
    for command in ["selfexit tool", "selfexit open", "selfexit writing"] {
        let fake = Fake::new();
        let provider = fake.provider();
        let session = format!("session-fake-adoptexit-{command}");
        let wake = wake_after(&provider, &session, command).await;
        let events = follow_up::adopt_wake(&provider, &wake, command).await;
        assert!(text(&events).contains("continued"), "{events:?}");
        assert!(!errors(&events).is_empty(), "{events:?}");
        let prompts = follow_up::sent_prompts(&fake).len();
        assert_eq!(prompts, 1, "the wake is not sent as a prompt");
        assert_eq!(fake.launches().len(), 1, "{command}");
        provider.shutdown().await;
    }
}

/// A usage limit Claude Code hits in its own follow-up reaches the adopting
/// turn with its reset time.
#[tokio::test]
async fn adopted_follow_up_keeps_its_usage_limit() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-selflimit", "selflimit").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let events = follow_up::adopt_wake(&provider, &wake, "selflimit").await;
    let errors = errors(&events);
    assert!(
        errors.iter().any(|(_, retry)| retry.is_some()),
        "{events:?}"
    );
    provider.shutdown().await;
}

/// A wake after turns the child never saw (another provider ran them) does
/// not adopt: that would skip them. The next prompt carries them.
#[tokio::test]
async fn wake_after_an_unseen_exchange_keeps_it_for_the_next_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-unseen", "selfdone").await;
    let prompts = follow_up::unseen_exchange(&provider, &wake, &fake).await;
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[1].contains("answered elsewhere"), "{prompts:?}");
    provider.shutdown().await;
}

/// The CLI's own follow-up was shown before the child died, so the prompt is
/// not retried: the retry's checkpoint would lack that output. The prompt,
/// still queued, never started, so the next request carries it.
#[tokio::test]
async fn exit_after_shown_follow_up_is_not_retried() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let events = follow_up::queued_exit(&provider, &fake).await;
    assert!(text(&events).contains("queuedexit"), "{events:?}");
    provider.shutdown().await;
}

/// An unseen exchange with no text (an image, a tool result) also keeps a
/// wake from adopting past it.
#[tokio::test]
async fn wake_after_an_unseen_textless_exchange_does_not_adopt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-textless", "selfdone").await;
    let events = follow_up::unseen_attachment(&provider, &wake).await;
    assert!(ended(&events), "{events:?}");
    assert!(text(&events).is_empty(), "not adopted: {events:?}");
    provider.shutdown().await;
}

/// The real CLI names the prompt on its results and not on its own turns'.
/// Once it has, a result naming nothing does not end a prompt's turn, even
/// when that turn's start was not seen while detached.
#[tokio::test]
async fn unnamed_result_does_not_end_a_prompt_once_the_cli_names_prompts() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let messages = [
        Message::user("text"),
        Message::assistant_text("Hello from fake claude"),
        Message::user("racefollow"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).ends_with("answer"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn self_started_turn_wakes_the_session_and_is_adopted_without_a_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = follow_up::adopt(&provider, "session-fake-self", "selfturn", |events| {
        assert_eq!(text(events), "started")
    })
    .await;
    let shown = text(&events);
    assert!(shown.starts_with("continued"), "{shown}");
    assert!(
        shown.ends_with("tool allow"),
        "held tool request served: {shown}"
    );
    assert!(errors(&events).is_empty(), "{events:?}");
    let prompts = follow_up::sent_prompts(&fake).len();
    assert_eq!(prompts, 1, "the wake is not sent to Claude Code");
    provider.shutdown().await;
}

/// A client that answered approvals unbinds once its prompt ends. Claude
/// Code's own follow-up then runs with no approver; the child launched to ask
/// about every tool still serves it, so the follow-up is shown, not lost.
#[tokio::test]
async fn follow_up_after_the_approving_client_unbinds_is_shown() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (events, shown) = follow_up::unbind_approver(&provider).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(shown.starts_with("continued"), "{events:?}");
    // The configured bypass decides, not the unbound client's denial.
    assert!(shown.ends_with("tool allow"), "{shown}");
    assert_eq!(fake.launches().len(), 1, "the child is not restarted");
    provider.shutdown().await;
}

/// The live shape of a background subagent (probe, 2026-12-02): after our
/// turn ends, the subagent calls a jcode tool over SDK MCP, then Claude Code
/// runs a follow-up turn of its own with no command_lifecycle. The subagent's
/// work alone must not wake jcode: that would hold the session busy for as
/// long as it runs. Its idle call is refused; the follow-up is adopted.
#[tokio::test]
async fn background_subagent_follow_up_is_adopted_and_its_idle_call_refused() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = follow_up::adopt(&provider, "session-fake-bgagent", "bgagent", |events| {
        assert_eq!(text(events), "launched")
    })
    .await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(text(&events), " subagent said denied");
    assert!(ended(&events), "{events:?}");
    let prompts = follow_up::sent_prompts(&fake).len();
    assert_eq!(prompts, 1, "the wake is not sent to Claude Code");
    provider.shutdown().await;
}

// A resumed reload continuation hit the weekly limit, and jcode's interrupt
// left "[Request interrupted by user]" in Claude Code's transcript. The CLI
// ends a rejected turn itself, so jcode must not interrupt it.

#[path = "cases/native_cases_1_tests.rs"]
mod native_cases_1;

#[path = "cases/native_cases_2_tests.rs"]
mod native_cases_2;
