// Purpose: Construct agent targets and authentication provider menus.
// Invariants: Keep logout choices tied to available accounts and guard local actions over SSH.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/provider_scopes.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/inline_picker.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/inline_interactive/openers.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/commands/agents.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview_request.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01.rs
// └── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
use super::helpers::{
    agent_model_default_summary, agent_model_target_config_path, agent_model_target_label,
    agent_model_target_slug, load_agent_model_override,
};
use super::*;
use crate::tui::{
    AgentModelTarget, InlineInteractiveState, PickerAction, PickerEntry, PickerKind, PickerOption,
};

impl InlineInteractiveState {
    /// A loaded catalog with no models closes the picker. While it is loading
    /// there may be no current model to offer, even before applying a filter.
    pub(crate) fn is_loading_model_picker(&self) -> bool {
        self.kind == PickerKind::Model && self.entries.is_empty()
    }
}

impl App {
    pub(crate) fn open_agents_picker(&mut self) {
        if !self.is_remote
            && crate::tui::app::commands_dispatch::ssh_local_action_blocked(
                self,
                "Agent model configuration",
            )
        {
            return;
        }
        let mut models: Vec<PickerEntry> = [
            AgentModelTarget::Swarm,
            AgentModelTarget::Review,
            AgentModelTarget::Judge,
            AgentModelTarget::Memory,
            AgentModelTarget::Ambient,
        ]
        .into_iter()
        .map(|target| {
            let configured = if crate::tui::is_ssh_remote() {
                if self.agent_models_global_scope {
                    None
                } else {
                    self.session
                        .agent_model_overrides
                        .get(agent_model_target_slug(target))
                        .cloned()
                }
            } else if self.agent_models_global_scope {
                load_agent_model_override(target)
            } else {
                self.session.effective_agent_model(
                    agent_model_target_slug(target),
                    load_agent_model_override(target),
                )
            };
            let summary = configured
                .clone()
                .unwrap_or_else(|| agent_model_default_summary(target, self));
            PickerEntry {
                name: format!(
                    "{} [{}]",
                    agent_model_target_label(target),
                    if self.agent_models_global_scope {
                        "global"
                    } else {
                        "session"
                    }
                ),
                options: vec![PickerOption {
                    provider: summary,
                    api_method: agent_model_target_config_path(target).to_string(),
                    available: true,
                    detail: if target == AgentModelTarget::Swarm {
                        "/agents swarm · routing: /swarm-prompt".to_string()
                    } else if target == AgentModelTarget::Memory {
                        "/agents memory · extraction only, recall uses Jev".to_string()
                    } else {
                        format!("/agents {}", agent_model_target_slug(target))
                    },
                    estimated_reference_cost_micros: None,
                }],
                action: PickerAction::AgentTarget(target),
                selected_option: 0,
                is_current: false,
                is_default: configured.is_some(),
                is_favorite: false,
                recommended: false,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            }
        })
        .collect();

        models.push(super::super::agent_profiles::profile_entry(
            "Instruction profile [session]".into(),
            PickerAction::AgentProfiles,
            false,
            self.is_remote,
            "Additive Markdown instructions · choose explicitly · current session only",
        ));
        let count = models.len();

        self.inline_view_state = None;
        self.inline_interactive_state = Some(InlineInteractiveState {
            kind: PickerKind::Model,
            filtered: (0..count).collect(),
            entries: models,
            selected: 0,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        });
        self.input.clear();
        self.cursor_pos = 0;
    }

    pub(crate) fn open_login_picker_inline(&mut self) {
        self.open_auth_provider_picker_inline(false);
    }

    pub(crate) fn open_logout_picker_inline(&mut self) {
        self.open_auth_provider_picker_inline(true);
    }

