// Purpose: Describe pending credentials, command variants, Claude route snapshots and cancellable provider handoffs.
// Invariants: Redact approved Copilot credentials in debug output and prevent cancellation from undoing a claimed commit.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_copilot_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth/claude_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/external_import.rs
// ├── crates/jcode-tui/src/tui/app/auth/google_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/grok_build.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_detection.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_stale_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth/openai_oauth.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_command_unit_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/parser.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/ssh.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands/targets.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_management/actions.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_picker_workflow.rs
// ├── crates/jcode-tui/src/tui/app/auth_antigravity_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_provider_settings.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/debug_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/session_fields.rs
// ├── crates/jcode-tui/src/tui/app/tests/command_suggestions_cache.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_actions.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_496_input_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/login_and_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/login_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_activity.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// └── crates/jcode-tui/src/tui/app/window_fields.rs
use crate::auth::copilot::CopilotLogin;
use std::sync::atomic::Ordering;

#[derive(Default)]
pub(crate) struct Controls {
    pub(crate) revision: u64,
    pub(super) cancellations: std::collections::VecDeque<String>,
    pub(super) cancel_requests: std::collections::HashSet<u64>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Activation {
    CaptureQueued,
    ResumeQueued,
    Capturing(u64),
    Waiting,
    ApplyQueued,
    Applying(u64),
    HistoryQueued,
    History(u64),
    Confirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) credential: Option<jcode_provider_core::ResolvedCredential>,
    pub(super) pin: Option<jcode_provider_core::AccountPin>,
    pub(super) revision: u64,
}

pub(in crate::tui::app) struct ApprovedCopilotLogin {
    pub(super) login: CopilotLogin,
    pub(super) token: String,
    pub(super) username: String,
}

impl std::fmt::Debug for ApprovedCopilotLogin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ApprovedCopilotLogin([redacted])")
    }
}

