// Purpose: Collect the Azure endpoint, deployment and authentication method and save the selected configuration.
// Invariants: Retain the failing prompt on invalid input or save errors and report completion only after persistence.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/provider/activation.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth/azure.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// └── crates/jcode-tui/src/tui/app/auth/login_input.rs
use super::*;

impl App {
    pub(super) fn submit_azure_endpoint(&mut self, input: &str) {
        let endpoint_raw = input.trim();
        let Some(endpoint) = crate::auth::azure::normalize_endpoint(endpoint_raw) else {
            self.push_display_message(DisplayMessage::error(
                        "Invalid Azure OpenAI endpoint. Use https://<resource>.openai.azure.com or the full /openai/v1 URL."
                            .to_string(),
                    ));
            self.pending_login = Some(PendingLogin::AzureEndpoint);
            return;
        };
        self.push_display_message(DisplayMessage::system(
                    "Azure endpoint accepted. Now enter the Azure deployment/model name, for example gpt-4.1-nano."
                        .to_string(),
                ));
        self.set_status_notice("Login: Azure model...");
        self.pending_login = Some(PendingLogin::AzureModel { endpoint });
    }

    pub(super) fn submit_azure_model(&mut self, input: &str, endpoint: String) {
        let model = input.trim().to_string();
        if model.is_empty() {
            self.push_display_message(DisplayMessage::error(
                "Azure deployment/model name cannot be empty.".to_string(),
            ));
            self.pending_login = Some(PendingLogin::AzureModel { endpoint });
            return;
        }
        self.push_display_message(DisplayMessage::system(
            "Authentication method:\n\n\
                     1 Microsoft Entra ID via DefaultAzureCredential, for example az login\n\
                     2 Azure OpenAI API key\n\n\
                     Enter 1 or 2 [1]."
                .to_string(),
        ));
        self.set_status_notice("Login: Azure auth method...");
        self.pending_login = Some(PendingLogin::AzureAuthChoice { endpoint, model });
    }

    pub(super) fn submit_azure_auth(&mut self, input: &str, endpoint: String, model: String) {
        let choice = input.trim();
        let use_entra = match choice {
            "" | "1" => true,
            "2" => false,
            other if other.eq_ignore_ascii_case("entra") || other.eq_ignore_ascii_case("oauth") => {
                true
            }
            other if other.eq_ignore_ascii_case("key") || other.eq_ignore_ascii_case("api-key") => {
                false
            }
            _ => {
                self.push_display_message(DisplayMessage::error(
                    "Invalid auth choice. Enter 1 for Entra ID or 2 for API key.".to_string(),
                ));
                self.pending_login = Some(PendingLogin::AzureAuthChoice { endpoint, model });
                return;
            }
        };
        if use_entra {
            match Self::save_azure_config(&endpoint, &model, true, None) {
                Ok(()) => self.finish_azure_login(true),
                Err(err) => {
                    self.push_display_message(DisplayMessage::error(format!(
                        "Failed to save Azure OpenAI configuration: {}",
                        err
                    )));
                    self.pending_login = Some(PendingLogin::AzureAuthChoice { endpoint, model });
                }
            }
        } else {
            self.push_display_message(DisplayMessage::system(
                "Paste your Azure OpenAI API key, or type /cancel to abort.".to_string(),
            ));
            self.set_status_notice("Login: Azure API key...");
            self.pending_login = Some(PendingLogin::AzureApiKey { endpoint, model });
        }
    }

    pub(super) fn submit_azure_key(&mut self, input: &str, endpoint: String, model: String) {
        let key = input.trim().to_string();
        if key.is_empty() {
            self.push_display_message(DisplayMessage::error(
                "Azure OpenAI API key cannot be empty.".to_string(),
            ));
            self.pending_login = Some(PendingLogin::AzureApiKey { endpoint, model });
            return;
        }
        match Self::save_azure_config(&endpoint, &model, false, Some(&key)) {
            Ok(()) => self.finish_azure_login(false),
            Err(err) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Failed to save Azure OpenAI configuration: {}",
                    err
                )));
                self.pending_login = Some(PendingLogin::AzureApiKey { endpoint, model });
            }
        }
    }

    fn save_azure_config(
        endpoint: &str,
        model: &str,
        use_entra: bool,
        api_key: Option<&str>,
    ) -> anyhow::Result<()> {
        use crate::auth::azure;

        crate::provider_catalog::save_env_value_to_env_file(
            azure::ENDPOINT_ENV,
            azure::ENV_FILE,
            Some(endpoint),
        )?;
        crate::provider_catalog::save_env_value_to_env_file(
            azure::MODEL_ENV,
            azure::ENV_FILE,
            Some(model),
        )?;
        crate::provider_catalog::save_env_value_to_env_file(
            azure::USE_ENTRA_ENV,
            azure::ENV_FILE,
            Some(if use_entra { "1" } else { "0" }),
        )?;
        if let Some(api_key) = api_key {
            crate::provider_catalog::save_named_api_key(
                azure::ENV_FILE,
                azure::API_KEY_ENV,
                api_key,
            )?;
        }
        azure::apply_runtime_env()?;
        Ok(())
    }

    fn finish_azure_login(&mut self, use_entra: bool) {
        crate::auth::AuthStatus::invalidate_cache();
        if let Err(err) = crate::provider::activation::apply_azure_openai_runtime() {
            self.push_display_message(DisplayMessage::error(format!(
                "Failed to activate Azure OpenAI runtime: {}",
                err
            )));
            return;
        }
        crate::telemetry::record_auth_success(
            "azure",
            if use_entra { "entra_id" } else { "api_key" },
        );
        let auth_note = if use_entra {
            "Using Microsoft Entra ID through Azure DefaultAzureCredential. If you use Azure CLI auth, run az login and make sure the identity has the Cognitive Services OpenAI User role."
        } else {
            "Using the saved Azure OpenAI API key."
        };
        Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
            provider: "Azure OpenAI".to_string(),
            success: true,
            message: format!(
                "Azure OpenAI configuration saved.\n\n\
                 Stored at {}.\n\
                 {}\n\n\
                 Use /model after your Azure deployment exists. If the model list looks stale, run /refresh-model-list.",
                crate::storage::app_config_dir()
                    .expect("config directory resolved while saving Azure configuration")
                    .join(crate::auth::azure::ENV_FILE)
                    .display(),
                auth_note,
            ),
        }));
    }
}
