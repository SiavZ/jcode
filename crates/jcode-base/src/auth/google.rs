// Purpose: Map Gmail and Calendar selections to scopes and load or save Google credentials and tokens.
// Invariants: Preserve legacy Gmail defaults and prefer credentials embedded in a grant over the legacy client file.
// Outbound module/file tree:
// crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/google/setup.rs
// ├── crates/jcode-base/src/auth/google/tests.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: urlencoding [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/google/login.rs
// ├── crates/jcode-base/src/auth/google/refresh.rs
// ├── crates/jcode-base/src/auth/google/setup.rs
// ├── crates/jcode-base/src/auth/google/setup/tests.rs
// ├── crates/jcode-base/src/auth/google/tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/gmail.rs
// ├── crates/jcode-base/src/gmail/transport.rs
// ├── crates/jcode-base/src/google_calendar.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_routing.rs
// ├── src/cli/login.rs
// ├── src/cli/login/google.rs
// ├── src/cli/login/google/transactional_tests.rs
// ├── src/cli/login/options.rs
// ├── src/cli/login/scriptable.rs
// ├── src/cli/login/scriptable/complete_oauth.rs
// ├── src/cli/login/scriptable/pending.rs
// └── src/cli/login/scriptable/start.rs
use anyhow::Result;
use serde::{Deserialize, Serialize};

pub mod setup;

use super::AuthCredentialSource;

pub(super) fn credential_source() -> Option<(AuthCredentialSource, String)> {
    let Ok(tokens_path) = tokens_path() else {
        return None;
    };
    if !tokens_path.exists() {
        return None;
    }
    if load_tokens().is_ok_and(|tokens| tokens.credentials.is_some()) {
        return Some((
            AuthCredentialSource::JcodeManagedFile,
            tokens_path.display().to_string(),
        ));
    }
    let Ok(credentials_path) = credentials_path() else {
        return None;
    };
    credentials_path.exists().then(|| {
        (
            AuthCredentialSource::JcodeManagedFile,
            format!("{} + {}", credentials_path.display(), tokens_path.display()),
        )
    })
}

const AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const DEFAULT_PORT: u16 = 8456;

pub const SCOPE_READONLY: &str = "https://www.googleapis.com/auth/gmail.readonly";
pub const SCOPE_COMPOSE: &str = "https://www.googleapis.com/auth/gmail.compose";
pub const SCOPE_SEND: &str = "https://www.googleapis.com/auth/gmail.send";
pub const SCOPE_MODIFY: &str = "https://www.googleapis.com/auth/gmail.modify";
/// Read/write access to events on all calendars the user can access.
pub const SCOPE_CALENDAR_EVENTS: &str = "https://www.googleapis.com/auth/calendar.events";
/// Read-only access to the user's calendar list (names, ids, time zones).
pub const SCOPE_CALENDAR_LIST_READONLY: &str =
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly";

/// A Google product jcode can be granted access to through `jcode login google`.
///
/// The selected services decide which OAuth scopes are requested. Gmail keeps
/// its separate [`GmailAccessTier`] so read-only Gmail logins stay restricted
/// at the API level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoogleService {
    Gmail,
    Calendar,
}

impl GoogleService {
    pub const ALL: [GoogleService; 2] = [GoogleService::Gmail, GoogleService::Calendar];

