// Purpose: Verify scheduled server turns that hit a usage limit wait for the reset, resume after account changes and respect the resume budget.
// Invariants: A turn gets one attempt plus three resumes, past or missing resets still wait, and a user message or second limit replaces the pending resume.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_tests/scheduled.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
// └── external: tokio [test]
use super::*;

#[tokio::test(start_paused = true)]
async fn scheduled_turn_hitting_a_far_usage_limit_waits_for_the_reset_and_resumes() {
    let provider = UsageLimitedProvider::new(1, Some(Duration::from_secs(7200)));
    let mut fx = Fixture::new(&provider).await;
    fx.start_scheduled_turn().await;

    // The client is told when the server resumes, not that the turn failed.
    let event = fx.next_terminal().await;
    let ServerEvent::Error {
        id,
        retry_after_secs,
        ..
    } = event
    else {
        panic!("expected a usage-limit notice, got {event:?}");
    };
    assert_eq!(id, 0);
    let retry_after = retry_after_secs.expect("usage-limit error must carry retry_after_secs");
    assert!(
        (7200 + 5..=7200 + 30).contains(&retry_after),
        "resume at the reset plus 5-30 s of jitter, got {retry_after}"
    );

    // Not failed: waiting for the reset, and the detail says when.
    fx.wait_status("rate_limited").await;
    let (_, detail) = fx.status().await;
    let detail = detail.unwrap_or_default();
    assert!(
        detail.starts_with("usage limit, resuming at ") && detail.contains("UTC"),
        "{detail}"
    );
    assert_eq!(provider.calls(), 1);

    // After the reset the same turn continues and completes.
    let event = fx.next_terminal().await;
    assert!(matches!(event, ServerEvent::Done { id: 0 }), "{event:?}");
    fx.wait_status("ready").await;
    assert_eq!(provider.calls(), 2);
    assert!(
        provider.gaps()[0] >= Duration::from_secs(7200 + 5),
        "never resumed before the reported reset: {:?}",
        provider.gaps()
    );
    let agent = fx.agent.lock().await;
    assert_eq!(
        scheduled_messages(&agent),
        1,
        "the resume continues the turn instead of sending the message again"
    );
    let report = fx
        .members
        .read()
        .await
        .get(&fx.session_id)
        .and_then(|member| member.latest_completion_report.clone());
    assert!(report.is_some_and(|report| report.contains("resumed and finished")));
}

#[tokio::test(start_paused = true)]
async fn confirmed_account_change_resumes_server_owned_usage_limit_wait() {
    let provider = UsageLimitedProvider::new(1, Some(Duration::from_secs(5 * 3600)));
    let mut fx = Fixture::new(&provider).await;
    fx.start_scheduled_turn().await;
    assert!(matches!(
        fx.next_terminal().await,
        ServerEvent::Error {
            server_resumes: true,
            ..
        }
    ));
    let start = tokio::time::Instant::now();
    let (tx, mut rx) = mpsc::unbounded_channel();
    // An account from another provider must not release this wait.
    crate::server::provider_control::handle_set_session_account_request(
        41,
        "openai".into(),
        None,
        &fx.agent,
        &tx,
        true,
    )
    .await;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if matches!(
                rx.recv().await.expect("account reply"),
                ServerEvent::Done { id: 41 }
            ) {
                break;
            }
        }
    })
    .await
    .expect("account switch confirmed");
    assert_eq!(provider.calls(), 1);
    usage_limit_resume::resume_after_account_change(
        &*fx.agent.lock().await,
        "anthropic",
        Some("unrelated-account"),
    );
    tokio::task::yield_now().await;
    assert_eq!(
        provider.calls(),
        1,
        "another account must keep this turn waiting"
    );
    // Unpinning selects the default account and refreshes credentials, just
    // like choosing a named account. No client owns or resends this turn.
    crate::server::provider_control::handle_set_session_account_request(
        42,
        "claude".into(),
        None,
        &fx.agent,
        &tx,
        true,
    )
    .await;
    assert!(matches!(
        fx.next_terminal().await,
        ServerEvent::Done { id: 0 }
    ));
    fx.wait_status("ready").await;
    assert!(
        start.elapsed() < Duration::from_secs(60),
        "must not wait five hours"
    );
    assert_eq!(provider.calls(), 2);
    assert_eq!(scheduled_messages(&*fx.agent.lock().await), 1);
    assert!(!usage_limit_resume::has_pending_resume(&fx.session_id));
}

