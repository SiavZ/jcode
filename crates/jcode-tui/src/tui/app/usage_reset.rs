// Purpose: Parse reset commands and manage account-bound review, confirmation and redemption.
// Invariants: A read-only review precedes redemption and canceled workers cannot restore stale pending state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/usage_reset.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/usage/anthropic_reset.rs
// ├── crates/jcode-base/src/usage/openai_reset.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset/state.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_widget_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
//! Session-local confirmation state. Credentials and redemption keys never enter the bus.
//!
//! Both OpenAI banked resets and Claude session-limit resets follow the same
//! contract: a read-only check pins one login, the user reviews it, and only an
//! explicit `confirm` spends the reset.
use super::{App, DisplayMessage};
use crate::tui::TuiState;
use crate::usage::PendingAnthropicLimitReset;
use tokio::sync::oneshot;

const USAGE: &str = "Usage: /reset usage limits <openai|claude> [confirm|cancel]";

mod state;
use state::Reply;
pub(super) use state::{Pending, Provider, RemoteUsageHold, ResetState};

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Claude => "Claude",
        }
    }

    fn command(self) -> &'static str {
        match self {
            Self::OpenAi => "/reset usage limits openai",
            Self::Claude => "/reset usage limits claude",
        }
    }

    fn reset_noun(self) -> &'static str {
        match self {
            Self::OpenAi => "usage reset",
            Self::Claude => "session-limit reset",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    /// `None` means bare `/reset`: pick the provider of the active login.
    Prepare(Option<Provider>),
    Confirm(Provider),
    Cancel(Provider),
    Invalid,
}

fn parse(input: &str) -> Option<Action> {
    let words: Vec<_> = input.split_whitespace().collect();
    if words.first().copied() != Some("/reset") {
        return None;
    }
    let provider = |word: &str| match word.to_ascii_lowercase().as_str() {
        "openai" | "codex" | "chatgpt" => Some(Provider::OpenAi),
        "claude" | "anthropic" => Some(Provider::Claude),
        _ => None,
    };
    Some(match words.as_slice() {
        // The command palette offers /reset itself. It must open the read-only
        // review, not leave the user in a usage/confirm-without-pending loop.
        ["/reset"] => Action::Prepare(None),
        ["/reset", "usage", "limits", name] => match provider(name) {
            Some(provider) => Action::Prepare(Some(provider)),
            None => Action::Invalid,
        },
        ["/reset", "usage", "limits", name, "confirm"] => match provider(name) {
            Some(provider) => Action::Confirm(provider),
            None => Action::Invalid,
        },
        ["/reset", "usage", "limits", name, "cancel"] => match provider(name) {
            Some(provider) => Action::Cancel(provider),
            None => Action::Invalid,
        },
        _ => Action::Invalid,
    })
}

impl Pending {
    fn account_label(&self) -> Option<&str> {
        match self {
            Self::OpenAi(pending) => pending.account_label(),
            Self::Claude(pending) => pending.account_label(),
        }
    }

    fn confirmation_message(&self) -> String {
        match self {
            Self::OpenAi(pending) => pending.confirmation_message(),
            Self::Claude(pending) => claude_confirmation_message(pending),
        }
    }
}

fn claude_confirmation_message(pending: &PendingAnthropicLimitReset) -> String {
    let mut message = format!("Claude account: {}", pending.account_display());
    for line in pending.confirmation_details() {
        message.push('\n');
        message.push_str(&line);
    }
    let command = Provider::Claude.command();
    message.push_str(&format!(
        "\nThis spends this week's session-limit reset and cannot be undone. It does not buy credits or raise your plan limits.\nConfirm: {command} confirm\nCancel: {command} cancel"
    ));
    message
}

impl<P> Default for ResetState<P> {
    fn default() -> Self {
        Self {
            pending: None,
            provider: Provider::OpenAi,
            receiver: None,
            redeeming: false,
            cancelled: false,
            redeem_account: None,
            display_source_key: None,
            refresh_usage: false,
            limit_wait: None,
            remote_limit_wait: None,
            limit_probe_at: None,
            openai_quota_rejected: false,
            remote_cli_accounts: Vec::new(),
            quota_refresh: None,
            invalidate_account: None,
            invalidate_requests: Default::default(),
        }
    }
}

impl<P> ResetState<P> {
    pub(super) fn is_running(&self) -> bool {
        self.receiver.is_some() || self.quota_refresh.is_some()
    }

