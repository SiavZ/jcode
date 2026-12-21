// Purpose: Resolve account scopes and construct configured credential entries and remote account lists.
// Invariants: Use only daemon-supplied inventory for remote switching and report unsupported remote management.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_add_replace.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/account_center.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// └── crates/jcode-tui/src/tui/app/inline_interactive/preview_request.rs
use super::*;

impl App {
    pub(crate) fn inline_account_picker_scope_key(
        &self,
        provider_filter: Option<&str>,
    ) -> Option<String> {
        if let Some(filter) = provider_filter {
            return match filter.to_ascii_lowercase().as_str() {
                "claude" | "anthropic" => Some("claude".to_string()),
                "openai" => Some("openai".to_string()),
                "claude-code" | "claude_code" => {
                    Some(super::window_account::CLAUDE_CODE_FAMILY.to_string())
                }
                _ => None,
            };
        }

        Some("all".to_string())
    }

    pub(crate) fn inline_account_picker_provider_id(
        &self,
        provider_filter: Option<&str>,
    ) -> Option<String> {
        match self
            .inline_account_picker_scope_key(provider_filter)?
            .as_str()
        {
            "claude" => Some("claude".to_string()),
            "openai" => Some("openai".to_string()),
            super::window_account::CLAUDE_CODE_FAMILY => {
                Some(super::window_account::CLAUDE_CODE_FAMILY.to_string())
            }
            _ => None,
        }
    }
}

impl App {
    pub(crate) fn remote_account_management_notice(&mut self) {
        self.push_display_message(DisplayMessage::system(
            "Remote accounts: only daemon-reported Claude/OpenAI OAuth account inventory and switching are supported here. Account creation/replacement/removal, diagnostics, provider settings and saved defaults must be managed directly on the remote host. For SSH login use /login <provider>. No local credentials or settings were accessed.",
        ));
    }
}

impl App {
    pub(crate) fn open_remote_account_picker(&mut self, provider_filter: Option<&str>) {
        self.account_picker_overlay = None;
        self.inline_interactive_state = None;
        let Some(scope) = self.inline_account_picker_scope_key(provider_filter) else {
            self.remote_account_management_notice();
            return;
        };
        let Some((claude, openai)) = crate::usage::remote_account_list() else {
            self.push_display_message(DisplayMessage::system(
                "Remote account inventory has not arrived. Retry /accounts after the daemon responds. No local accounts were read.",
            ));
            return;
        };
        let mut entries = Vec::new();
        for (provider_id, display, accounts) in
            [("claude", "Claude", claude), ("openai", "OpenAI", openai)]
        {
            if scope != "all" && scope != provider_id {
                continue;
            }
            for account in accounts {
                let mut entry = Self::account_credential_entry(
                    account_picker_display_name(
                        display,
                        &account.label,
                        2,
                        account.email.as_deref(),
                    ),
                    display.to_string(),
                    "remote OAuth".to_string(),
                    "Daemon-reported account. Enter requests a switch on the remote host."
                        .to_string(),
                    crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Switch {
                        provider_id: provider_id.to_string(),
                        label: account.label.clone(),
                    }),
                );
                entry.is_current = self.remote_provider_oauth_account_label.as_deref()
                    == Some(account.label.as_str())
                    && self.remote_resolved_credential
                        != Some(jcode_provider_core::ResolvedCredential::ApiKey)
                    && self
                        .remote_provider_name
                        .as_deref()
                        .and_then(jcode_provider_core::parse_provider_hint)
                        == jcode_provider_core::parse_provider_hint(provider_id);
                entries.push(entry);
            }
        }
        if entries.is_empty() {
            self.push_display_message(DisplayMessage::system(
                "The remote daemon reports no named OAuth accounts in this scope. API-key and other provider credentials are not included in this inventory. Manage accounts on the remote host, or use /login <provider> for SSH login.",
            ));
            return;
        }
        let selected = entries
            .iter()
            .position(|entry| entry.is_current)
            .unwrap_or(0);
        self.inline_view_state = None;
        self.inline_interactive_state = Some(crate::tui::InlineInteractiveState {
            effort_step: None,
            scoped_route_restore: Vec::new(),
            kind: crate::tui::PickerKind::Account,
            filtered: (0..entries.len()).collect(),
            entries,
            selected,
            column: 0,
            filter: String::new(),
            preview: false,
        });
        self.refresh_serverless_account_marker(true);
        self.input.clear();
        self.cursor_pos = 0;
        self.set_status_notice("Remote OAuth accounts: Enter requests switch, Esc closes. /accounts claude cli <label> on|off sets the transport on the remote host.");
    }
}

impl App {
    pub(super) fn account_credential_entry(
        name: String,
        provider: String,
        api_method: String,
        detail: String,
        action: crate::tui::PickerAction,
    ) -> crate::tui::PickerEntry {
        crate::tui::PickerEntry {
            name,
            options: vec![crate::tui::PickerOption {
                provider,
                api_method,
                available: true,
                detail,
                estimated_reference_cost_micros: None,
            }],
            action,
            selected_option: 0,
            is_current: false,
            is_default: false,
            is_favorite: false,
            recommended: false,
            recommendation_rank: usize::MAX,
            usage_score: 0,
            old: false,
            created_date: None,
            effort: None,
        }
    }
}

impl App {
    pub(super) fn append_configured_account_credentials(
        &self,
        entries: &mut Vec<crate::tui::PickerEntry>,
        scope: &str,
    ) {
        use crate::provider_catalog::LoginProviderTarget;

        let status = crate::auth::AuthStatus::check_fast();
        // Unlike /login, /account is an inventory, including manual/excluded
        // providers. Auto Import is a discovery action, not a saved credential.
        for &provider in crate::provider_catalog::login_providers() {
            if matches!(provider.target, LoginProviderTarget::AutoImport)
                || (scope == "claude"
                    && !matches!(provider.target, LoginProviderTarget::ClaudeApiKey))
                || (scope == "openai"
                    && !matches!(provider.target, LoginProviderTarget::OpenAiApiKey))
            {
                continue;
            }
            // Named OAuth accounts already have individual switch rows above.
            let has_named_accounts = match provider.target {
                LoginProviderTarget::Claude => !crate::auth::claude::list_accounts()
                    .unwrap_or_default()
                    .is_empty(),
                LoginProviderTarget::OpenAi => !crate::auth::codex::list_accounts()
                    .unwrap_or_default()
                    .is_empty(),
                _ => false,
            };
            let assessment = status.assessment_for_provider(provider);
            if has_named_accounts || !assessment.is_configured() {
                continue;
            }
            entries.push(Self::account_credential_entry(
                provider.display_name.to_string(),
                provider.auth_kind.label().to_string(),
                if assessment.is_available() {
                    "configured"
                } else {
                    "attention"
                }
                .to_string(),
                format!(
                    "{} · manage / refresh · {}",
                    assessment.method_detail, provider.menu_detail
                ),
                // Reuse /login's provider-specific refresh/setup handler. Never
                // copy credential values into display text or command strings.
                crate::tui::PickerAction::Login(provider),
            ));
        }
    }
}
