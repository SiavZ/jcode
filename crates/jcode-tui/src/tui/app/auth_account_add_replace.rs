// Purpose: Build the provider-filtered add-account menu with a return action.
// Invariants: Do not change existing credentials or initiate local management in an SSH session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui-account-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// └── crates/jcode-tui/src/tui/connection.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/accounts.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
use super::*;

impl App {
    pub(crate) fn open_account_add_replace_flow(&mut self, provider_filter: Option<&str>) {
        if crate::tui::is_ssh_remote() {
            self.remote_account_management_notice();
            return;
        }
        use crate::tui::account_picker::{AccountPicker, AccountPickerCommand, AccountPickerItem};

        let mut items = vec![AccountPickerItem::action(
            "account-flow",
            "Accounts",
            "Back to accounts",
            "Return to your saved accounts",
            AccountPickerCommand::OpenAccountCenter {
                provider_filter: provider_filter.map(str::to_owned),
            },
        )];
        for (id, name) in [("claude", "Claude"), ("openai", "OpenAI")] {
            if provider_filter
                .is_some_and(|filter| filter != id && !(id == "claude" && filter == "anthropic"))
            {
                continue;
            }
            items.push(AccountPickerItem::action(
                id,
                name,
                "Add new account",
                format!("Sign in to another {name} account. Existing saved accounts are kept."),
                AccountPickerCommand::SubmitInput(format!("/accounts {id} add")),
            ));
        }

        self.account_picker_overlay = Some(std::cell::RefCell::new(
            AccountPicker::new(" Add account ", items)
                .with_manager_scope(provider_filter.map(str::to_owned)),
        ));
        self.inline_interactive_state = None;
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice("Accounts: choose a provider for the new account");
    }
}