    fn finish(&mut self, reply: Reply<P>) -> String {
        self.receiver = None;
        self.redeeming = false;
        let name = self.provider.name();
        let noun = self.provider.reset_noun();
        match reply {
            Reply::Prepared(Ok(result)) => {
                if self.cancelled {
                    return format!("{name} {noun} preparation cancelled.");
                }
                match result {
                    Ok(pending) => {
                        self.pending = Some(pending);
                        format!("{name} {noun} is ready for review.")
                    }
                    Err(message) => {
                        self.pending = None;
                        format!("{message} No limits were changed.")
                    }
                }
            }
            Reply::Prepared(Err(error)) => format!("Could not prepare {name} {noun}: {error}"),
            Reply::Redeemed(Ok(message)) => {
                self.pending = None;
                message
            }
            Reply::Redeemed(Err(error)) => format!(
                "{name} reset result is uncertain: {error}\n{}",
                if self.pending.is_some() {
                    format!(
                        "The same reset is still pending. Retry {} confirm to reuse the same request, or cancel explicitly.",
                        self.provider.command()
                    )
                } else {
                    "The pending reset was cancelled. Check /usage before preparing another reset."
                        .to_string()
                }
            ),
        }
    }
}

#[path = "usage_reset_quota.rs"]
mod quota;
#[cfg(test)]
use quota::is_hard_openai_quota_error;

async fn prepare(provider: Provider) -> anyhow::Result<Result<Pending, String>> {
    match provider {
        Provider::OpenAi => Ok(crate::usage::prepare_openai_usage_reset()
            .await?
            .map(|pending| Pending::OpenAi(Box::new(pending)))
            .ok_or_else(|| "No banked OpenAI usage resets are available.".to_string())),
        Provider::Claude => Ok(crate::usage::prepare_anthropic_limit_reset(
            crate::auth::claude::active_account_label(),
        )
        .await?
        .map(Pending::Claude)
        .map_err(|unavailable| unavailable.message())),
    }
}

async fn redeem(pending: &Pending) -> anyhow::Result<String> {
    match pending {
        Pending::OpenAi(pending) => crate::usage::consume_openai_usage_reset(pending)
            .await
            .map(|outcome| outcome.message()),
        Pending::Claude(pending) => crate::usage::consume_anthropic_limit_reset(pending)
            .await
            .map(|outcome| outcome.message()),
    }
}

impl App {
    /// Bare `/reset` targets the provider of the active login. Claude logins
    /// get the session-limit reset, everything else keeps the OpenAI default.
    fn default_reset_provider(&self) -> Provider {
        match self.info_widget_data().auth_method {
            crate::tui::info_widget::AuthMethod::AnthropicOAuth => Provider::Claude,
            _ => Provider::OpenAi,
        }
    }

