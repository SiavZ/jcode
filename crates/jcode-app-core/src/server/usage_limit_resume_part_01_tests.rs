// Purpose: Check quota and overload schedules, persisted budgets and ticket cancellation.
// Invariants: Never resume a missing or past reset immediately and keep quota and overload charges independent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_part_01_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/driver.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_state.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: uuid [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_unit_tests.rs

use super::*;
include!("usage_limit_resume_restore_tests.rs");
use jcode_provider_core::usage_limit_resume::{
    PAST_RESET_RESUME_DELAY, UNKNOWN_RESET_RESUME_DELAY, with_usage_limit_reset,
};

#[tokio::test]
async fn cancelled_or_replaced_ticket_cannot_run_a_continuation() {
    let session_id = format!("ticket-continuation-{}", uuid::Uuid::new_v4());
    let first = register_pending_resume(&session_id);
    let second = register_pending_resume(&session_id);
    assert_eq!(first.run_if_current(async { 1 }).await, None);
    assert_eq!(second.run_if_current(async { 2 }).await, Some(2));
    second.token.cancel();
    assert_eq!(second.run_if_current(async { 3 }).await, None);
}

fn limit(reset_in: Option<Duration>) -> anyhow::Error {
    with_usage_limit_reset(
        anyhow::anyhow!(
            "Anthropic API error (429 Too Many Requests): rate_limit_error Usage limit reached for this Claude account."
        ),
        reset_in,
    )
}

#[test]
fn resumes_at_the_reset_plus_jitter_and_counts_attempts() {
    let jitter = Duration::from_secs(7);
    let decision = decide_with_jitter(&limit(Some(Duration::from_secs(1200))), 0, jitter);
    let UsageLimitDecision::Resume(plan) = decision else {
        panic!("expected a resume, got {decision:?}");
    };
    assert!(plan.delay >= Duration::from_secs(1205) && plan.delay <= Duration::from_secs(1207));
    // The wall-clock countdown leaves delay a few ms under 1207 s; rounding
    // down would tell the client to retry before the server resumes.
    assert_eq!(plan.delay_secs(), 1207);
    assert_eq!(plan.attempt, 1);
    assert!(
        plan.status_detail()
            .starts_with("usage limit, resuming at ")
    );
    assert!(plan.status_detail().ends_with("UTC (1/3)"));
}

#[test]
fn past_or_missing_reset_never_resumes_immediately() {
    let past = decide_with_jitter(&limit(Some(Duration::ZERO)), 0, Duration::ZERO);
    let missing = decide_with_jitter(&limit(None), 0, Duration::ZERO);
    match (past, missing) {
        (UsageLimitDecision::Resume(past), UsageLimitDecision::Resume(missing)) => {
            assert_eq!(past.delay, PAST_RESET_RESUME_DELAY);
            assert_eq!(missing.delay, UNKNOWN_RESET_RESUME_DELAY);
        }
        other => panic!("expected resumes, got {other:?}"),
    }
}

#[test]
fn gives_up_after_the_budget_and_ignores_other_errors() {
    assert_eq!(
        decide_with_jitter(&limit(Some(Duration::from_secs(5))), 3, Duration::ZERO),
        UsageLimitDecision::GiveUp {
            resumes_used: 3,
            kind: ResumeKind::UsageLimit
        }
    );
    assert_eq!(
        decide_with_jitter(
            &anyhow::anyhow!("Anthropic API error (400): prompt is too long"),
            0,
            Duration::ZERO
        ),
        UsageLimitDecision::NotUsageLimit
    );
}

#[test]
fn quota_and_overload_resume_budgets_are_independent() {
    let quota = limit(Some(Duration::from_secs(7200)));
    let overload = anyhow::anyhow!("HTTP 503: Service temporarily unavailable");
    let UsageLimitDecision::Resume(plan) = decide_with_budgets(&quota, 0, 3) else {
        panic!("three overloads must not spend the quota budget");
    };
    assert_eq!(plan.attempt, 1);
    assert_eq!(plan.kind, ResumeKind::UsageLimit);
    let UsageLimitDecision::Resume(plan) = decide_with_budgets(&overload, 2, 0) else {
        panic!("quota waits must not spend the overload budget");
    };
    assert_eq!(plan.attempt, 1);
    assert_eq!(plan.delay, Duration::from_secs(15));
    assert_eq!(plan.kind, ResumeKind::ProviderOverload);
}

#[test]
fn restored_wait_keeps_absolute_deadline_and_charged_retry_budget() {
    let now = Utc::now();
    let mut state = ResumeState {
        session_id: "restore-policy-test".into(),
        generation: "original-turn".into(),
        resume_at: now + chrono::Duration::hours(2),
        quota_resumes_used: 2,
        overload_resumes_used: 4,
        kind: ResumeKind::UsageLimit,
        system_reminder: Some("original reminder".into()),
        in_flight: false,
        transcript: None,
        ran_tools: None,
        open_calls: None,
        margin: Default::default(),
        terminal: false,
    };
    let UsageLimitDecision::Resume(plan) = restored_decision(&state, now) else {
        panic!("third quota retry should remain available");
    };
    assert_eq!(plan.delay, Duration::from_secs(7200));
    assert_eq!(plan.resume_at, state.resume_at);
    assert_eq!(plan.attempt, 3);
    let UsageLimitDecision::Resume(plan) =
        restored_decision(&state, state.resume_at + chrono::Duration::seconds(1))
    else {
        panic!("expired deadline should continue without inventing another reset");
    };
    assert_eq!(plan.delay, Duration::ZERO);
    // A crash while the third request is in flight does not refill it.
    state.in_flight = true;
    state.quota_resumes_used = 3;
    assert_eq!(
        restored_decision(&state, now),
        UsageLimitDecision::GiveUp {
            resumes_used: 3,
            kind: ResumeKind::UsageLimit,
        }
    );
}

