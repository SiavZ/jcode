// Purpose: Resolve provider families, defaults, badges and confirmed account changes for the active window.
// Invariants: Distinguish a window pin from the stored default and scope credential change handling to the relevant account.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/usage_limit_notice.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/app/window_account/pending.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// ├── crates/jcode-tui/src/tui/app/window_account/tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tests/held_retry_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/recent_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/usage_reset_quota.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// └── crates/jcode-tui/src/tui/app/window_account/tests.rs
//! Per-window accounts: which stored Claude/OpenAI account THIS window uses.
//!
//! The server reports it through `History.account_labels` and
//! `SessionAccountChanged`. Local (standalone) sessions derive it from the
//! provider's pin. Nothing here reads the global `active_account_label()` to
//! decide what this window uses, except as the "follows the default" fallback.

use super::auth::{AccountCommand, AccountFailoverMode};
use super::*;
use crate::protocol::SessionAccountInfo;
use jcode_provider_core::{AccountPin, AccountProviderKind};

mod failover;
mod local;
mod remote;
/// Provider family key ("claude" | "openai" | "claude-code") for a
/// provider/login name.
pub(crate) fn account_family(provider: &str) -> Option<&'static str> {
    let normalized = provider.trim().to_ascii_lowercase();
    // Compatible endpoints use their own API credentials, not native OpenAI logins.
    if normalized.starts_with("openai-compatible")
        || normalized.starts_with("openai_compatible")
        || normalized.starts_with("openai compatible")
    {
        return None;
    }
    // Claude Code instances are a separate family: check before `claude*`.
    if matches!(
        normalized.as_str(),
        "claude-code" | "claude_code" | "claudecode" | "claude code"
    ) {
        Some(CLAUDE_CODE_FAMILY)
    } else if normalized.starts_with("claude") || normalized.starts_with("anthropic") {
        Some("claude")
    } else if normalized.starts_with("openai") || matches!(normalized.as_str(), "codex" | "chatgpt")
    {
        Some("openai")
    } else {
        None
    }
}

/// Family key of Claude Code CLI instances (`[provider.claude_code]`).
pub(crate) const CLAUDE_CODE_FAMILY: &str = "claude-code";

/// Stored default account label for a family: the stored active account,
/// else the first account. Ignores any runtime override.
pub(crate) fn stored_default_label(family: &str) -> Option<String> {
    match family {
        "claude" => {
            let auth = crate::auth::claude::load_auth_file().ok()?;
            auth.active_anthropic_account
                .filter(|label| auth.anthropic_accounts.iter().any(|a| &a.label == label))
                .or_else(|| auth.anthropic_accounts.first().map(|a| a.label.clone()))
        }
        "openai" => {
            let auth = crate::auth::codex::load_auth_file().ok()?;
            auth.active_openai_account
                .filter(|label| auth.openai_accounts.iter().any(|a| &a.label == label))
                .or_else(|| auth.openai_accounts.first().map(|a| a.label.clone()))
        }
        CLAUDE_CODE_FAMILY => Some(crate::auth::claude_code::default_instance_id()),
        _ => None,
    }
}

/// Identity captured at pin time, in the exact form credential loading
/// compares (`auth::*::account_identity`), so a pin survives positional
/// relabeling and is never mistaken for another login.
fn resolve_local_pin(kind: AccountProviderKind, pin: &AccountPin) -> Option<String> {
    match kind {
        AccountProviderKind::Claude => crate::auth::claude::resolve_pin(pin),
        AccountProviderKind::OpenAi => crate::auth::codex::resolve_pin(pin),
        AccountProviderKind::ClaudeCode => crate::auth::claude_code::resolve_pin(pin),
    }
}

fn label_exists(family: &str, label: &str) -> bool {
    match family {
        "claude" => crate::auth::claude::list_accounts()
            .unwrap_or_default()
            .iter()
            .any(|a| a.label == label),
        "openai" => crate::auth::codex::list_accounts()
            .unwrap_or_default()
            .iter()
            .any(|a| a.label == label),
        CLAUDE_CODE_FAMILY => crate::auth::claude_code::instance(label).is_some(),
        _ => false,
    }
}

fn stored_labels(family: &str) -> Vec<String> {
    match family {
        "claude" => crate::auth::claude::list_accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.label)
            .collect(),
        "openai" => crate::auth::codex::list_accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.label)
            .collect(),
        CLAUDE_CODE_FAMILY => crate::auth::claude_code::instance_ids(),
        _ => Vec::new(),
    }
}

