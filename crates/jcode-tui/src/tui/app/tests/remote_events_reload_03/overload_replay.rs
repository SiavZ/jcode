// Purpose: Check resends and continuation after visible output, tool work or hidden reasoning.
// Invariants: Continue completed work without replaying it and carry the independent overload budget through ticks.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/overload_replay.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// A provider overload (Openference 529 "heavy usage ... please try again in a
/// moment") must hold the turn and resend it automatically, also when the
/// user typed it (auto_retry false), instead of failing the turn at once.
#[test]
fn test_remote_provider_overload_529_holds_user_turn_and_retries() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    let overload = "OpenAI-compatible chat request failed\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: GLM-5.3\n  auth: JCODE_PROVIDER_OPENCODE_OPENFERENCE_API_KEY\n  status: 529 <unknown status code>\n  response: data: {\"error\":{\"message\":\"We're experiencing heavy usage right now, which may cause increased latency or temporary unavailability. We're working on adding more capacity \u{2014} please try again in a moment.\",\"type\":\"server_error\"}}data: [DONE]";

    let mut delays = Vec::new();
    for attempt in 1..=App::OVERLOAD_RETRY_MAX_ATTEMPTS {
        if attempt == 1 {
            app.rate_limit_pending_message = Some(PendingRemoteMessage {
                jarvis_voice: false,
                content: "fix the flaky test".to_string(),
                images: vec![],
                is_system: false,
                system_reminder: None,
                auto_retry: false,
                retry_attempts: 0,
                retry_at: None,
                overload_attempts: 0,
            });
        }
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(20 + u64::from(attempt));
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 20 + u64::from(attempt),
                message: overload.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(!app.is_processing, "attempt {attempt}");
        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .unwrap_or_else(|| panic!("attempt {attempt}: turn must be held for retry"));
        assert_eq!(pending.content, "fix the flaky test");
        assert!(pending.auto_retry, "held turn is resent automatically");
        assert_eq!(pending.overload_attempts, attempt);
        assert_eq!(pending.retry_attempts, 0, "ordinary retry count untouched");
        let reset = app.rate_limit_reset.expect("retry scheduled");
        delays.push(
            reset
                .saturating_duration_since(std::time::Instant::now())
                .as_secs(),
        );
        let last = app.display_messages().last().expect("notice");
        assert!(
            last.content.contains("provider is overloaded"),
            "{}",
            last.content
        );
        assert!(app.input.is_empty(), "prompt stays queued, not restored");
    }
    // Growing delays: 15s, 30s, 60s, 120s (allow a second of scheduling slack).
    for (got, want) in delays.iter().zip(App::OVERLOAD_RETRY_DELAYS_SECS) {
        assert!(*got + 1 >= want && *got <= want, "delays {delays:?}");
    }

    // After the budget is used up, the next overload falls through to the
    // normal failure path instead of retrying forever.
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(99);
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 99,
            message: overload.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    assert!(
        !app.display_messages()
            .last()
            .is_some_and(|m| m.content.contains("Retrying automatically in")),
        "no fifth overload retry"
    );
}

/// The exact error that stalled two auto-poked sessions: a 429 whose body
/// says the provider is temporarily unavailable, after the stream layer's own
/// retries ran out.
const OPENFERENCE_429_UNAVAILABLE: &str = "OpenAI-compatible chat request failed\n  endpoint: https://api.openference.com/v1/chat/completions\n  model: GLM-5.3\n  auth: JCODE_PROVIDER_OPENCODE_OPENFERENCE_API_KEY\n  status: 429 Too Many Requests\n  response: data: {\"error\":{\"message\":\"The model provider is temporarily unavailable. Please try again in a moment.\",\"type\":\"server_error\"}}data: [DONE]\nHint: the provider rate limited this request (per-minute or quota cap), not a network problem. jcode backs off automatically, honoring any provider-requested delay, within its retry budget; if it keeps failing, wait a minute, lower request frequency, or switch to another provider with /model.";