impl PendingLogin {
    pub(super) fn cancel_copilot(&self) {
        if let Self::Copilot {
            cancelled,
            approved,
            ..
        } = self
        {
            cancelled.store(true, Ordering::Release);
            if let Ok(mut slot) = approved.lock() {
                *slot = None;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PendingLogin {
    /// Credentials are exchanging asynchronously. Keep input out of AI prompts/history.
    Exchanging { provider: String },
    /// SSH flow state and sensitive input are held separately, never in local auth.
    Remote,
    /// Choose Jcode's OAuth flow or Claude Code's CLI-managed sign-in.
    ClaudeMethodChoice,
    ClaudeCli {
        flow: std::sync::Arc<crate::auth::claude_cli_completion::LoginFlow>,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        activation: Activation,
        expected_override: Option<String>,
        expected_route: Route,
        captured_session: Option<String>,
        launched: bool,
    },
    /// Waiting for user to paste Claude OAuth code for a specific stored account
    ClaudeAccount {
        verifier: String,
        label: String,
        expected_existing: bool,
        expected_identity: Option<String>,
        replace: bool,
        attempt: std::sync::Arc<std::sync::atomic::AtomicU8>,
        redirect_uri: Option<String>,
    },
    /// Waiting for user to paste an OpenAI OAuth callback URL/query for a specific stored account.
    OpenAiAccount {
        verifier: String,
        label: String,
        expected_existing: bool,
        expected_identity: Option<String>,
        replace: bool,
        attempt: std::sync::Arc<std::sync::atomic::AtomicU8>,
        expected_state: String,
        redirect_uri: String,
        device_fallback_cancelled: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    },
    /// Waiting for user to paste a Gemini OAuth callback URL/query or auth code.
    Gemini {
        verifier: String,
        expected_state: Option<String>,
        redirect_uri: String,
    },
    /// Waiting for user to paste an Antigravity OAuth callback URL/query.
    Antigravity {
        verifier: String,
        expected_state: String,
        redirect_uri: String,
    },
    /// Official `agy acp --login` is running and waiting for the pasted code.
    AntigravityCli {
        input: std::sync::mpsc::Sender<String>,
    },
    /// Waiting for user to paste any API key (provider auto-detected from prefix).
    AutoApiKey,
    /// Waiting for user to disambiguate or name the provider for an already-pasted API key.
    ApiKeyChooseProvider {
        key: String,
        candidates: &'static [&'static str],
    },
    /// Waiting for user to paste an API key for an OpenAI-compatible provider.
    ApiKeyProfile {
        provider_id: String,
        provider: String,
        auth_method: String,
        docs_url: String,
        env_file: String,
        key_name: String,
        default_model: Option<String>,
        endpoint: Option<String>,
        api_key_optional: bool,
        openai_compatible_profile: Option<crate::provider_catalog::OpenAiCompatibleProfile>,
    },
    /// Waiting for the user to paste a custom OpenAI-compatible API base.
    OpenAiCompatibleApiBase {
        profile: crate::provider_catalog::OpenAiCompatibleProfile,
    },
    /// Waiting for user to paste a Cursor API key.
    CursorApiKey,
    /// GitHub Copilot device flow in progress (polling in background). Like
    /// Muse, the task only fills `approved`; the main thread persists it for
    /// this exact attempt, so `/cancel` can never be followed by a write.
    Copilot {
        attempt: String,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        approved: std::sync::Arc<std::sync::Mutex<Option<ApprovedCopilotLogin>>>,
    },
    /// Native Muse subscription device flow in progress (polling in background).
    ///
    /// The background task never persists credentials itself. It places
    /// approved credentials into `approved` only while `cancelled` is unset,
    /// then publishes a completion event. The main-thread
    /// `handle_login_completed` takes the credentials from the slot and saves
    /// them synchronously, so `/cancel` (which sets `cancelled` and drops the
    /// slot) can never be followed by a credential write. `attempt` is an
    /// opaque per-attempt id that scopes progress/completion events to the
    /// exact pending attempt across sessions sharing the global bus.
    MuseSubscription {
        attempt: String,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        approved: std::sync::Arc<std::sync::Mutex<Option<crate::auth::muse::MuseCredentials>>>,
    },
    /// Grok Build device/browser flow in progress via Jcode's managed backend.
    GrokBuild,
    /// Waiting for the user to choose which external auth sources to import.
    AutoImportSelection {
        candidates: Vec<crate::external_auth::ExternalAuthReviewCandidate>,
    },
    /// Waiting for Azure OpenAI endpoint.
    AzureEndpoint,
    /// Waiting for Azure OpenAI deployment/model name.
    AzureModel { endpoint: String },
    /// Waiting for Azure OpenAI auth method choice.
    AzureAuthChoice { endpoint: String, model: String },
    /// Waiting for Azure OpenAI API key.
    AzureApiKey { endpoint: String, model: String },
}

impl PendingLogin {
    pub(crate) fn cancel_saved_attempt(&self) -> bool {
        match self {
            Self::ClaudeAccount { attempt, .. } | Self::OpenAiAccount { attempt, .. } => loop {
                let state = attempt.load(Ordering::Acquire);
                match state {
                    0 | 4 => {
                        if attempt
                            .compare_exchange(state, 2, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                        {
                            break true;
                        }
                    }
                    1 => break false,
                    _ => break true,
                }
            },
            _ => true,
        }
    }

    pub(crate) fn is_exchanging(&self) -> bool {
        match self {
            Self::ClaudeAccount { attempt, .. } | Self::OpenAiAccount { attempt, .. } => {
                matches!(attempt.load(std::sync::atomic::Ordering::Acquire), 1 | 4)
            }
            _ => false,
        }
    }

    pub(crate) fn telemetry_context(&self) -> Option<(String, String)> {
        match self {
            Self::Exchanging { provider } => Some((provider.clone(), "oauth".to_string())),
            Self::Remote => None,
            Self::ClaudeMethodChoice => None,
            Self::ClaudeCli { .. } => Some(("claude".into(), "claude_code_cli".into())),
            Self::ClaudeAccount { .. } => Some(("claude".to_string(), "oauth".to_string())),
            Self::OpenAiAccount { .. } => Some(("openai".to_string(), "oauth".to_string())),
            Self::Gemini { .. } => Some(("gemini".to_string(), "oauth".to_string())),
            Self::Antigravity { .. } | Self::AntigravityCli { .. } => {
                Some(("antigravity".to_string(), "oauth".to_string()))
            }
            Self::AutoApiKey | Self::ApiKeyChooseProvider { .. } => {
                Some(("api-key".to_string(), "api_key".to_string()))
            }
            Self::ApiKeyProfile {
                provider_id,
                auth_method,
                ..
            } => Some((provider_id.clone(), auth_method.clone())),
            Self::OpenAiCompatibleApiBase { profile } => {
                let resolved = crate::provider_catalog::resolve_openai_compatible_profile(*profile);
                Some((
                    resolved.id,
                    if resolved.requires_api_key {
                        "api_key".to_string()
                    } else {
                        "local_endpoint".to_string()
                    },
                ))
            }
            Self::CursorApiKey => Some(("cursor".to_string(), "api_key".to_string())),
            Self::Copilot { .. } => Some(("copilot".to_string(), "device_code".to_string())),
            Self::MuseSubscription { .. } => {
                Some(("muse-subscription".to_string(), "device_code".to_string()))
            }
            Self::GrokBuild => Some(("grok-build".to_string(), "oauth".to_string())),
            Self::AutoImportSelection { .. } => None,
            Self::AzureEndpoint | Self::AzureModel { .. } | Self::AzureAuthChoice { .. } => {
                Some(("azure".to_string(), "hybrid".to_string()))
            }
            Self::AzureApiKey { .. } => Some(("azure".to_string(), "api_key".to_string())),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) enum PendingAccountInput {
    Rename {
        provider_id: String,
        label: String,
    },
    NewAccountLabel {
        provider_id: String,
        display_name: String,
    },
    CommandValue {
        prompt: String,
        command_prefix: String,
        empty_value: Option<String>,
        status_notice: String,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum AccountCommand {
    ChooseAddProvider,
    OpenOverlay {
        provider_filter: Option<String>,
    },
    Doctor {
        provider_id: Option<String>,
    },
    ShowSettings {
        provider_id: String,
    },
    Login {
        provider_id: String,
    },
    JcodeStatus,
    JcodeManage,
    JcodeLogout,
    Add {
        provider_id: String,
        label: Option<String>,
    },
    Replace {
        provider_id: String,
        label: String,
    },
    Reauthenticate {
        provider_id: String,
        label: String,
    },
    Rename {
        provider_id: String,
        label: String,
        new_label: Option<String>,
    },
    /// Pin THIS window to a stored account (`/accounts switch <label>`).
    UseInWindow {
        provider_id: String,
        label: String,
    },
    /// Change the default account for new and unpinned windows.
    SetDefault {
        provider_id: String,
        label: String,
    },
    /// Unpin this window (`None` = every provider) so it follows the default.
    Unpin {
        provider_id: Option<String>,
    },
    /// Per-window same-provider account failover.
    Failover(AccountFailoverMode),
    Remove {
        provider_id: String,
        label: String,
    },
    SetDefaultProvider(Option<String>),
    SetDefaultModel(Option<String>),
    SetOpenAiTransport(Option<String>),
    SetOpenAiEffort(Option<String>),
    SetOpenAiFast(bool),
    /// Opt in to ChatGPT `[web]` models (they start a private browser).
    SetChatGptWeb(bool),
    /// Run a saved Claude account through the Claude Code CLI, or not.
    SetClaudeCodeCli {
        label: String,
        enabled: bool,
    },
    SetCopilotPremium(Option<String>),
    SetOpenAiCompatApiBase(Option<String>),
    SetOpenAiCompatApiKeyName(Option<String>),
    SetOpenAiCompatEnvFile(Option<String>),
    SetOpenAiCompatDefaultModel(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountFailoverMode {
    On,
    Off,
    /// Clear the per-window override and use the config default.
    Default,
    Status,
}
