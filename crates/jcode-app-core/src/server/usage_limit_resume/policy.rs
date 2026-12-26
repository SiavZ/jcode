// Purpose: Decide whether a failed server-initiated turn resumes after a usage-limit reset or provider overload, and format its wait and give-up messages.
// Invariants: Usage limits resume at most MAX_USAGE_LIMIT_RESUMES times, overloads follow the 15, 30, 60 and 120 second schedule, and delay_secs rounds up to at least one.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume/policy.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
use crate::network_retry::{HOSTED_NO_REPLAY, HostedTurnStop};
use chrono::{DateTime, Utc};
use jcode_provider_core::usage_limit_resume::{
    MAX_USAGE_LIMIT_RESUMES, UsageLimitHint, usage_limit_hint, usage_limit_resume_delay,
    usage_limit_resume_jitter,
};
use std::time::Duration;

/// Resumes for a turn whose provider stays overloaded (5xx, 529) after the
/// runtime's own retries. Same budget and delays as the TUI's overload hold.
pub(in crate::server) const MAX_OVERLOAD_RESUMES: u32 = 4;
const OVERLOAD_RESUME_DELAYS_SECS: [u64; MAX_OVERLOAD_RESUMES as usize] = [15, 30, 60, 120];

/// Why a server-initiated turn waits before resuming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in crate::server) enum ResumeKind {
    UsageLimit,
    ProviderOverload,
}

impl ResumeKind {
    pub(super) fn max_resumes(self) -> u32 {
        match self {
            Self::UsageLimit => MAX_USAGE_LIMIT_RESUMES,
            Self::ProviderOverload => MAX_OVERLOAD_RESUMES,
        }
    }

    pub(in crate::server) fn label(self) -> &'static str {
        match self {
            Self::UsageLimit => "usage limit",
            Self::ProviderOverload => "provider overload",
        }
    }
}

/// What to do with a server-initiated turn that failed with `error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::server) enum UsageLimitDecision {
    /// Neither a usage limit nor a provider overload: the normal failure
    /// path owns it.
    NotUsageLimit,
    /// Wait `delay`, then resume. `attempt` is 1-based.
    Resume(UsageLimitResumePlan),
    /// A usage limit or overload, but its resume budget is spent.
    GiveUp { resumes_used: u32, kind: ResumeKind },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::server) struct UsageLimitResumePlan {
    pub delay: Duration,
    pub attempt: u32,
    pub resume_at: DateTime<Utc>,
    pub kind: ResumeKind,
}

impl UsageLimitResumePlan {
    /// Whole seconds until the resume, rounded up like
    /// `UsageLimitHint::reset_in_secs`, so a client never retries before the
    /// server resumes. The reset countdown is wall-clock, so `delay` is
    /// usually a few ms short of whole seconds.
    pub fn delay_secs(&self) -> u64 {
        (self.delay.as_secs() + u64::from(self.delay.subsec_nanos() > 0)).max(1)
    }

    pub fn max_resumes(&self) -> u32 {
        self.kind.max_resumes()
    }

    /// Member status detail, e.g. "usage limit, resuming at 13:30 UTC (1/3)"
    /// or "provider overloaded, resuming at 13:30:15 UTC (1/4)".
    pub fn status_detail(&self) -> String {
        let (reason, at) = match self.kind {
            ResumeKind::UsageLimit => ("usage limit", self.resume_at.format("%H:%M")),
            ResumeKind::ProviderOverload => {
                ("provider overloaded", self.resume_at.format("%H:%M:%S"))
            }
        };
        format!(
            "{reason}, resuming at {at} UTC ({}/{})",
            self.attempt,
            self.max_resumes()
        )
    }
}