    fn open_auth_provider_picker_inline(&mut self, logout: bool) {
        if crate::tui::app::commands_dispatch::ssh_local_action_blocked(
            self,
            "Local authentication",
        ) {
            return;
        }
        let status = crate::auth::AuthStatus::check_fast();
        let providers = crate::provider_catalog::tui_login_providers();
        let mut models = providers
            .into_iter()
            .filter(|provider| {
                // Logging out of the auto-import descriptor is meaningless: there is
                // no saved session for it, only detected external logins.
                !(logout
                    && matches!(
                        provider.target,
                        crate::provider_catalog::LoginProviderTarget::AutoImport
                    ))
            })
            .map(|provider| {
                let assessment = status.assessment_for_provider(provider);
                let auth_state = assessment.state;
                let state_label = match auth_state {
                    crate::auth::AuthState::Available => {
                        if matches!(
                            provider.target,
                            crate::provider_catalog::LoginProviderTarget::AutoImport
                        ) {
                            "detected"
                        } else {
                            "configured"
                        }
                    }
                    crate::auth::AuthState::Expired => "attention",
                    crate::auth::AuthState::NotConfigured => "setup",
                };
                let provider_label = if matches!(
                    provider.target,
                    crate::provider_catalog::LoginProviderTarget::AutoImport
                ) {
                    "import"
                } else {
                    provider.auth_kind.label()
                };
                PickerEntry {
                    name: provider.display_name.to_string(),
                    options: vec![PickerOption {
                        provider: provider_label.to_string(),
                        api_method: state_label.to_string(),
                        available: true,
                        detail: format!("{} · {}", assessment.method_detail, provider.menu_detail),
                        estimated_reference_cost_micros: None,
                    }],
                    action: if logout {
                        PickerAction::Logout(provider)
                    } else {
                        PickerAction::Login(provider)
                    },
                    selected_option: 0,
                    is_current: auth_state == crate::auth::AuthState::Available,
                    is_default: false,
                    is_favorite: false,
                    recommended: provider.recommended,
                    recommendation_rank: usize::MAX,
                    usage_score: 0,
                    old: false,
                    created_date: None,
                    effort: None,
                }
            })
            .collect::<Vec<_>>();

        if !logout {
            let saved_entries =
                super::super::auth_account_picker_saved_accounts::saved_login_picker_entries(
                    self.provider.name(),
                    self.provider.oauth_account_label().as_deref(),
                );
            let auto_api_key_entry = PickerEntry {
                name: "Paste an API key".to_string(),
                options: vec![PickerOption {
                    provider: "auto-detect".to_string(),
                    api_method: "API key".to_string(),
                    available: true,
                    detail: "Auto-detects Anthropic, OpenAI, OpenRouter, Gemini, xAI, Groq, Hugging Face & more".to_string(),
                    estimated_reference_cost_micros: None,
                }],
                action: PickerAction::AutoApiKey,
                selected_option: 0,
                is_current: false,
                is_default: false,
                is_favorite: false,
                recommended: true,
                recommendation_rank: usize::MAX,
                usage_score: 0,
                old: false,
                created_date: None,
                effort: None,
            };

            let mut starter_entries = Vec::new();
            let mut configured_hidden_entries = Vec::new();
            let mut unconfigured_hidden_entries = Vec::new();
            let mut openai_entry = None;
            let mut claude_entry = None;
            let mut gemini_entry = None;
            let mut auto_import_entry = None;

            for entry in models {
                match entry.action {
                    PickerAction::Login(provider) => match provider.target {
                        crate::provider_catalog::LoginProviderTarget::OpenAi => {
                            openai_entry = Some(entry);
                        }
                        crate::provider_catalog::LoginProviderTarget::Claude => {
                            claude_entry = Some(entry);
                        }
                        crate::provider_catalog::LoginProviderTarget::Antigravity
                        | crate::provider_catalog::LoginProviderTarget::Gemini => {
                            if gemini_entry.is_none() {
                                gemini_entry = Some(entry);
                            } else {
                                unconfigured_hidden_entries.push(entry);
                            }
                        }
                        crate::provider_catalog::LoginProviderTarget::AutoImport => {
                            auto_import_entry = Some(entry);
                        }
                        _ => {
                            let is_configured_or_attention = entry.is_current
                                || entry
                                    .options
                                    .first()
                                    .is_some_and(|opt| opt.api_method == "attention");
                            if is_configured_or_attention {
                                configured_hidden_entries.push(entry);
                            } else {
                                unconfigured_hidden_entries.push(entry);
                            }
                        }
                    },
                    _ => configured_hidden_entries.push(entry),
                }
            }

            if let Some(entry) = openai_entry {
                starter_entries.push(entry);
            }
            if let Some(entry) = claude_entry {
                starter_entries.push(entry);
            }
            if let Some(entry) = gemini_entry {
                starter_entries.push(entry);
            }
            starter_entries.push(auto_api_key_entry);
            if let Some(entry) = auto_import_entry {
                starter_entries.push(entry);
            }

            let mut hidden_entries = saved_entries;
            hidden_entries.extend(configured_hidden_entries);
            hidden_entries.extend(unconfigured_hidden_entries);

            if !hidden_entries.is_empty() {
                let hidden_count = hidden_entries.len();
                starter_entries.push(PickerEntry {
                    name: format!("More providers ({})…", hidden_count),
                    options: vec![PickerOption {
                        provider: "all".to_string(),
                        api_method: "expand".to_string(),
                        available: true,
                        detail: "OpenRouter, Ollama, DeepSeek, Groq, Bedrock, Custom · or type to filter".to_string(),
                        estimated_reference_cost_micros: None,
                    }],
                    action: PickerAction::ExpandLoginProviders,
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
            }

            starter_entries.extend(hidden_entries);
            models = starter_entries;
        }

        if logout {
            // Prepend a synthetic "All providers" entry that logs out everywhere.
            models.insert(
                0,
                PickerEntry {
                    name: "All providers".to_string(),
                    options: vec![PickerOption {
                        provider: "all".to_string(),
                        api_method: "logout".to_string(),
                        available: true,
                        detail: "Log out of every provider with a saved session".to_string(),
                        estimated_reference_cost_micros: None,
                    }],
                    action: PickerAction::LogoutAll,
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
                },
            );
        }

        self.inline_view_state = None;
        let mut picker = InlineInteractiveState {
            kind: PickerKind::Login,
            filtered: (0..models.len()).collect(),
            entries: models,
            selected: 0,
            column: 0,
            filter: String::new(),
            preview: false,
            scoped_route_restore: Vec::new(),
            effort_step: None,
        };
        Self::apply_inline_interactive_filter(&mut picker);
        self.inline_interactive_state = Some(picker);
        self.input.clear();
        self.cursor_pos = 0;
    }
}
