// Purpose: Hold the login flags and check that they fit together.
// Invariants: Cancel needs a flow id and no other login action. A flow id is 1-64 safe ASCII characters.
// Outbound module/file tree:
// src/cli/login/options.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/login.rs
use super::*;

#[derive(Debug, Clone, Default)]
pub struct LoginOptions {
    pub copilot_enterprise_url: Option<String>,
    pub no_browser: bool,
    pub claude_code: bool,
    pub claude_code_completion: Option<PathBuf>,
    pub print_auth_url: bool,
    pub callback_url: Option<String>,
    pub auth_code: Option<String>,
    pub json: bool,
    pub complete: bool,
    pub flow_id: Option<String>,
    pub cancel: bool,
    pub no_validate: bool,
    /// Use the OpenAI device-code flow (enter a short code at
    /// auth.openai.com/codex/device) instead of a localhost callback.
    pub device_code: bool,
    pub google_access_tier: Option<auth::google::GmailAccessTier>,
    pub google_services: Option<Vec<auth::google::GoogleService>>,
    /// Run the guided Google Cloud OAuth client setup even when a client is saved.
    pub google_setup: bool,
    /// OAuth client JSON path (or `auto`) to stage until Google login succeeds.
    pub google_client_json: Option<String>,
    pub openai_compatible_api_base: Option<String>,
    pub openai_compatible_api_key: Option<String>,
    pub openai_compatible_api_key_env: Option<String>,
    pub openai_compatible_default_model: Option<String>,
    /// Bedrock region for non-interactive setup.
    pub region: Option<String>,
}

impl LoginOptions {
    pub(super) fn validate(&self) -> Result<()> {
        anyhow::ensure!(
            self.claude_code_completion.is_none() || (self.claude_code && !self.no_validate),
            "A Claude CLI completion receipt requires validated --claude-code login"
        );
        if let Some(flow_id) = &self.flow_id {
            parse_login_flow_id(flow_id).map_err(anyhow::Error::msg)?;
        }
        if self.cancel {
            anyhow::ensure!(self.flow_id.is_some(), "--cancel requires --flow-id.");
            anyhow::ensure!(
                !self.print_auth_url && !self.complete && !self.has_provided_input(),
                "--cancel cannot be combined with login begin or completion flags."
            );
        }
        Ok(())
    }

    pub(super) fn supplies_api_key(&self) -> bool {
        self.openai_compatible_api_key.is_some() || self.openai_compatible_api_key_env.is_some()
    }

    pub(super) fn has_provided_input(&self) -> bool {
        self.callback_url.is_some() || self.auth_code.is_some()
    }

    pub(super) fn resolve_provided_input(&self) -> Result<Option<ProvidedAuthInput>> {
        match (&self.callback_url, &self.auth_code) {
            (Some(_), Some(_)) => {
                anyhow::bail!("Specify only one of --callback-url or --auth-code.")
            }
            (Some(value), None) => Ok(Some(ProvidedAuthInput::CallbackUrl(resolve_auth_input(
                value,
            )?))),
            (None, Some(value)) => Ok(Some(ProvidedAuthInput::AuthCode(resolve_auth_input(
                value,
            )?))),
            (None, None) => Ok(None),
        }
    }

    pub(super) fn uses_scriptable_flow(&self) -> Result<bool> {
        Ok(self.print_auth_url
            || self.complete
            || self.has_provided_input()
            || self.flow_id.is_some()
            || self.cancel
            || self.device_code)
    }
}

pub(crate) fn parse_login_flow_id(value: &str) -> std::result::Result<String, String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err(
            "--flow-id must contain 1-64 ASCII letters, digits, underscores or hyphens.".into(),
        );
    }
    Ok(value.to_string())
}

#[derive(Debug, Clone)]
pub(super) enum ProvidedAuthInput {
    CallbackUrl(String),
    AuthCode(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoginFlowOutcome {
    Completed,
    Deferred,
}
