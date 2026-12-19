// Purpose: Build GitHub public and Enterprise OAuth, token, REST and inference endpoints for one hostname.
// Invariants: Accept only validated HTTPS DNS hosts and use the correct REST origin for each deployment.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints_tests.rs
// ├── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
// ├── crates/jcode-base/src/auth/copilot_login.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib.rs
// └── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
//! Purpose: Host identity shared by Copilot login, credentials, catalogs and requests.
//! Invariants: Only HTTPS DNS hostnames are accepted; GHE.com uses api.<host> as its REST root.

use super::{COPILOT_API_BASE, COPILOT_TOKEN_URL, GITHUB_ACCESS_TOKEN_URL, GITHUB_DEVICE_CODE_URL};
use anyhow::{Context, Result};

pub(super) const PUBLIC_GITHUB_HOST: &str = "github.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopilotEndpoints {
    pub host: String,
    pub device_code_url: String,
    pub access_token_url: String,
    pub token_url: String,
    pub github_api_base: String,
    pub api_base: String,
}

impl CopilotEndpoints {
    pub fn load() -> Result<Self> {
        Self::from_enterprise_url(
            crate::config::Config::load_strict()?
                .provider
                .copilot_enterprise_url
                .as_deref(),
        )
    }

    pub fn from_enterprise_url(enterprise_url: Option<&str>) -> Result<Self> {
        let Some(raw) = enterprise_url else {
            return Ok(Self {
                host: PUBLIC_GITHUB_HOST.into(),
                device_code_url: GITHUB_DEVICE_CODE_URL.into(),
                access_token_url: GITHUB_ACCESS_TOKEN_URL.into(),
                token_url: COPILOT_TOKEN_URL.into(),
                github_api_base: "https://api.github.com".into(),
                api_base: COPILOT_API_BASE.into(),
            });
        };
        let host = raw
            .strip_prefix("https://")
            .unwrap_or(raw)
            .trim_end_matches('/');
        anyhow::ensure!(
            !host.is_empty()
                && !host.chars().any(|c| c.is_whitespace() || c.is_control())
                && !host.contains(['/', '\\', '@', '?', '#', ':']),
            "provider.copilot_enterprise_url must be an HTTPS hostname without a path or port"
        );
        let url = reqwest::Url::parse(&format!("https://{host}"))
            .context("Invalid provider.copilot_enterprise_url")?;
        let host = url
            .host_str()
            .context("Missing Copilot enterprise hostname")?;
        anyhow::ensure!(
            host.contains('.') && matches!(url::Host::parse(host)?, url::Host::Domain(_)),
            "provider.copilot_enterprise_url must be a DNS hostname"
        );
        let host = host.trim_end_matches('.');
        anyhow::ensure!(
            host.len() <= 253
                && host.split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label.starts_with(|c: char| c.is_ascii_alphanumeric())
                        && label.ends_with(|c: char| c.is_ascii_alphanumeric())
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                }),
            "provider.copilot_enterprise_url must be a DNS hostname"
        );
        if host == PUBLIC_GITHUB_HOST {
            return Self::from_enterprise_url(None);
        }
        let github_base = format!("https://{host}");
        let github_api_base = if host.ends_with(".ghe.com") {
            format!("https://api.{host}")
        } else {
            format!("{github_base}/api/v3")
        };
        Ok(Self {
            host: host.into(),
            device_code_url: format!("{github_base}/login/device/code"),
            access_token_url: format!("{github_base}/login/oauth/access_token"),
            token_url: format!("{github_api_base}/copilot_internal/v2/token"),
            github_api_base,
            api_base: format!("https://copilot-api.{host}"),
        })
    }

    pub fn is_enterprise(&self) -> bool {
        self.host != PUBLIC_GITHUB_HOST
    }

    pub fn validation_key(&self) -> String {
        if self.is_enterprise() {
            format!("copilot:{}", self.host)
        } else {
            "copilot".into()
        }
    }
}

#[cfg(test)]
#[path = "copilot_endpoints_tests.rs"]
mod tests;
