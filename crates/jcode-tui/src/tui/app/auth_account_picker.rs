// Purpose: Open the requested account scope and refresh account usage in the picker.
// Invariants: Preserve selection while refreshing metadata.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_inline_claude.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_workflow.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_usage.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app_helpers_01.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_request.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/remote_account_switch_tests.rs
// └── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/usage_details.rs
#[path = "auth_account_picker/account_center.rs"]
mod account_center;
#[path = "auth_account_picker_input.rs"]
mod input;

#[path = "auth_account_add_replace.rs"]
mod add_replace;
#[path = "auth_account_picker_inline_claude.rs"]
mod inline_claude;
#[path = "auth_account_picker_workflow.rs"]
mod workflow;

use super::auth_account_picker_saved_accounts::{
    account_picker_display_name, anthropic_account_use,
};
use super::*;
#[path = "auth_account_picker/actions.rs"]
mod actions;
#[path = "auth_account_picker/combined.rs"]
mod combined;
#[path = "auth_account_picker/credentials.rs"]
mod credentials;
#[path = "auth_account_picker/cycle.rs"]
mod cycle;
#[path = "auth_account_picker/providers.rs"]
mod providers;

impl App {
    pub(crate) fn poll_account_picker_usage(&mut self) -> bool {
        let Some(picker) = self.account_picker_overlay.as_ref() else {
            return false;
        };
        if !super::auth_account_picker_saved_accounts::poll_account_usage_refresh() {
            return false;
        }
        picker.borrow_mut().update_account_details(
            super::auth_account_picker_saved_accounts::decorate_account_usage_items,
        );
        true
    }

