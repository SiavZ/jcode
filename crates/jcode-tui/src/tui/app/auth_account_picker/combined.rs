// Purpose: Assemble Claude and OpenAI logins and account actions for the combined inline picker.
// Invariants: Keep active account selection and underlying provider labels aligned with the visible rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/combined.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker.rs
// └── crates/jcode-tui/src/tui/app/auth_account_picker/cycle.rs
use super::*;

impl App {
    pub(super) fn build_all_inline_account_picker(&self) -> (Vec<crate::tui::PickerEntry>, usize) {
        let claude_accounts = crate::auth::claude::list_accounts().unwrap_or_default();
        let openai_accounts = crate::auth::codex::list_accounts().unwrap_or_default();
        // "Active" here means the account THIS window uses.
        let claude_active = self
            .window_account_label("claude")
            .unwrap_or_else(crate::auth::claude::primary_account_label);
        let openai_active = self
            .window_account_label("openai")
            .unwrap_or_else(crate::auth::codex::primary_account_label);
        let now_ms = chrono::Utc::now().timestamp_millis();
        let current_provider = if self.is_remote {
            self.remote_provider_name.clone()
        } else {
            Some(self.provider.name().to_string())
        }
        .unwrap_or_default()
        .to_ascii_lowercase();

        let mut models = Vec::with_capacity(claude_accounts.len() + openai_accounts.len() + 4);
        let mut selected = 0usize;

        for account in &claude_accounts {
            let is_active = account.label == claude_active;
            let status = if account.expires > now_ms {
                "valid"
            } else {
                "expired"
            };
            let plan = account.subscription_type.as_deref().unwrap_or("unknown");
            let idx = models.len();
            if is_active
                && (current_provider.contains("claude") || current_provider.contains("anthropic"))
            {
                selected = idx;
            }
            models.push(crate::tui::PickerEntry {
                name: account_picker_display_name(
                    "Claude",
                    &account.label,
                    claude_accounts.len(),
                    account.email.as_deref(),
                ),
                options: vec![crate::tui::PickerOption {
                    provider: "Claude".to_string(),
                    api_method: self
                        .account_row_badge("claude", &account.label)
                        .0
                        .to_string(),
                    available: true,
                    detail: format!(
                        "{} - {} - plan {}",
                        anthropic_account_use(account.subscription_type.as_deref()),
                        status,
                        plan
                    ),
                    estimated_reference_cost_micros: None,
                }],
                action: crate::tui::PickerAction::Account(
                    crate::tui::AccountPickerAction::Switch {
                        provider_id: "claude".to_string(),
                        label: account.label.clone(),
                    },
                ),
                selected_option: 0,
                is_current: is_active,
                is_default: false,
                is_favorite: false,
                recommended: false,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            });
        }

        for account in &openai_accounts {
            let is_active = account.label == openai_active;
            let status = match account.expires_at {
                Some(expires_at) if expires_at > now_ms => "valid",
                Some(_) => "expired",
                None => "valid",
            };
            let idx = models.len();
            if is_active && current_provider.contains("openai") {
                selected = idx;
            }
            models.push(crate::tui::PickerEntry {
                name: account_picker_display_name(
                    "OpenAI",
                    &account.label,
                    openai_accounts.len(),
                    account.email.as_deref(),
                ),
                options: vec![crate::tui::PickerOption {
                    provider: "OpenAI".to_string(),
                    api_method: self
                        .account_row_badge("openai", &account.label)
                        .0
                        .to_string(),
                    available: true,
                    detail: status.to_string(),
                    estimated_reference_cost_micros: None,
                }],
                action: crate::tui::PickerAction::Account(
                    crate::tui::AccountPickerAction::Switch {
                        provider_id: "openai".to_string(),
                        label: account.label.clone(),
                    },
                ),
                selected_option: 0,
                is_current: is_active,
                is_default: false,
                is_favorite: false,
                recommended: false,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            });
        }

        models.push(crate::tui::PickerEntry {
            name: "new Claude account".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "Claude".to_string(),
                api_method: "new".to_string(),
                available: true,
                detail: "Create a new login".to_string(),
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Add {
                provider_id: "claude".to_string(),
            }),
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
        });

        models.push(crate::tui::PickerEntry {
            name: "new OpenAI account".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "OpenAI".to_string(),
                api_method: "new".to_string(),
                available: true,
                detail: "Create a new login".to_string(),
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Add {
                provider_id: "openai".to_string(),
            }),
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
        });

        let replace_claude = claude_accounts
            .iter()
            .find(|account| account.label == claude_active)
            .map(|account| account.label.clone())
            .or_else(|| claude_accounts.first().map(|account| account.label.clone()))
            .unwrap_or_else(crate::auth::claude::primary_account_label);
        models.push(crate::tui::PickerEntry {
            name: "replace Claude account".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "Claude".to_string(),
                api_method: "replace".to_string(),
                available: !claude_accounts.is_empty(),
                detail: if claude_accounts.is_empty() {
                    "no saved accounts yet".to_string()
                } else {
                    format!(
                        "refresh {}",
                        crate::auth::account_store::provider_account_name(
                            "claude",
                            &replace_claude
                        )
                    )
                },
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace {
                provider_id: "claude".to_string(),
                label: replace_claude,
            }),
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
        });

        let replace_openai = openai_accounts
            .iter()
            .find(|account| account.label == openai_active)
            .map(|account| account.label.clone())
            .or_else(|| openai_accounts.first().map(|account| account.label.clone()))
            .unwrap_or_else(crate::auth::codex::primary_account_label);
        models.push(crate::tui::PickerEntry {
            name: "replace OpenAI account".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "OpenAI".to_string(),
                api_method: "replace".to_string(),
                available: !openai_accounts.is_empty(),
                detail: if openai_accounts.is_empty() {
                    "no saved accounts yet".to_string()
                } else {
                    format!(
                        "refresh {}",
                        crate::auth::account_store::provider_account_name(
                            "openai",
                            &replace_openai
                        )
                    )
                },
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace {
                provider_id: "openai".to_string(),
                label: replace_openai,
            }),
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
        });

        if models.is_empty() {
            selected = 0;
        }
        if !openai_accounts.is_empty() {
            models.push(Self::account_credential_entry(
                "OpenAI usage details".to_string(),
                "OpenAI".to_string(),
                "usage".to_string(),
                "Today / lifetime API-equivalent cost and tokens by account".to_string(),
                crate::tui::PickerAction::Usage {
                    id: "openai-oauth-accounts".to_string(),
                    title: "ChatGPT OAuth account usage".to_string(),
                    subtitle: "Today / lifetime API-equivalent estimates, not a bill".to_string(),
                    status: crate::tui::usage_overlay::UsageOverlayStatus::Info,
                    detail_lines: self
                        .render_openai_accounts_markdown()
                        .lines()
                        .map(str::to_string)
                        .collect(),
                },
            ));
        }
        (models, selected)
    }
}
