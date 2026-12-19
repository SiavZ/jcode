// Purpose: Resolve automatic switch policy and render family-specific availability and reset information.
// Invariants: Respect explicit overrides and defer an unspecified remote policy to the server.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/usage/accessors.rs
// ├── crates/jcode-base/src/usage/display.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// └── crates/jcode-tui/src/tui/app/window_account/remote.rs
use super::*;
impl App {
    /// Whether this window's same-provider account policy allows an automatic
    /// switch to `target`. A remote window that has not set the policy defers
    /// to the server, which checks it again before switching.
    pub(in crate::tui::app) fn window_allows_automatic_switch(&self, target: &str) -> bool {
        let policy = self.window_account_failover.or(if self.is_remote {
            None
        } else {
            self.session.account_failover
        });
        (self.is_remote && policy.is_none())
            || crate::provider::window_allows_automatic_switch(
                &self.current_provider_label_for_fallback(),
                target,
                policy,
            )
    }

    pub(super) fn effective_account_failover(&self) -> bool {
        self.window_account_failover
            .or(if self.is_remote {
                None
            } else {
                self.session.account_failover
            })
            .unwrap_or(
                crate::config::config()
                    .provider
                    .same_provider_account_failover,
            )
    }

    /// `/accounts failover status`: this window's account, the default, the
    /// rotation order, and each account's exhaustion as far as this client knows.
    pub(crate) fn render_account_failover_status(&self) -> String {
        let enabled = self.effective_account_failover();
        let source = match self.window_account_failover.or(if self.is_remote {
            None
        } else {
            self.session.account_failover
        }) {
            Some(_) => "set for this window",
            None => "config default",
        };
        let mut lines = vec![format!(
            "Account failover: {} ({source})",
            failover_word(enabled)
        )];
        let pool = crate::auth::account_pool::AccountPool::load();
        for family in ["claude", "openai"] {
            // Claude Code instances do not rotate (no automatic failover yet).
            let labels = stored_labels(family);
            if labels.is_empty() {
                continue;
            }
            let window = self.window_account(family);
            let current = window.as_ref().and_then(|w| w.label.clone());
            let default = stored_default_label(family);
            lines.push(String::new());
            lines.push(format!("{}:", family_display(family)));
            lines.push(format!(
                "  This window: {}{}",
                current.as_deref().unwrap_or("none"),
                if window.as_ref().is_some_and(|w| w.pinned) {
                    " (pinned)"
                } else {
                    " (follows default)"
                }
            ));
            lines.push(format!(
                "  Default for new windows: {}",
                default.as_deref().unwrap_or("none")
            ));
            let rotation = pool.rotation(family, current.as_deref(), &labels);
            lines.push(format!(
                "  Rotation after {}: {}",
                current.as_deref().unwrap_or("current"),
                if rotation.is_empty() {
                    "no other accounts in the pool".to_string()
                } else {
                    rotation.join(" → ")
                }
            ));
            for label in &labels {
                lines.push(format!(
                    "  - {label}: {}",
                    account_limit_state(family, label)
                ));
            }
        }
        if lines.len() == 1 {
            lines.push("No saved Claude or OpenAI accounts.".to_string());
        }
        lines.push(String::new());
        lines.push("Change it: /accounts failover on|off|default".to_string());
        lines.join("\n")
    }
}

pub(super) fn failover_word(enabled: bool) -> &'static str {
    if enabled { "on" } else { "off" }
}

pub(super) fn failover_set_message(enabled: Option<bool>) -> String {
    match enabled {
        Some(true) => "Account failover is on for this window. When its account runs out of usage it moves to the next saved account of the same provider.".to_string(),
        Some(false) => "Account failover is off for this window. It stays on its account when that account runs out of usage.".to_string(),
        None => format!(
            "This window uses the configured account failover default ({}).",
            failover_word(crate::config::config().provider.same_provider_account_failover)
        ),
    }
}

/// Client-side knowledge of one account's limits: provider unavailability
/// marks and cached usage. Never fetches.
fn account_limit_state(family: &str, label: &str) -> String {
    if family == "openai" {
        let usage = crate::usage::get_openai_usage_sync();
        if usage.fetched_at.is_some()
            && stored_default_label("openai").as_deref() == Some(label)
            && usage.exhausted()
        {
            let reset = usage
                .five_hour
                .as_ref()
                .and_then(|w| w.resets_at.as_deref())
                .map(crate::usage::format_reset_time);
            return match reset {
                Some(reset) => format!("exhausted · resets {reset}"),
                None => "exhausted".to_string(),
            };
        }
    } else if stored_default_label("claude").as_deref() == Some(label) {
        let usage = crate::usage::get_sync();
        if usage.fetched_at.is_some() && usage.five_hour >= 0.99 {
            let reset = usage
                .five_hour_resets_at
                .as_deref()
                .map(crate::usage::format_reset_time);
            return match reset {
                Some(reset) => format!("exhausted · resets {reset}"),
                None => "exhausted".to_string(),
            };
        }
    }
    "available (as far as this window knows)".to_string()
}