/// The gateway may have run tools this client never saw, so no mark would stop a resend.
fn hosted_turn_may_have_acted(error: &anyhow::Error) -> bool {
    let chain = crate::util::format_error_chain(error).to_ascii_lowercase();
    let stop = jcode_provider_core::recovery::turn_stop_lowercase(&chain);
    stop == Some(HostedTurnStop::Unknown) || chain.contains(HOSTED_NO_REPLAY)
}

pub(in crate::server) fn decide(error: &anyhow::Error, resumes_used: u32) -> UsageLimitDecision {
    decide_with_jitter(error, resumes_used, usage_limit_resume_jitter())
}

pub(in crate::server) fn decide_with_jitter(
    error: &anyhow::Error,
    resumes_used: u32,
    jitter: Duration,
) -> UsageLimitDecision {
    // A failed session save is the disk's error, whatever its text says.
    if crate::session::SessionSaveError::is(error) || hosted_turn_may_have_acted(error) {
        return UsageLimitDecision::NotUsageLimit;
    }
    let Some(hint) = usage_limit_hint(error) else {
        return overload_decision(error, resumes_used);
    };
    plan_for_hint(hint, resumes_used, jitter)
}

fn plan_for_hint(hint: UsageLimitHint, resumes_used: u32, jitter: Duration) -> UsageLimitDecision {
    if resumes_used >= MAX_USAGE_LIMIT_RESUMES {
        return UsageLimitDecision::GiveUp {
            resumes_used,
            kind: ResumeKind::UsageLimit,
        };
    }
    let delay = usage_limit_resume_delay(hint.reset_in, jitter);
    resume_plan(delay, resumes_used, ResumeKind::UsageLimit)
}

/// A provider that is still overloaded after the runtime's retries usually
/// recovers within minutes, so wait and continue the turn instead of failing.
fn overload_decision(error: &anyhow::Error, resumes_used: u32) -> UsageLimitDecision {
    let message = crate::util::format_error_chain(error);
    if !jcode_provider_core::is_provider_overload_message(&message) {
        return UsageLimitDecision::NotUsageLimit;
    }
    let Some(&delay_secs) = OVERLOAD_RESUME_DELAYS_SECS.get(resumes_used as usize) else {
        return UsageLimitDecision::GiveUp {
            resumes_used,
            kind: ResumeKind::ProviderOverload,
        };
    };
    resume_plan(
        Duration::from_secs(delay_secs),
        resumes_used,
        ResumeKind::ProviderOverload,
    )
}

fn resume_plan(delay: Duration, resumes_used: u32, kind: ResumeKind) -> UsageLimitDecision {
    let resume_at = Utc::now()
        + chrono::Duration::from_std(delay).unwrap_or_else(|_| chrono::Duration::hours(24));
    UsageLimitDecision::Resume(UsageLimitResumePlan {
        delay,
        attempt: resumes_used + 1,
        resume_at,
        kind,
    })
}

/// Message for a turn that gave up after spending its resume budget.
pub(in crate::server) fn give_up_message(
    error: &anyhow::Error,
    resumes_used: u32,
    kind: ResumeKind,
) -> String {
    let still = match kind {
        ResumeKind::UsageLimit => "Usage limit still reached",
        ResumeKind::ProviderOverload => "Provider still overloaded",
    };
    format!(
        "{still} after {} automatic resume{}; giving up. {}",
        resumes_used,
        if resumes_used == 1 { "" } else { "s" },
        crate::util::format_error_chain(error)
    )
}

/// `retry_after_secs` for a failed turn's `ServerEvent::Error`: the stream's
/// own hint, else the usage-limit reset. `None` for a turn nobody may resend.
pub(in crate::server) fn error_retry_after_secs(error: &anyhow::Error) -> Option<u64> {
    if hosted_turn_may_have_acted(error) {
        return None;
    }
    error
        .downcast_ref::<jcode_agent_runtime::StreamError>()
        .and_then(|stream_error| stream_error.retry_after_secs)
        .or_else(|| usage_limit_hint(error).and_then(|hint| hint.reset_in_secs()))
}