    pub fn id(&self) -> &'static str {
        match self {
            GoogleService::Gmail => "gmail",
            GoogleService::Calendar => "calendar",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            GoogleService::Gmail => "Gmail",
            GoogleService::Calendar => "Google Calendar",
        }
    }

    /// Google Cloud service name of this product's API, for `gcloud services
    /// enable` and console enable links.
    pub fn api_service_name(&self) -> &'static str {
        match self {
            GoogleService::Gmail => "gmail.googleapis.com",
            GoogleService::Calendar => "calendar-json.googleapis.com",
        }
    }

    /// Google Cloud Console library page for enabling this service's API.
    pub fn api_library_url(&self) -> String {
        format!(
            "https://console.cloud.google.com/apis/library/{}",
            self.api_service_name()
        )
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gmail" | "mail" | "email" => Some(GoogleService::Gmail),
            "calendar" | "cal" | "gcal" => Some(GoogleService::Calendar),
            _ => None,
        }
    }

    /// Parse a comma-separated list such as `gmail,calendar` or `all`.
    pub fn parse_list(value: &str) -> Result<Vec<GoogleService>> {
        let mut services = Vec::new();
        for part in value.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if part.eq_ignore_ascii_case("all") {
                services.extend(GoogleService::ALL);
                continue;
            }
            let service = GoogleService::parse(part).ok_or_else(|| {
                anyhow::anyhow!(
                    "Unknown Google service '{}'. Supported: gmail, calendar, all.",
                    part
                )
            })?;
            services.push(service);
        }
        let services = normalize_services(services);
        if services.is_empty() {
            anyhow::bail!("No Google services selected. Supported: gmail, calendar, all.");
        }
        Ok(services)
    }
}

/// Sort and dedupe a service list so stored tokens and scope strings are stable.
pub fn normalize_services(mut services: Vec<GoogleService>) -> Vec<GoogleService> {
    services.sort();
    services.dedup();
    services
}

/// Services granted by token files written before service selection existed.
fn default_services() -> Vec<GoogleService> {
    vec![GoogleService::Gmail]
}

/// OAuth scopes for a set of services. Gmail uses the tier's scopes.
pub fn scopes_for(services: &[GoogleService], tier: GmailAccessTier) -> Vec<&'static str> {
    let mut scopes = Vec::new();
    for service in normalize_services(services.to_vec()) {
        match service {
            GoogleService::Gmail => scopes.extend(tier.scopes()),
            GoogleService::Calendar => {
                scopes.extend([SCOPE_CALENDAR_EVENTS, SCOPE_CALENDAR_LIST_READONLY])
            }
        }
    }
    scopes.dedup();
    scopes
}