fn family_display(family: &str) -> &'static str {
    match family {
        "claude" => "Claude",
        "openai" => "OpenAI",
        CLAUDE_CODE_FAMILY => "Claude Code",
        _ => "provider",
    }
}

mod pending;
pub(crate) use pending::PendingAccountRequest;

/// "This window now uses X. The default for new windows is still Y (...)."
pub(crate) fn use_in_window_message(label: &str, default: Option<&str>) -> String {
    match default {
        Some(default) if default != label => format!(
            "This window now uses {label}. The default for new windows is still {default} (/accounts default {label} to change it)."
        ),
        _ => format!("This window now uses {label}, which is also the default for new windows."),
    }
}

pub(crate) fn set_default_message(label: &str, window: Option<&SessionAccountInfo>) -> String {
    match window.and_then(|info| info.label.as_deref().map(|l| (l, info.pinned))) {
        Some((current, true)) if current != label => format!(
            "New windows now use {label}. This window stays pinned to {current} (/accounts switch {label} to move it)."
        ),
        _ => format!("New windows and windows without a pin now use {label}, including this one."),
    }
}

impl App {
    /// Scope badge for a saved account row in the inline picker, plus
    /// whether the row is this window's account.
    pub(crate) fn account_row_badge(&self, family: &str, label: &str) -> (&'static str, bool) {
        let window = self.window_account(family);
        let is_window = self.window_account_label(family).as_deref() == Some(label);
        let pinned = is_window && window.as_ref().is_some_and(|w| w.pinned);
        let is_default = stored_default_label(family).as_deref() == Some(label);
        let badge = match (is_window, pinned, is_default) {
            (true, true, _) => "pinned · this window",
            (true, false, true) => "this window · default",
            (true, false, false) => "this window",
            (false, _, true) => "default",
            _ => "saved",
        };
        (badge, is_window)
    }

    /// Subtitle suffix for account-center rows (read by the picker badges).
    pub(crate) fn account_row_scope_suffix(&self, family: &str, label: &str) -> String {
        let window = self.window_account(family);
        let mut parts = Vec::new();
        if self.window_account_label(family).as_deref() == Some(label) {
            parts.push("this window");
            if window.as_ref().is_some_and(|w| w.pinned) {
                parts.push("pinned");
            }
        }
        if stored_default_label(family).as_deref() == Some(label) {
            parts.push("default");
        }
        parts.iter().map(|p| format!(" - {p}")).collect()
    }

    /// The account this window uses for `family` ("claude" | "openai").
    pub(crate) fn window_account(&self, family: &str) -> Option<SessionAccountInfo> {
        if let Some(info) = self.window_accounts.iter().find(|i| i.provider == family) {
            return Some(info.clone());
        }
        if self.is_remote {
            return None;
        }
        // Local sessions share the server's runtime-first metadata policy.
        let kind = AccountProviderKind::from_key(family)?;
        let info = crate::session_accounts::account_info_with_pins(
            self.provider.as_ref(),
            &self.session.account_pins,
            kind,
        );
        info.label.as_ref()?;
        Some(info)
    }

    /// Label this window uses for `family`, falling back to the default.
    pub(crate) fn window_account_label(&self, family: &str) -> Option<String> {
        self.window_account(family)
            .and_then(|info| info.label)
            .or_else(|| stored_default_label(family))
    }

    pub(crate) fn set_window_account_from_info(&mut self, info: &SessionAccountInfo) {
        self.window_accounts.retain(|i| i.provider != info.provider);
        self.window_accounts.push(info.clone());
    }