/// If the failed attempt already streamed part of an answer (or ran tools),
/// a full resend would redo that work and append a second answer. The server
/// saved every completed step, so the turn is continued with a hidden
/// reminder instead, and the partial reply the model never saw is dropped.
#[test]
fn test_remote_provider_overload_after_partial_output_continues_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    app.rate_limit_pending_message = Some(held_user_turn("explain the bug", false, 0));
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(41);
    app.handle_server_event(
        crate::protocol::ServerEvent::TextDelta {
            text: "The bug is caused by ".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 41,
            message: OPENFERENCE_529.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("the turn is held, not failed");
    assert!(pending.content.is_empty(), "the user message is not resent");
    assert!(pending.is_system && pending.auto_retry);
    assert_eq!(
        pending.system_reminder.as_deref(),
        Some(App::PROVIDER_ERROR_CONTINUATION)
    );
    assert_eq!(pending.overload_attempts, 1);
    assert!(
        app.rate_limit_reset.is_some(),
        "a continuation is scheduled"
    );
    assert!(
        app.streaming.streaming_text.is_empty(),
        "the partial reply the model never saw is dropped"
    );
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content.contains("Continuing from the last saved step")),
        "continuation notice"
    );
    assert!(app.input.is_empty(), "nothing restored to the input box");
}

/// Auto-poke sent a continuation, the model ran a tool, then the provider
/// went down (429 "temporarily unavailable") for longer than the stream
/// layer retries. The turn must be continued later, not failed: a failed
/// turn left auto-poke idle ("unchanged_todos") and the session stopped.
#[test]
fn test_remote_unavailable_429_after_tool_run_continues_auto_poked_turn() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    app.auto_poke_incomplete_todos = true;

    let poke = crate::todo::build_auto_poke_message(1);
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: poke,
        images: vec![],
        is_system: true,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        retry_at: None,
        overload_attempts: 0,
    });
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(77);
    app.handle_server_event(
        crate::protocol::ServerEvent::ToolStart {
            id: "call_1".to_string(),
            name: "bash".to_string(),
        },
        &mut remote,
    );
    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 77,
            message: OPENFERENCE_429_UNAVAILABLE.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );
    let pending = app
        .rate_limit_pending_message
        .as_ref()
        .expect("the poked turn is held for a continuation");
    assert!(pending.content.is_empty());
    assert_eq!(
        pending.system_reminder.as_deref(),
        Some(App::PROVIDER_ERROR_CONTINUATION)
    );
    assert!(app.auto_poke_incomplete_todos, "auto-poke stays armed");

    // When the wait ends, the tick sends the continuation and carries the
    // overload budget so it still stops after four attempts.
    app.rate_limit_reset = Some(std::time::Instant::now());
    rt.block_on(crate::tui::app::remote::handle_tick(&mut app, &mut remote));
    assert!(app.is_processing, "continuation sent");
    let resent = app
        .rate_limit_pending_message
        .as_ref()
        .expect("continuation is tracked");
    assert!(resent.content.is_empty());
    assert_eq!(
        resent.system_reminder.as_deref(),
        Some(App::PROVIDER_ERROR_CONTINUATION)
    );
    assert_eq!(resent.overload_attempts, 1);
}

/// Reasoning that is not shown (reasoning display off) puts nothing on screen,
/// so an overload after it is still safe to answer with a full resend.
#[test]
fn test_remote_provider_overload_after_hidden_reasoning_still_resends() {
    with_temp_jcode_home(|| {
        crate::config::Config::set_reasoning_display(crate::config::ReasoningDisplayMode::Off)
            .expect("pin reasoning display off for the test config");
        crate::config::invalidate_config_cache();

        let mut app = create_test_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();

        app.rate_limit_pending_message = Some(held_user_turn("explain the bug", false, 0));
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(43);
        app.handle_server_event(
            crate::protocol::ServerEvent::ReasoningDelta {
                text: "thinking about it".to_string(),
            },
            &mut remote,
        );
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 43,
                message: OPENFERENCE_529.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(
            app.rate_limit_pending_message.is_some(),
            "hidden reasoning must not block the overload resend"
        );
        assert!(app.rate_limit_reset.is_some(), "a resend must be scheduled");
    });
}

