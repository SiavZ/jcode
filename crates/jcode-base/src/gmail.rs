// Purpose: Select Google or Composio credentials and expose the mail client, message models and formatters.
// Invariants: Keep saved connection metadata private and reject line breaks in recipient headers before constructing mail.
// Outbound module/file tree:
// crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/gmail/message_formatting.rs
// ├── crates/jcode-base/src/gmail/messages.rs
// ├── crates/jcode-base/src/gmail/mime_helpers.rs
// ├── crates/jcode-base/src/gmail/mime_tests.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-base/src/gmail/tests.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/gmail.rs
// ├── crates/jcode-app-core/src/tool/calendar.rs
// ├── crates/jcode-app-core/src/tool/gmail.rs
// ├── crates/jcode-app-core/src/tool/gmail/compose.rs
// ├── crates/jcode-app-core/src/tool/gmail/draft_merge_tests.rs
// ├── crates/jcode-base/src/gmail/mime_helpers.rs
// ├── crates/jcode-base/src/gmail/mime_tests.rs
// ├── crates/jcode-base/src/gmail/operations.rs
// ├── crates/jcode-base/src/gmail/tests.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// └── crates/jcode-base/src/lib.rs
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::auth::google;

const GMAIL_API_BASE: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const COMPOSIO_DEFAULT_BASE: &str = "https://backend.composio.dev/api/v3.1";

/// Where the Gmail tool gets its credentials and authenticated transport.
///
/// `Direct` talks to the Google Gmail REST API using locally stored OAuth
/// tokens (the original behavior). `Composio` routes the *same* Gmail REST
/// calls through Composio's managed `proxy-execute` endpoint, so a
/// Google-verified app brokers auth: no unverified-app warning and no 7-day
/// testing-mode token expiry.
#[derive(Debug, Clone)]
pub enum GmailBackend {
    Direct,
    Composio(ComposioConfig),
}

#[derive(Debug, Clone)]
pub struct ComposioConfig {
    pub api_key: String,
    pub base_url: String,
    pub connected_account_id: Option<String>,
    pub user_id: Option<String>,
    /// Auth config that defines the Gmail OAuth blueprint (scopes + managed
    /// Composio app). Required to initiate a Connect Link flow. Falls back to
    /// a persisted value or `COMPOSIO_GMAIL_AUTH_CONFIG_ID`.
    pub auth_config_id: Option<String>,
}

impl GmailBackend {
    /// Resolve the backend from environment configuration.
    ///
    /// Defaults to `Direct`. Set `JCODE_GMAIL_BACKEND=composio` (with
    /// `COMPOSIO_API_KEY` present) to broker Gmail through Composio.
    pub fn from_env() -> Self {
        let selection = jcode_env::var("JCODE_GMAIL_BACKEND")
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if selection == "composio" {
            if let Some(cfg) = ComposioConfig::from_env() {
                return GmailBackend::Composio(cfg);
            }
            eprintln!(
                "JCODE_GMAIL_BACKEND=composio but COMPOSIO_API_KEY is not set; falling back to direct Gmail backend"
            );
        }
        GmailBackend::Direct
    }

    pub fn label(&self) -> &'static str {
        match self {
            GmailBackend::Direct => "direct",
            GmailBackend::Composio(_) => "composio",
        }
    }
}

impl ComposioConfig {
    fn from_env() -> Option<Self> {
        let api_key = jcode_env::var("COMPOSIO_API_KEY")
            .ok()
            .filter(|s| !s.is_empty())?;
        let base_url = jcode_env::var("COMPOSIO_BASE_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| COMPOSIO_DEFAULT_BASE.to_string());
        // A previously completed Connect Link flow persists the connection so
        // the user does not have to re-run setup each session.
        let persisted = ComposioConnection::load().ok().flatten();
        let connected_account_id = jcode_env::var("COMPOSIO_GMAIL_CONNECTED_ACCOUNT_ID")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| persisted.as_ref().map(|p| p.connected_account_id.clone()));
        let user_id = jcode_env::var("COMPOSIO_GMAIL_USER_ID")
            .or_else(|_| jcode_env::var("COMPOSIO_USER_ID"))
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| persisted.as_ref().map(|p| p.user_id.clone()));
        let auth_config_id = jcode_env::var("COMPOSIO_GMAIL_AUTH_CONFIG_ID")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| persisted.as_ref().and_then(|p| p.auth_config_id.clone()));
        Some(Self {
            api_key,
            base_url,
            connected_account_id,
            user_id,
            auth_config_id,
        })
    }

    /// Effective user id, defaulting to "default" so a single-user CLI works
    /// without any extra configuration.
    pub fn effective_user_id(&self) -> String {
        self.user_id
            .clone()
            .unwrap_or_else(|| "default".to_string())
    }
}

/// Persisted record of a completed Composio Gmail connection, stored at
/// `~/.jcode/composio_gmail.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposioConnection {
    pub connected_account_id: String,
    pub user_id: String,
    pub auth_config_id: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

impl ComposioConnection {
    pub fn path() -> Result<std::path::PathBuf> {
        Ok(crate::storage::jcode_dir()?.join("composio_gmail.json"))
    }