    /// Status-line account for this window. Runs every frame, so it reads
    /// only in-memory state (server-reported accounts or the local pin),
    /// never auth files.
    pub(crate) fn widget_window_account(
        &self,
        auth_method: crate::tui::info_widget::AuthMethod,
    ) -> Option<crate::tui::info_widget::WindowAccount> {
        use crate::tui::info_widget::AuthMethod;
        let family = match auth_method {
            AuthMethod::AnthropicOAuth => "claude",
            AuthMethod::OpenAIOAuth => "openai",
            AuthMethod::Unknown => {
                let provider = self
                    .remote_provider_name
                    .clone()
                    .unwrap_or_else(|| self.provider.name().to_string());
                account_family(&provider)?
            }
            // API keys have no stored account.
            _ => return None,
        };
        let linked_claude = if family == CLAUDE_CODE_FAMILY {
            if self.is_remote {
                self.remote_provider_oauth_account_label.clone()
            } else {
                self.provider.serving_oauth_account_label()
            }
        } else {
            None
        };
        let reported_family = if linked_claude.is_some() {
            "claude"
        } else {
            family
        };
        let reported = self
            .window_accounts
            .iter()
            .find(|i| i.provider == reported_family);
        let runtime_label = linked_claude.or_else(|| {
            if self.is_remote {
                matches!(
                    auth_method,
                    AuthMethod::AnthropicOAuth | AuthMethod::OpenAIOAuth
                )
                .then(|| self.remote_provider_oauth_account_label.clone())
                .flatten()
            } else {
                AccountProviderKind::from_key(family)
                    .and_then(|kind| self.provider.resolved_account_label(kind))
            }
        });
        if let Some(label) = runtime_label {
            let matching = reported.filter(|info| info.label.as_ref() == Some(&label));
            return Some(crate::tui::info_widget::WindowAccount {
                label,
                pinned: matching.is_some_and(|info| info.pinned),
                is_default: matching.is_some_and(|info| info.is_default),
            });
        }
        let info = match reported {
            Some(info) => info.clone(),
            None if !self.is_remote => {
                let kind = AccountProviderKind::from_key(family)?;
                let pin = self.provider.account_pin(kind)?;
                SessionAccountInfo {
                    provider: family.to_string(),
                    label: Some(pin.label),
                    pinned: true,
                    is_default: false,
                    home: None,
                }
            }
            None => return None,
        };
        Some(crate::tui::info_widget::WindowAccount {
            label: info.label?,
            pinned: info.pinned,
            is_default: info.is_default,
        })
    }

    /// History is authoritative for the (possibly new) session. Old servers
    /// send nothing, which falls back to the stored default.
    pub(crate) fn replace_window_accounts(&mut self, accounts: Vec<SessionAccountInfo>) {
        self.window_accounts = accounts;
    }

    /// A new connection: requests sent on the old one will never be
    /// answered, and the bootstrap History is authoritative.
    pub(crate) fn reset_account_requests_for_new_connection(&mut self) {
        self.pending_account_requests.clear();
        self.usage_reset.remote_cli_accounts.clear();
    }

    /// Server says this window's account changed. A `reason` means the server
    /// moved it (failover, return home, removed account), so tell the user.
    pub(crate) fn handle_session_account_changed(
        &mut self,
        provider: String,
        label: Option<String>,
        pinned: bool,
        is_default: bool,
        reason: Option<String>,
    ) {
        let previous = self
            .window_accounts
            .iter()
            .find(|i| i.provider == provider)
            .and_then(|i| i.label.clone());
        self.set_window_account_from_info(&SessionAccountInfo {
            provider: provider.clone(),
            label: label.clone(),
            pinned,
            is_default,
            home: None,
        });
        crate::auth::AuthStatus::invalidate_cache();
        // The answer to this window's own request: its Done announces it.
        let requested_here = self.pending_account_requests.values().any(|request| {
            request.produces(&provider, label.as_deref(), pinned, reason.as_deref())
        });
        if requested_here {
            return;
        }
        // The server moved the window on its own (failover, return home).
        // Pin requests still in flight for this family may yet be applied
        // (a switch queued until the turn ends), so keep them live, but
        // their Done must only confirm what the window actually shows.
        for request in self.pending_account_requests.values_mut() {
            if request.scope() == Some((provider.as_str(), true))
                && !matches!(request, PendingAccountRequest::Overtaken(_))
            {
                let inner = std::mem::replace(request, PendingAccountRequest::Superseded);
                *request = PendingAccountRequest::Overtaken(Box::new(inner));
            }
        }
        if let Some(reason) = reason.filter(|r| !r.trim().is_empty()) {
            let to = label.as_deref().unwrap_or("the default account");
            let text = match previous.as_deref() {
                Some(from) if Some(from) != label.as_deref() => {
                    format!("⚡ This window moved from {from} to {to} ({reason})")
                }
                _ => format!("⚡ This window now uses {to} ({reason})"),
            };
            self.push_display_message(DisplayMessage::system(text));
        }
        if let Some(label) = &label {
            self.set_status_notice(format!("Account: {label}"));
        }
        if previous != label {
            self.resume_after_confirmed_account_change(Some(&provider));
        }
    }

    /// Credentials of `account_label` changed. Only relevant to this window
    /// when unscoped or when it is this window's own account.
    pub(super) fn credential_change_is_for_this_window(
        &self,
        provider: Option<&str>,
        account_label: Option<&str>,
    ) -> bool {
        let Some(changed) = account_label else {
            return true;
        };
        let family = provider
            .and_then(account_family)
            .or_else(|| AccountProviderKind::from_label(changed).map(AccountProviderKind::key));
        let Some(family) = family else {
            return true;
        };
        match self.window_account_label(family) {
            Some(mine) => mine == changed,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests;