    pub(super) fn handle_usage_reset_command(&mut self, input: &str) -> bool {
        let Some(action) = parse(input) else {
            return false;
        };
        let action = match action {
            Action::Prepare(None) => {
                // A pending review or in-flight check stays the target of a bare /reset.
                let provider =
                    if self.usage_reset.pending.is_some() || self.usage_reset.receiver.is_some() {
                        self.usage_reset.provider
                    } else {
                        self.default_reset_provider()
                    };
                Action::Prepare(Some(provider))
            }
            action => action,
        };
        let current = self.usage_reset.provider;
        let busy = self.usage_reset.receiver.is_some();
        let has_pending = self.usage_reset.pending.is_some();
        let message = match action {
            // Bare /reset is resolved to a provider above.
            Action::Invalid | Action::Prepare(None) => USAGE.to_string(),
            Action::Cancel(provider) if self.usage_reset.redeeming => format!(
                "The confirmed {} reset is already in flight and cannot be cancelled. Wait for its result before cancelling the pending confirmation.",
                if provider == current {
                    provider.name()
                } else {
                    current.name()
                }
            ),
            Action::Cancel(provider) if (has_pending || busy) && provider != current => format!(
                "No {} reset is pending. The pending {} reset is unchanged.",
                provider.name(),
                current.name()
            ),
            Action::Cancel(provider) => {
                self.usage_reset.pending = None;
                self.usage_reset.cancelled = true;
                format!(
                    "{} {} confirmation cleared. This does not undo any reset already requested. Check /usage before preparing another reset.",
                    provider.name(),
                    provider.reset_noun()
                )
            }
            Action::Prepare(Some(provider)) if has_pending && provider == current => self
                .usage_reset
                .pending
                .as_ref()
                .unwrap()
                .confirmation_message(),
            _ if busy => format!(
                "A {} reset operation is already in flight. Please wait.",
                current.name()
            ),
            Action::Prepare(Some(provider)) if has_pending => format!(
                "A {} reset is still pending review. Run {} cancel before checking {} resets.",
                current.name(),
                current.command(),
                provider.name()
            ),
            Action::Confirm(provider) if !has_pending || provider != current => format!(
                "No {} reset is pending. First run {} and review the confirmation.",
                provider.name(),
                provider.command()
            ),
            Action::Prepare(Some(provider)) | Action::Confirm(provider) => {
                let Ok(runtime) = tokio::runtime::Handle::try_current() else {
                    self.push_display_message(DisplayMessage::error(format!(
                        "{} {} requires an active async runtime.",
                        provider.name(),
                        provider.reset_noun()
                    )));
                    return true;
                };
                let (sender, receiver) = oneshot::channel();
                self.usage_reset.provider = provider;
                self.usage_reset.receiver = Some(receiver);
                self.usage_reset.cancelled = false;
                let pending = self.usage_reset.pending.clone();
                let redeeming = matches!(action, Action::Confirm(_));
                self.usage_reset.redeeming = redeeming;
                self.usage_reset.redeem_account = pending
                    .as_ref()
                    .and_then(|pending| pending.account_label().map(str::to_owned));
                runtime.spawn(async move {
                    let reply = if let Some(pending) = pending {
                        Reply::Redeemed(redeem(&pending).await)
                    } else {
                        Reply::Prepared(prepare(provider).await)
                    };
                    let _ = sender.send(reply);
                });
                match (redeeming, provider) {
                    (true, provider) => {
                        format!("Requesting the confirmed {} reset...", provider.name())
                    }
                    (false, Provider::OpenAi) => {
                        "Checking available banked OpenAI usage resets (read-only)...".into()
                    }
                    (false, Provider::Claude) => {
                        "Checking the Claude session-limit reset for this login (read-only)..."
                            .into()
                    }
                }
            }
        };
        self.push_display_message(DisplayMessage::system(message));
        true
    }

    pub(super) fn poll_usage_reset(&mut self) -> bool {
        if let Some(receiver) = self.usage_reset.quota_refresh.as_mut()
            && !matches!(
                receiver.try_recv(),
                Err(oneshot::error::TryRecvError::Empty)
            )
        {
            // Only the cached snapshot is refreshed. Never pop an unrequested
            // usage card into the transcript after a quota error.
            self.usage_reset.quota_refresh = None;
        }
        // A report already in flight may have read pre-reset state. Queue a fresh
        // report after it completes instead of silently dropping the refresh.
        if self.usage_reset.refresh_usage && !self.usage_report_refreshing {
            self.usage_reset.refresh_usage = false;
            self.request_usage_report();
        }
        let Some(receiver) = self.usage_reset.receiver.as_mut() else {
            return false;
        };
        let reply = match receiver.try_recv() {
            Ok(reply) => reply,
            Err(oneshot::error::TryRecvError::Empty) => return false,
            Err(oneshot::error::TryRecvError::Closed) => {
                let error = anyhow::anyhow!("The reset worker stopped before returning a result");
                if self.usage_reset.redeeming {
                    Reply::Redeemed(Err(error))
                } else {
                    Reply::Prepared(Err(error))
                }
            }
        };
        let redeemed = matches!(reply, Reply::Redeemed(_));
        if redeemed {
            // Use the login pinned at confirmation, not a masked name or the
            // currently active account, which may have changed by now.
            let account = self.usage_reset.redeem_account.take();
            let provider = match self.usage_reset.provider {
                Provider::OpenAi => "openai",
                Provider::Claude => "claude",
            };
            let label = account.as_deref().unwrap_or("default");
            self.usage_reset.display_source_key = Some(format!("{provider}:oauth:{label}"));
            if self.is_remote {
                self.usage_reset.invalidate_account = Some((self.usage_reset.provider, account));
            }
        }
        let message = self.usage_reset.finish(reply);
        let message = if !redeemed {
            self.usage_reset
                .pending
                .as_ref()
                .map(|pending| pending.confirmation_message())
                .unwrap_or(message)
        } else {
            message
        };
        self.push_display_message(DisplayMessage::system(message));
        if redeemed {
            crate::tui::ui::prepare::invalidate_header_prep_cache();
            self.push_usage_loading_card();
            self.usage_reset.refresh_usage = true;
        }
        true
    }
}

#[cfg(test)]
#[path = "usage_reset_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "usage_reset_widget_tests.rs"]
mod widget_tests;