    pub(crate) fn open_account_picker(&mut self, provider_filter: Option<&str>) {
        if crate::tui::is_ssh_remote() {
            self.open_remote_account_picker(provider_filter);
            return;
        }
        let Some(scope_key) = self.inline_account_picker_scope_key(provider_filter) else {
            if let Some(provider_id) = provider_filter {
                self.push_display_message(DisplayMessage::system(format!(
                    "Inline /accounts picker is only available for Claude and OpenAI accounts. Use /accounts {} settings for provider details.",
                    provider_id
                )));
            } else {
                self.push_display_message(DisplayMessage::system(
                    "Inline /accounts picker is available for Claude and OpenAI accounts. Use /accounts claude or /accounts openai to choose explicitly.".to_string(),
                ));
            }
            self.set_status_notice("Account picker unavailable");
            return;
        };

        let current_provider = if self.is_remote {
            self.remote_provider_name.clone().unwrap_or_default()
        } else {
            self.provider.name().to_string()
        };
        let current_is_claude_code = super::window_account::account_family(&current_provider)
            == Some(super::window_account::CLAUDE_CODE_FAMILY);
        let include_claude_code =
            current_is_claude_code || !crate::auth::claude_code::settings().instances.is_empty();
        let provider_label = match scope_key.as_str() {
            "all" if include_claude_code => "Claude + OpenAI + Claude Code",
            "all" => "Claude + OpenAI",
            "claude" => "Claude",
            "openai" => "OpenAI",
            super::window_account::CLAUDE_CODE_FAMILY => "Claude Code",
            _ => scope_key.as_str(),
        };

        let (mut models, mut selected) = match scope_key.as_str() {
            "all" => {
                let (mut models, mut selected) = self.build_all_inline_account_picker();
                // Include the implicit instance when this window uses Claude
                // Code, and focus its current instance instead of another family.
                if !include_claude_code {
                    (models, selected)
                } else {
                    let (cc, cc_selected) = self.build_claude_code_inline_account_picker();
                    if current_is_claude_code && !cc.is_empty() {
                        selected = models.len() + cc_selected;
                    }
                    models.extend(cc);
                    (models, selected)
                }
            }
            "claude" => self.build_claude_inline_account_picker(),
            "openai" => self.build_openai_inline_account_picker(),
            super::window_account::CLAUDE_CODE_FAMILY => {
                self.build_claude_code_inline_account_picker()
            }
            _ => unreachable!(),
        };
        let mut configured = Vec::new();
        self.append_configured_account_credentials(&mut configured, &scope_key);
        let management_start = models
            .iter()
            .position(|entry| {
                !matches!(
                    entry.action,
                    crate::tui::PickerAction::Account(
                        crate::tui::AccountPickerAction::Switch { .. }
                    )
                )
            })
            .unwrap_or(models.len());
        models.splice(management_start..management_start, configured);
        let current_name = if self.is_remote {
            self.remote_provider_name.clone().unwrap_or_default()
        } else {
            self.provider.display_name()
        };
        let credential = if self.is_remote {
            self.remote_resolved_credential
        } else {
            self.provider.active_resolved_credential()
        };
        let pool = crate::auth::account_pool::AccountPool::load();
        let claude_code_instance = self
            .window_account_label(super::window_account::CLAUDE_CODE_FAMILY)
            .unwrap_or_else(crate::auth::claude_code::default_instance_id);
        let session_account = self.kv_cache_account();
        for (index, entry) in models.iter_mut().enumerate() {
            if let Some(key) = entry.account_pool_key() {
                entry.recommendation_rank = pool.priority(&key) as usize;
                if let Some(plan) = crate::auth::account_pool::subscription_label(&key) {
                    entry.name.push_str(&format!(" · {}", plan));
                } else if key.contains(':') || matches!(key.as_str(), "claude" | "openai") {
                    entry.name.push_str(" · unknown plan");
                }
            }
            match &entry.action {
                crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
                    provider_id,
                    label,
                }) => {
                    if provider_id == "claude-code" {
                        entry.is_current = current_is_claude_code && label == &claude_code_instance;
                    } else {
                        if let Some(current) = session_account.as_deref() {
                            entry.is_current = current == label;
                        }
                        entry.is_current &= jcode_provider_core::parse_provider_hint(&current_name)
                            == jcode_provider_core::parse_provider_hint(provider_id)
                            && credential != Some(jcode_provider_core::ResolvedCredential::ApiKey);
                    }
                }
                crate::tui::PickerAction::Login(provider) => {
                    use crate::provider_catalog::LoginProviderTarget;
                    entry.is_current = match provider.target {
                        LoginProviderTarget::ClaudeApiKey => {
                            jcode_provider_core::parse_provider_hint(&current_name)
                                == Some(jcode_provider_core::ActiveProvider::Claude)
                                && credential
                                    == Some(jcode_provider_core::ResolvedCredential::ApiKey)
                        }
                        LoginProviderTarget::OpenAiApiKey => {
                            jcode_provider_core::parse_provider_hint(&current_name)
                                == Some(jcode_provider_core::ActiveProvider::OpenAI)
                                && credential
                                    == Some(jcode_provider_core::ResolvedCredential::ApiKey)
                        }
                        LoginProviderTarget::Claude | LoginProviderTarget::OpenAi => {
                            (current_name.eq_ignore_ascii_case(provider.display_name)
                                || current_name.eq_ignore_ascii_case(provider.id))
                                && credential
                                    != Some(jcode_provider_core::ResolvedCredential::ApiKey)
                        }
                        _ => {
                            current_name.eq_ignore_ascii_case(provider.display_name)
                                || current_name.eq_ignore_ascii_case(provider.id)
                        }
                    };
                }
                _ => {}
            }
            if entry.is_current {
                selected = index;
            }
        }

        if let Some(index) = models.iter().position(|entry| {
            entry.is_current
                && matches!(
                    entry.action,
                    crate::tui::PickerAction::Account(
                        crate::tui::AccountPickerAction::Switch { .. }
                    )
                )
        }) {
            selected = index;
        }
        self.inline_view_state = None;
        self.inline_interactive_state = Some(crate::tui::InlineInteractiveState {
            kind: crate::tui::PickerKind::Account,
            filtered: (0..models.len()).collect(),
            entries: models,
            selected,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        });
        self.refresh_serverless_account_marker(true);
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice(format!(
            "Account → {} (Enter: use in this window · Ctrl+D: make default)",
            provider_label
        ));
    }
}