#[test]
fn provider_overload_resumes_on_the_tui_schedule_then_gives_up() {
    let overloaded = anyhow::anyhow!(
        "OpenAI-compatible chat request failed\n  endpoint: https://provider.example/v1/chat/completions\n  status: 503 Service Unavailable\n  response: {{\"error\":{{\"message\":\"Service temporarily unavailable\"}}}}"
    );
    for (resumes_used, secs) in [(0, 15), (1, 30), (2, 60), (3, 120)] {
        match decide_with_jitter(&overloaded, resumes_used, Duration::ZERO) {
            UsageLimitDecision::Resume(plan) => {
                assert_eq!(plan.delay, Duration::from_secs(secs));
                assert_eq!(plan.attempt, resumes_used + 1);
                assert_eq!(plan.kind, ResumeKind::ProviderOverload);
                assert!(
                    plan.status_detail()
                        .starts_with("provider overloaded, resuming at "),
                    "{}",
                    plan.status_detail()
                );
                assert!(
                    plan.status_detail()
                        .ends_with(&format!("({}/4)", resumes_used + 1))
                );
            }
            other => panic!("expected an overload resume, got {other:?}"),
        }
    }
    assert_eq!(
        decide_with_jitter(&overloaded, 4, Duration::ZERO),
        UsageLimitDecision::GiveUp {
            resumes_used: 4,
            kind: ResumeKind::ProviderOverload
        }
    );
    assert!(
        give_up_message(&overloaded, 4, ResumeKind::ProviderOverload)
            .starts_with("Provider still overloaded after 4 automatic resumes; giving up.")
    );
    // A permanent failure that uses overload wording is not an overload.
    assert_eq!(
        decide_with_jitter(
            &anyhow::anyhow!("HTTP 404: model temporarily unavailable"),
            0,
            Duration::ZERO
        ),
        UsageLimitDecision::NotUsageLimit
    );
}

#[test]
fn hosted_turn_that_must_not_be_replayed_never_parks() {
    use jcode_provider_core::recovery::{HOSTED_NO_REPLAY, HOSTED_UNKNOWN};
    for marker in [HOSTED_NO_REPLAY, HOSTED_UNKNOWN] {
        let overload = anyhow::anyhow!("{marker}: HTTP 503: Service temporarily unavailable");
        let quota = with_usage_limit_reset(anyhow::anyhow!("{marker}"), None);
        for error in [overload, quota] {
            assert_eq!(
                decide_with_jitter(&error, 0, Duration::ZERO),
                UsageLimitDecision::NotUsageLimit,
                "{error:#}"
            );
        }
        // Clients resend on a retry time, so this error has none.
        for error in [
            limit(Some(Duration::from_secs(600))).context(marker),
            jcode_agent_runtime::StreamError::new(format!("{marker}: limited"), Some(42)).into(),
        ] {
            assert_eq!(error_retry_after_secs(&error), None, "{error:#}");
        }
    }
    // The same wording without a stop marker still parks.
    let plain = anyhow::anyhow!("HTTP 503: Service temporarily unavailable");
    assert!(matches!(
        decide_with_jitter(&plain, 0, Duration::ZERO),
        UsageLimitDecision::Resume(_)
    ));
}

#[test]
fn anthropic_500_enters_provider_overload_resume_policy() {
    let error = anyhow::anyhow!(
        "Anthropic API error (500 Internal Server Error): {{\"error\":{{\"message\":\"Internal server error\"}}}}"
    );
    match decide_with_jitter(&error, 0, Duration::ZERO) {
        UsageLimitDecision::Resume(plan) => {
            assert_eq!(plan.delay, Duration::from_secs(15));
            assert_eq!(plan.kind, ResumeKind::ProviderOverload);
            assert_eq!(plan.attempt, 1);
        }
        other => panic!("Anthropic 500 must use the overload continuation policy: {other:?}"),
    }
}

#[test]
fn error_retry_after_prefers_stream_hint_then_usage_reset() {
    let stream: anyhow::Error =
        jcode_agent_runtime::StreamError::new("rate limited".into(), Some(42)).into();
    assert_eq!(error_retry_after_secs(&stream), Some(42));
    let secs = error_retry_after_secs(&limit(Some(Duration::from_secs(600)))).unwrap();
    assert!((599..=600).contains(&secs), "{secs}");
    assert_eq!(error_retry_after_secs(&anyhow::anyhow!("boom")), None);
}

#[tokio::test(start_paused = true)]
async fn only_one_pending_resume_per_session() {
    let session = "usage-limit-resume-unit-one-pending";
    let first = register_pending_resume(session);
    let second = register_pending_resume(session);
    assert!(
        !first.wait(Duration::from_secs(60)).await,
        "the earlier resume is replaced"
    );
    assert!(has_pending_resume(session));
    drop(first);
    assert!(
        has_pending_resume(session),
        "dropping a replaced ticket keeps the new one"
    );
    assert!(second.wait(Duration::from_secs(60)).await);
    drop(second);
    assert!(!has_pending_resume(session));
}

#[tokio::test(start_paused = true)]
async fn cancel_stops_the_pending_resume() {
    let session = "usage-limit-resume-unit-cancel";
    let ticket = register_pending_resume(session);
    assert!(cancel_pending_resume(session));
    assert!(!ticket.wait(Duration::from_secs(60)).await);
    assert!(!cancel_pending_resume(session));
}