#[test]
fn test_remote_exhausted_overload_budget_pauses_without_generic_retry() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let prompt = "finish this work";
    let mut pending = held_user_turn(prompt, true, 0);
    pending.overload_attempts = App::OVERLOAD_RETRY_MAX_ATTEMPTS;
    app.rate_limit_pending_message = Some(pending);
    app.last_submitted_input = Some(prompt.to_string());
    app.auto_poke_incomplete_todos = true;
    app.is_processing = true;
    app.status = ProcessingStatus::Streaming;
    app.current_message_id = Some(44);

    app.handle_server_event(
        crate::protocol::ServerEvent::Error {
            id: 44,
            message: OPENFERENCE_529.to_string(),
            retry_after_secs: None,
            server_resumes: false,
        },
        &mut remote,
    );

    assert!(app.rate_limit_pending_message.is_none());
    assert!(app.rate_limit_reset.is_none());
    assert!(!app.auto_poke_incomplete_todos);
    assert!(!app.is_processing);
    assert_eq!(app.input, prompt);
    assert!(app.display_messages().iter().any(|message| {
        message
            .content
            .contains("Provider overload retry limit reached")
    }));
}

/// The overload budget is its own counter: earlier ordinary retries on the
/// same held turn must not shorten the 15/30/60/120 s overload schedule.
#[test]
fn test_remote_provider_overload_budget_is_separate_from_other_retries() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    // A continuation that already used two ordinary auto-retries.
    let mut pending = held_user_turn("continue", true, 2);
    pending.is_system = true;
    app.rate_limit_pending_message = Some(pending);

    let mut delays = Vec::new();
    for attempt in 1..=App::OVERLOAD_RETRY_MAX_ATTEMPTS {
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(60 + u64::from(attempt));
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 60 + u64::from(attempt),
                message: OPENFERENCE_529.to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .unwrap_or_else(|| panic!("overload attempt {attempt} must be held"));
        assert_eq!(pending.retry_attempts, 2, "ordinary retry count untouched");
        let reset = app.rate_limit_reset.expect("retry scheduled");
        delays.push(
            reset
                .saturating_duration_since(std::time::Instant::now())
                .as_secs(),
        );
        let last = app.display_messages().last().expect("notice");
        assert!(
            last.content.contains(&format!(
                "(attempt {attempt}/{})",
                App::OVERLOAD_RETRY_MAX_ATTEMPTS
            )),
            "{}",
            last.content
        );
    }
    for (got, want) in delays.iter().zip(App::OVERLOAD_RETRY_DELAYS_SECS) {
        assert!(*got + 1 >= want && *got <= want, "delays {delays:?}");
    }
}

/// The tick resend of a held turn keeps its overload count, so the budget
/// ends after OVERLOAD_RETRY_MAX_ATTEMPTS resends even though the resend
/// builds a fresh pending message.
#[test]
fn test_overload_attempts_survive_tick_resend() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    remote.mark_history_loaded();
    let mut pending = held_user_turn("fix the flaky test", true, 0);
    pending.overload_attempts = 2;
    app.rate_limit_pending_message = Some(pending);
    app.rate_limit_reset = Some(std::time::Instant::now());
    app.is_processing = false;

    rt.block_on(crate::tui::app::remote::handle_tick(&mut app, &mut remote));

    assert!(app.is_processing, "held turn was resent");
    let resent = app
        .rate_limit_pending_message
        .as_ref()
        .expect("resent turn is tracked");
    assert_eq!(resent.overload_attempts, 2);
    assert!(
        app.display_messages()
            .iter()
            .any(|m| m.content == "✓ Resending your message (attempt 3)..."),
        "resend notice"
    );
}
