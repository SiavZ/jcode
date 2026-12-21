// Purpose: Define the usage reset, quota and remote usage hold state that App stores as a field.
// Invariants: Pending redemptions hold credentials and stay inside the usage reset modules.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_reset/state.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
use crate::usage::{PendingAnthropicLimitReset, PendingOpenAiUsageReset};
use std::time::Instant;
use tokio::sync::oneshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui::app) enum Provider {
    OpenAi,
    Claude,
}

/// A prepared, account-pinned redemption. Holds credentials, so it never
/// leaves this module.
#[derive(Clone, Debug)]
pub(in crate::tui::app) enum Pending {
    OpenAi(Box<PendingOpenAiUsageReset>),
    Claude(PendingAnthropicLimitReset),
}

#[derive(Debug)]
pub(super) enum Reply<P> {
    /// `Err(message)` means nothing can be claimed right now. Nothing changed.
    Prepared(anyhow::Result<Result<P, String>>),
    Redeemed(anyhow::Result<String>),
}

/// A remote usage hold, resumed only after its own login has a newer daemon observation.
#[derive(Debug)]
pub(in crate::tui::app) struct RemoteUsageHold {
    pub(in crate::tui::app) reset: Instant,
    pub(in crate::tui::app) cursor: crate::protocol::UsageRecoveryCursor,
    pub(in crate::tui::app) route: (jcode_provider_core::ActiveProvider, String),
}

#[derive(Debug)]
pub(in crate::tui::app) struct ResetState<P = Pending> {
    pub(super) pending: Option<P>,
    /// Provider of the pending confirmation or the operation in flight.
    pub(super) provider: Provider,
    pub(super) receiver: Option<oneshot::Receiver<Reply<P>>>,
    pub(super) redeeming: bool,
    pub(super) cancelled: bool,
    pub(super) redeem_account: Option<String>,
    /// Exact login for the reset card, including any follow-up daemon refresh.
    pub(in crate::tui::app) display_source_key: Option<String>,
    pub(in crate::tui::app) refresh_usage: bool,
    pub(in crate::tui::app) limit_wait: Option<(Instant, i64)>,
    pub(in crate::tui::app) remote_limit_wait: Option<RemoteUsageHold>,
    pub(in crate::tui::app) limit_probe_at: Option<Instant>,
    /// A request rejection outranks a usage endpoint still reporting headroom.
    pub(in crate::tui::app) openai_quota_rejected: bool,
    pub(in crate::tui::app) remote_cli_accounts:
        Vec<jcode_provider_core::cli_usage::CliAccountUsage>,
    pub(super) quota_refresh: Option<oneshot::Receiver<()>>,
    // Outer Some means invalidation is needed, inner None means the default account.
    pub(in crate::tui::app) invalidate_account: Option<(Provider, Option<String>)>,
    pub(in crate::tui::app) invalidate_requests: std::collections::HashMap<u64, Option<Instant>>,
}