#[tokio::test(start_paused = true)]
async fn always_limited_turn_gets_one_attempt_plus_three_resumes_then_fails() {
    let reset = Duration::from_secs(120);
    let provider = UsageLimitedProvider::new(usize::MAX, Some(reset));
    let mut fx = Fixture::new(&provider).await;
    fx.start_scheduled_turn().await;

    for _ in 0..3 {
        let event = fx.next_terminal().await;
        assert!(
            matches!(
                event,
                ServerEvent::Error {
                    id: 0,
                    retry_after_secs: Some(_),
                    server_resumes: true,
                    ..
                }
            ),
            "{event:?}"
        );
    }
    let event = fx.next_terminal().await;
    let ServerEvent::Error {
        id,
        message,
        retry_after_secs,
        server_resumes,
    } = event
    else {
        panic!("expected the final failure, got {event:?}");
    };
    assert_eq!(id, 0);
    assert!(!server_resumes, "the give-up error is terminal");
    assert_eq!(retry_after_secs, None, "nothing retries after giving up");
    assert!(
        message.contains("after 3 automatic resumes"),
        "clear give-up message: {message}"
    );
    fx.wait_status("failed").await;
    assert_eq!(provider.calls(), 4, "1 attempt + 3 resumes");
    for gap in provider.gaps() {
        assert!(gap >= reset + Duration::from_secs(5), "gap {gap:?}");
    }
    assert!(!usage_limit_resume::has_pending_resume(&fx.session_id));
}

#[tokio::test(start_paused = true)]
async fn past_or_missing_reset_never_retries_without_a_delay() {
    for (reset_in, min_gap) in [
        (Some(Duration::ZERO), Duration::from_secs(60)),
        (None, Duration::from_secs(15 * 60)),
    ] {
        let provider = UsageLimitedProvider::new(usize::MAX, reset_in);
        let mut fx = Fixture::new(&provider).await;
        fx.start_scheduled_turn().await;
        for _ in 0..4 {
            fx.next_terminal().await;
        }
        fx.wait_status("failed").await;
        assert_eq!(provider.calls(), 4, "reset {reset_in:?}");
        for gap in provider.gaps() {
            assert!(
                gap >= min_gap,
                "reset {reset_in:?}: gap {gap:?} < {min_gap:?}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_user_message_cancels_the_pending_resume() {
    let provider = UsageLimitedProvider::new(1, Some(Duration::from_secs(600)));
    let mut fx = Fixture::new(&provider).await;
    fx.start_scheduled_turn().await;
    fx.next_terminal().await;
    fx.wait_status("rate_limited").await;
    assert!(usage_limit_resume::has_pending_resume(&fx.session_id));
    // The agent is free while the turn waits, so the user can talk to it.
    assert!(
        fx.agent.try_lock().is_ok(),
        "waiting must not hold the agent"
    );

    // What client_lifecycle does when the user sends the session a message.
    assert!(usage_limit_resume::cancel_pending_resume(&fx.session_id));
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(provider.calls(), 1, "the cancelled resume never runs");
    assert!(!usage_limit_resume::has_pending_resume(&fx.session_id));
}

#[tokio::test(start_paused = true)]
async fn a_second_limit_replaces_the_pending_resume() {
    let provider = UsageLimitedProvider::new(usize::MAX, Some(Duration::from_secs(600)));
    let mut fx = Fixture::new(&provider).await;
    fx.start_scheduled_turn().await;
    fx.next_terminal().await;
    fx.wait_status("rate_limited").await;

    // Another server-initiated turn for the same session hits the limit.
    let second = usage_limit_resume::register_pending_resume(&fx.session_id);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(
        provider.calls(),
        1,
        "the replaced resume must not run: one pending resume per session"
    );
    drop(second);
}