/// Human-readable summary like `Gmail (Full Access), Google Calendar`.
pub fn describe_services(services: &[GoogleService], tier: GmailAccessTier) -> String {
    services
        .iter()
        .map(|service| match service {
            GoogleService::Gmail => format!("Gmail ({})", tier.label()),
            other => other.label().to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GmailAccessTier {
    #[serde(rename = "full")]
    Full,
    #[serde(rename = "readonly")]
    ReadOnly,
}

impl GmailAccessTier {
    pub fn scopes(&self) -> Vec<&'static str> {
        match self {
            GmailAccessTier::Full => vec![SCOPE_READONLY, SCOPE_COMPOSE, SCOPE_SEND, SCOPE_MODIFY],
            GmailAccessTier::ReadOnly => vec![SCOPE_READONLY, SCOPE_COMPOSE],
        }
    }

    pub fn can_send(&self) -> bool {
        matches!(self, GmailAccessTier::Full)
    }

    pub fn can_delete(&self) -> bool {
        matches!(self, GmailAccessTier::Full)
    }

    pub fn label(&self) -> &'static str {
        match self {
            GmailAccessTier::Full => "Full Access",
            GmailAccessTier::ReadOnly => "Read & Draft Only",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleCredentials {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GoogleTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub tier: GmailAccessTier,
    pub email: Option<String>,
    /// Services this grant covers. Token files from before service selection
    /// only ever requested Gmail scopes, so a missing field means Gmail.
    #[serde(default = "default_services")]
    pub services: Vec<GoogleService>,
    /// The OAuth client that issued this grant. Bundling it with the tokens
    /// makes client replacement a single atomic secret-file write. Older files
    /// fall back to google_credentials.json.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<GoogleCredentials>,
}

impl GoogleTokens {
    pub fn is_expired(&self) -> bool {
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.expires_at <= now_ms + 60_000
    }

    pub fn has_service(&self, service: GoogleService) -> bool {
        self.services.contains(&service)
    }
}

/// Whether the saved Google login grants `service`.
pub fn has_service(service: GoogleService) -> bool {
    load_tokens()
        .map(|tokens| tokens.has_service(service))
        .unwrap_or(false)
}

/// Command that re-runs Google login keeping the currently granted services
/// and adding `service`.
pub fn login_command_adding(service: GoogleService) -> String {
    let mut services = load_tokens()
        .map(|tokens| tokens.services)
        .unwrap_or_default();
    services.push(service);
    let services = normalize_services(services);
    format!(
        "jcode login google --google-services {}",
        services
            .iter()
            .map(GoogleService::id)
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub fn credentials_path() -> Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("google_credentials.json"))
}

pub fn tokens_path() -> Result<std::path::PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("google_oauth.json"))
}

pub fn load_credentials() -> Result<GoogleCredentials> {
    load_credentials_from_paths(&credentials_path()?, &tokens_path()?)
}

fn load_credentials_from_paths(
    credentials_path: &std::path::Path,
    tokens_path: &std::path::Path,
) -> Result<GoogleCredentials> {
    crate::storage::harden_secret_file_permissions(tokens_path);
    if tokens_path.exists()
        && let Ok(tokens) = crate::storage::read_json::<GoogleTokens>(tokens_path)
        && let Some(creds) = tokens.credentials
    {
        return Ok(creds);
    }
    load_legacy_credentials(credentials_path)
}

fn load_legacy_credentials(path: &std::path::Path) -> Result<GoogleCredentials> {
    crate::storage::harden_secret_file_permissions(path);
    let data = match std::fs::read_to_string(path) {
        Ok(d) => d,
        Err(_) => return Err(anyhow::anyhow!("no_credentials")),
    };

    if let Ok(creds) = serde_json::from_str::<GoogleCredentials>(&data) {
        return Ok(creds);
    }

    #[derive(Deserialize)]
    struct GCloudFormat {
        installed: Option<GCloudInstalled>,
        web: Option<GCloudInstalled>,
    }
    #[derive(Deserialize)]
    struct GCloudInstalled {
        client_id: String,
        client_secret: String,
    }

    let gcloud: GCloudFormat = serde_json::from_str(&data)?;
    let inner = gcloud
        .installed
        .or(gcloud.web)
        .ok_or_else(|| anyhow::anyhow!("Invalid Google credentials format"))?;

    Ok(GoogleCredentials {
        client_id: inner.client_id,
        client_secret: inner.client_secret,
    })
}

pub fn save_credentials(creds: &GoogleCredentials) -> Result<()> {
    let path = credentials_path()?;
    crate::storage::write_json_secret(&path, creds)
}

pub fn load_tokens() -> Result<GoogleTokens> {
    let path = tokens_path()?;
    if !path.exists() {
        anyhow::bail!("No Google tokens found. Run `jcode login google` first.");
    }
    crate::storage::harden_secret_file_permissions(&path);
    crate::storage::read_json(&path)
        .map_err(|_| anyhow::anyhow!("No Google tokens found. Run `jcode login google` first."))
}

pub fn save_tokens(tokens: &GoogleTokens) -> Result<()> {
    let path = tokens_path()?;
    crate::storage::write_json_secret(&path, tokens)
}

pub fn build_auth_url(
    creds: &GoogleCredentials,
    services: &[GoogleService],
    tier: GmailAccessTier,
    redirect_uri: &str,
    challenge: &str,
    state: &str,
) -> String {
    let scopes = scopes_for(services, tier).join(" ");
    format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent&include_granted_scopes=true",
        AUTHORIZE_URL,
        urlencoding::encode(&creds.client_id),
        urlencoding::encode(redirect_uri),
        urlencoding::encode(&scopes),
        challenge,
        state
    )
}

pub fn has_tokens() -> bool {
    tokens_path().map(|path| path.exists()).unwrap_or(false)
}

/// Services from `requested` whose scopes all appear in the granted scope string.
pub fn granted_services(
    requested: &[GoogleService],
    tier: GmailAccessTier,
    granted: &str,
) -> Vec<GoogleService> {
    let granted: std::collections::HashSet<&str> = granted.split_whitespace().collect();
    normalize_services(
        requested
            .iter()
            .copied()
            .filter(|service| {
                scopes_for(&[*service], tier)
                    .iter()
                    .all(|scope| granted.contains(scope))
            })
            .collect(),
    )
}

mod login;
pub use login::*;

mod refresh;
pub use refresh::*;

#[cfg(test)]
mod tests;
