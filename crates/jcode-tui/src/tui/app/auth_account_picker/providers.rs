// Purpose: Construct scoped Claude Code instance and OpenAI login choices.
// Invariants: Keep the selected row tied to the current window account and preserve explicit switch targets.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker/credentials.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/tables.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/usage_overlay.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_account_picker/providers.rs
// └── crates/jcode-tui/src/tui/app/auth_account_picker.rs
use super::*;

impl App {
    /// Claude Code CLI instances from `[provider.claude_code]`: one row per
    /// instance with the email/plan Claude Code cached for its login. Enter
    /// pins the instance for this window; logins happen in a terminal.
    pub(super) fn build_claude_code_inline_account_picker(
        &self,
    ) -> (Vec<crate::tui::PickerEntry>, usize) {
        let family = super::window_account::CLAUDE_CODE_FAMILY;
        let instances = crate::auth::claude_code::instances();
        let active = self
            .window_account_label(family)
            .unwrap_or_else(crate::auth::claude_code::default_instance_id);
        let mut models = Vec::with_capacity(instances.len());
        let mut selected = 0usize;
        for instance in &instances {
            let is_active = instance.id == active;
            if is_active {
                selected = models.len();
            }
            let identity = crate::auth::claude_code::instance_identity(instance);
            let email = identity
                .as_ref()
                .and_then(|identity| identity.email.as_deref())
                .map(mask_email)
                .unwrap_or_else(|| "not signed in".to_string());
            let plan = identity
                .as_ref()
                .and_then(|identity| identity.plan.clone())
                .unwrap_or_else(|| "unknown".to_string());
            let home = instance
                .resolved_home()
                .map(|home| home.display().to_string())
                .unwrap_or_else(|| "default login".to_string());
            models.push(crate::tui::PickerEntry {
                name: format!("Claude Code · {}", instance.display_label()),
                options: vec![crate::tui::PickerOption {
                    provider: "Claude Code".to_string(),
                    api_method: self.account_row_badge(family, &instance.id).0.to_string(),
                    available: true,
                    detail: format!("{} - plan {} - {} - {}", email, plan, instance.id, home),
                    estimated_reference_cost_micros: None,
                }],
                action: crate::tui::PickerAction::Account(
                    crate::tui::AccountPickerAction::Switch {
                        provider_id: family.to_string(),
                        label: instance.id.clone(),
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
        (models, selected)
    }

    pub(super) fn build_openai_inline_account_picker(
        &self,
    ) -> (Vec<crate::tui::PickerEntry>, usize) {
        let accounts = crate::auth::codex::list_accounts().unwrap_or_default();
        let active_label = self
            .window_account_label("openai")
            .unwrap_or_else(crate::auth::codex::primary_account_label);
        let now_ms = chrono::Utc::now().timestamp_millis();

        let mut models = Vec::with_capacity(accounts.len() + 2);
        let mut selected = 0usize;

        for (index, account) in accounts.iter().enumerate() {
            let is_active = account.label == active_label;
            if is_active {
                selected = index;
            }
            let status = match account.expires_at {
                Some(expires_at) if expires_at > now_ms => "valid",
                Some(_) => "expired",
                None => "valid",
            };
            models.push(crate::tui::PickerEntry {
                name: account_picker_display_name(
                    "OpenAI",
                    &account.label,
                    accounts.len(),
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
            name: "new account".to_string(),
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

        let replace_target = accounts
            .iter()
            .find(|account| account.label == active_label)
            .map(|account| account.label.clone())
            .or_else(|| accounts.first().map(|account| account.label.clone()))
            .unwrap_or_else(crate::auth::codex::primary_account_label);
        models.push(crate::tui::PickerEntry {
            name: "replace account".to_string(),
            options: vec![crate::tui::PickerOption {
                provider: "OpenAI".to_string(),
                api_method: "replace".to_string(),
                available: !accounts.is_empty(),
                detail: if accounts.is_empty() {
                    "no saved accounts yet".to_string()
                } else {
                    format!(
                        "refresh {}",
                        crate::auth::account_store::provider_account_name(
                            "openai",
                            &replace_target
                        )
                    )
                },
                estimated_reference_cost_micros: None,
            }],
            action: crate::tui::PickerAction::Account(crate::tui::AccountPickerAction::Replace {
                provider_id: "openai".to_string(),
                label: replace_target,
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

        if accounts.is_empty() {
            selected = 0;
        }
        if !accounts.is_empty() {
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
