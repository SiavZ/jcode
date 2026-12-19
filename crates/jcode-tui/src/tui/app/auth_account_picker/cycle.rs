// Purpose: Cycle the window to the next or previous switchable OAuth account, locally or over a remote session.
// Invariants: Wrap cycling relative to the pending or active account and never treat an API-key credential as the current account.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/accounts.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
use super::*;

impl App {
    pub(crate) fn cycle_account(&mut self, forward: bool) {
        use crate::tui::{AccountPickerAction, PickerAction};
        let remote = self.is_remote || crate::tui::is_ssh_remote();
        let (accounts, current): (Vec<AccountPickerAction>, Option<usize>) = if remote {
            let Some((claude, openai)) = crate::usage::remote_account_list() else {
                self.set_status_notice("Remote account inventory has not arrived yet");
                return;
            };
            let accounts: Vec<_> = [("claude", claude), ("openai", openai)]
                .into_iter()
                .flat_map(|(provider, accounts)| {
                    accounts
                        .into_iter()
                        .map(move |account| AccountPickerAction::Switch {
                            provider_id: provider.to_string(),
                            label: account.label,
                        })
                })
                .collect();
            let current = accounts.iter().position(|action| {
                let AccountPickerAction::Switch { provider_id, label } = action else {
                    return false;
                };
                self.remote_provider_oauth_account_label.as_deref() == Some(label.as_str())
                    && self.remote_resolved_credential
                        != Some(jcode_provider_core::ResolvedCredential::ApiKey)
                    && self
                        .remote_provider_name
                        .as_deref()
                        .and_then(jcode_provider_core::parse_provider_hint)
                        == jcode_provider_core::parse_provider_hint(provider_id)
            });
            (accounts, current)
        } else {
            let (entries, _) = self.build_all_inline_account_picker();
            let provider = self.provider.name();
            let session_account = self.kv_cache_account();
            let mut accounts = Vec::new();
            let mut current = None;
            for entry in entries {
                if let PickerAction::Account(action @ AccountPickerAction::Switch { .. }) =
                    entry.action
                {
                    let AccountPickerAction::Switch {
                        ref provider_id,
                        ref label,
                    } = action
                    else {
                        unreachable!()
                    };
                    if session_account
                        .as_deref()
                        .map_or(entry.is_current, |active| active == label)
                        && jcode_provider_core::parse_provider_hint(provider)
                            == jcode_provider_core::parse_provider_hint(provider_id)
                        && self.provider.active_resolved_credential()
                            != Some(jcode_provider_core::ResolvedCredential::ApiKey)
                    {
                        current = Some(accounts.len());
                    }
                    accounts.push(action);
                }
            }
            (accounts, current)
        };
        // Keep repeated presses moving while a busy daemon is still applying
        // earlier requests. The visible header remains on confirmed identity.
        let current = self
            .pending_account_switch_target
            .as_ref()
            .and_then(|target| accounts.iter().position(|account| account == target))
            .or(current);
        let Some(index) = account_cycle_index(accounts.len(), current, forward) else {
            self.set_status_notice("No saved OAuth accounts to switch");
            return;
        };
        if current == Some(index) {
            self.set_status_notice("Only one saved OAuth account");
            return;
        }
        self.handle_account_picker_selection(accounts[index].clone());
    }
}

fn account_cycle_index(len: usize, current: Option<usize>, forward: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    Some(match current.filter(|index| *index < len) {
        Some(index) if forward => (index + 1) % len,
        Some(index) => (index + len - 1) % len,
        None if forward => 0,
        None => len - 1,
    })
}

#[cfg(test)]
mod account_cycle_tests {
    use super::account_cycle_index;

    #[test]
    fn cycles_in_both_directions_and_wraps() {
        assert_eq!(account_cycle_index(3, Some(0), true), Some(1));
        assert_eq!(account_cycle_index(3, Some(2), true), Some(0));
        assert_eq!(account_cycle_index(3, Some(1), false), Some(0));
        assert_eq!(account_cycle_index(3, Some(0), false), Some(2));
        assert_eq!(account_cycle_index(0, None, true), None);
        assert_eq!(account_cycle_index(1, Some(0), false), Some(0));
        assert_eq!(account_cycle_index(3, None, true), Some(0));
        assert_eq!(account_cycle_index(3, None, false), Some(2));
    }
}
