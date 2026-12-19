// Purpose: Prepare named, automatically detected, compatible, Azure and Cursor credential prompts.
// Invariants: Carry the provider-specific storage and endpoint settings through to submission and distinguish optional keys.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_account_commands.rs
// └── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
use super::*;

impl App {
    pub(super) fn start_openrouter_login(&mut self) {
        self.start_api_key_login(
            "OpenRouter",
            "https://openrouter.ai/keys",
            "openrouter.env",
            "OPENROUTER_API_KEY",
            None,
            None,
            false,
            None,
        );
    }

    pub(super) fn start_bedrock_login(&mut self) {
        self.start_api_key_login(
            "AWS Bedrock",
            "https://console.aws.amazon.com/bedrock/home#/api-keys",
            crate::provider::bedrock::ENV_FILE,
            crate::provider::bedrock::API_KEY_ENV,
            Some("us.amazon.nova-micro-v1:0"),
            Some(
                "Region: us-east-2 (default for TUI onboarding; use CLI login for another region)",
            ),
            false,
            None,
        );
    }

    pub(super) fn start_openai_api_key_login(&mut self) {
        self.start_api_key_login(
            "OpenAI API",
            "https://platform.openai.com/api-keys",
            "openai.env",
            "OPENAI_API_KEY",
            None,
            Some("https://api.openai.com/v1"),
            false,
            None,
        );
    }

    pub(super) fn start_anthropic_api_key_login(&mut self) {
        self.start_api_key_login(
            "Anthropic API",
            "https://console.anthropic.com/settings/keys",
            "anthropic.env",
            "ANTHROPIC_API_KEY",
            None,
            Some("https://api.anthropic.com"),
            false,
            None,
        );
    }

    pub(super) fn start_openai_compatible_profile_login(
        &mut self,
        profile: crate::provider_catalog::OpenAiCompatibleProfile,
    ) {
        if profile.id == crate::provider_catalog::OPENAI_COMPAT_PROFILE.id {
            let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
            self.push_display_message(DisplayMessage::system(format!(
                "{} Endpoint\n\n\
                 Setup docs: {}\n\
                 Current API base: {}\n\n\
                 Paste the API base below. Press Enter to keep the current value, or type /cancel to abort.",
                resolved.display_name, resolved.setup_url, resolved.api_base
            )));
            self.set_status_notice("Login: API base...");
            self.pending_login = Some(PendingLogin::OpenAiCompatibleApiBase { profile });
            return;
        }

        self.start_openai_compatible_key_login(profile);
    }

    pub(super) fn start_openai_compatible_key_login(
        &mut self,
        profile: crate::provider_catalog::OpenAiCompatibleProfile,
    ) {
        let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
        self.start_api_key_login(
            &resolved.display_name,
            &resolved.setup_url,
            &resolved.env_file,
            &resolved.api_key_env,
            resolved.default_model.as_deref(),
            Some(&resolved.api_base),
            !resolved.requires_api_key,
            Some(profile),
        );
    }

    pub(in crate::tui::app) fn start_auto_api_key_login(&mut self) {
        self.push_display_message(DisplayMessage::system(
            "Paste an API key\n\n\
             Provider is detected automatically for Anthropic, OpenAI, OpenRouter, Gemini, xAI, Groq, Hugging Face, Cerebras, Fireworks, Perplexity, Together, NVIDIA NIM, Bedrock, and more.\n\n\
             Paste your key below, or /cancel."
                .to_string(),
        ));
        self.set_status_notice("Login: paste any API key...");
        self.begin_pending_login(PendingLogin::AutoApiKey);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "API-key login setup passes provider-specific metadata assembled at call sites"
    )]
    fn start_api_key_login(
        &mut self,
        provider: &str,
        docs_url: &str,
        env_file: &str,
        key_name: &str,
        default_model: Option<&str>,
        endpoint: Option<&str>,
        api_key_optional: bool,
        openai_compatible_profile: Option<crate::provider_catalog::OpenAiCompatibleProfile>,
    ) {
        let heading = if api_key_optional {
            format!("{provider} (Local Endpoint)")
        } else if provider.ends_with("API Key") {
            provider.to_string()
        } else if provider.ends_with("API") {
            format!("{provider} Key")
        } else {
            format!("{provider} API Key")
        };
        let mut lines = vec![heading, String::new()];
        if api_key_optional && let Some(endpoint) = endpoint {
            lines.push(format!("Endpoint: {endpoint}"));
        }
        if !docs_url.is_empty() && !docs_url.contains("#openai-compatible-providers") {
            lines.push(format!("Get a key: {docs_url}"));
        }
        if let Some(model) = default_model {
            lines.push(format!("Default model: {model}"));
        }
        if lines.len() > 2 {
            lines.push(String::new());
        }
        lines.push(if api_key_optional {
            "Paste a key if your endpoint requires one, press Enter to skip, or /cancel."
                .to_string()
        } else {
            "Paste your API key below, or /cancel.".to_string()
        });
        self.push_display_message(DisplayMessage::system(lines.join("\n")));
        self.set_status_notice(if api_key_optional {
            "Login: optional key..."
        } else {
            "Login: paste key..."
        });
        let provider_id = openai_compatible_profile
            .map(|profile| profile.id.to_string())
            .unwrap_or_else(|| match key_name {
                crate::subscription_catalog::JCODE_API_KEY_ENV => "jcode".to_string(),
                "OPENROUTER_API_KEY" => "openrouter".to_string(),
                _ => provider.to_ascii_lowercase().replace(' ', "-"),
            });
        let auth_method = if api_key_optional {
            "local_endpoint"
        } else {
            "api_key"
        };
        self.begin_pending_login(PendingLogin::ApiKeyProfile {
            provider_id,
            provider: provider.to_string(),
            auth_method: auth_method.to_string(),
            docs_url: docs_url.to_string(),
            env_file: env_file.to_string(),
            key_name: key_name.to_string(),
            default_model: default_model.map(|m| m.to_string()),
            endpoint: endpoint.map(|value| value.to_string()),
            api_key_optional,
            openai_compatible_profile,
        });
    }

    pub(super) fn start_azure_login(&mut self) {
        self.push_display_message(DisplayMessage::system(
            "Azure OpenAI Login\n\n\
             jcode uses Azure OpenAI's /openai/v1 API with either Microsoft Entra ID or an API key.\n\n\
             Enter your Azure OpenAI endpoint, for example https://your-resource.openai.azure.com, or type /cancel to abort."
                .to_string(),
        ));
        self.set_status_notice("Login: Azure endpoint...");
        self.begin_pending_login(PendingLogin::AzureEndpoint);
    }

    pub(super) fn start_cursor_login(&mut self) {
        crate::telemetry::record_auth_started("cursor", "api_key");

        self.push_display_message(DisplayMessage::system(
            "Cursor API Key\n\n\
             Get your API key from: https://cursor.com/settings\n\
             (Dashboard > Integrations > User API Keys)\n\n\
             jcode will save it securely and use the native Cursor HTTPS transport.\n\n\
             Paste your API key below, or type /cancel to abort."
                .to_string(),
        ));
        self.set_status_notice("Login: paste cursor key...");
        self.begin_pending_login(PendingLogin::CursorApiKey);
    }
}