    pub fn load() -> Result<Option<Self>> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(None);
        }
        crate::storage::harden_secret_file_permissions(&path);
        Ok(crate::storage::read_json(&path).ok())
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        crate::storage::write_json_secret(&path, self)
    }
}

/// Result of initiating a Connect Link OAuth flow.
pub struct ComposioLink {
    pub connected_account_id: String,
    pub redirect_url: String,
}

pub struct GmailClient {
    http: reqwest::Client,
    backend: GmailBackend,
}

impl Default for GmailClient {
    fn default() -> Self {
        Self::new()
    }
}

impl GmailClient {
    pub fn new() -> Self {
        Self::with_backend(GmailBackend::from_env())
    }

    pub fn with_backend(backend: GmailBackend) -> Self {
        Self {
            http: crate::provider::shared_http_client(),
            backend,
        }
    }

    pub fn backend_label(&self) -> &'static str {
        self.backend.label()
    }

    /// Whether this backend has credentials available to talk to Gmail.
    pub fn is_configured(&self) -> bool {
        match &self.backend {
            GmailBackend::Direct => google::has_service(google::GoogleService::Gmail),
            GmailBackend::Composio(cfg) => !cfg.api_key.is_empty(),
        }
    }

    /// Whether the current backend is allowed to send mail.
    ///
    /// The `Direct` backend honors the locally configured access tier
    /// (read-only logins cannot send). Composio connections request full
    /// Gmail scopes, so sending is available.
    pub fn can_send(&self) -> bool {
        match &self.backend {
            GmailBackend::Direct => google::load_tokens()
                .map(|t| t.tier.can_send())
                .unwrap_or(false),
            GmailBackend::Composio(_) => true,
        }
    }

    /// Whether the current backend is allowed to delete/trash mail.
    pub fn can_delete(&self) -> bool {
        match &self.backend {
            GmailBackend::Direct => google::load_tokens()
                .map(|t| t.tier.can_delete())
                .unwrap_or(false),
            GmailBackend::Composio(_) => true,
        }
    }

    pub fn not_configured_message(&self) -> &'static str {
        match &self.backend {
            GmailBackend::Direct => {
                "Gmail is not configured. Offer to set it up: follow jcode_docs \
                 docs/GOOGLE_GUIDED_SETUP.md (you can drive the Google Cloud Console in the \
                 user's browser), or have the user run `jcode login google`."
            }
            GmailBackend::Composio(_) => {
                "Gmail (Composio backend) is not configured. Set COMPOSIO_API_KEY and connect your \
                 Gmail account in Composio, then retry."
            }
        }
    }

    /// True only for the Composio backend when no connected account exists yet.
    /// In that state, Gmail calls will fail until the user completes the
    /// Connect Link OAuth flow via [`GmailClient::connect`].
    pub fn needs_connection(&self) -> bool {
        matches!(&self.backend, GmailBackend::Composio(cfg) if cfg.connected_account_id.is_none())
    }

    /// Whether the active backend supports an interactive `connect` action.
    pub fn supports_connect(&self) -> bool {
        matches!(&self.backend, GmailBackend::Composio(_))
    }
}

/// Recipient headers for an outgoing message or draft. Each field is a
/// comma-separated address list as it should appear in the header.
///
/// Gmail reads the `Bcc` header from the raw message to decide delivery and
/// strips it from the copies other recipients receive, while keeping it on
/// the sender's own copy (and on drafts), so writing it into the MIME is the
/// supported way to Bcc through the API.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recipients<'a> {
    pub to: &'a str,
    pub cc: Option<&'a str>,
    pub bcc: Option<&'a str>,
}

impl<'a> Recipients<'a> {
    pub fn to(to: &'a str) -> Self {
        Self {
            to,
            cc: None,
            bcc: None,
        }
    }

    /// Render the address headers, skipping empty Cc/Bcc lists.
    fn header_lines(&self) -> Result<String> {
        let mut out = String::new();
        for (name, value) in [("To", Some(self.to)), ("Cc", self.cc), ("Bcc", self.bcc)] {
            let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else {
                continue;
            };
            // A raw CR/LF would let a value inject arbitrary extra headers.
            if value.contains(['\r', '\n']) {
                anyhow::bail!("{} header must not contain line breaks", name);
            }
            out.push_str(&format!("{}: {}\r\n", name, value));
        }
        Ok(out)
    }
}

#[path = "gmail/mime_helpers.rs"]
mod mime_helpers;
use base64::Engine;
use mime_helpers::build_raw_mime;
#[cfg(test)]
use mime_helpers::encode_header_value;

mod messages;
pub use messages::*;
mod operations;
mod transport;
#[cfg(test)]
use transport::{build_composio_proxy_payload, truncate_error};

#[path = "gmail/message_formatting.rs"]
mod message_formatting;
pub use message_formatting::{
    format_attachment_lines, format_message_full, format_message_summary, format_recipient_lines,
};

#[cfg(test)]
mod mime_tests;
#[cfg(test)]
mod tests;
