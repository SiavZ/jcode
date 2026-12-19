// Purpose: Define Code Assist account and operation payloads and derive tier choices, validation guidance and project errors.
// Invariants: Respect project overrides and existing tiers before reporting retired individual access, and prefer the advertised default tier.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/onboarding.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini/src/onboarding.rs
// ├── crates/jcode-provider-gemini-runtime/src/catalog.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini/src/gemini_tests.rs
// └── crates/jcode-provider-gemini/src/lib.rs
use anyhow::Result;
use serde::{Deserialize, Serialize};

pub const USER_TIER_FREE: &str = "free-tier";
pub const USER_TIER_LEGACY: &str = "legacy-tier";

#[derive(Debug, Clone)]
pub struct GeminiRuntimeState {
    pub project_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientMetadata {
    pub ide_type: &'static str,
    pub platform: &'static str,
    pub plugin_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duet_project: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadCodeAssistRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudaicompanion_project: Option<String>,
    pub metadata: ClientMetadata,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<&'static str>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadCodeAssistResponse {
    #[serde(default)]
    pub current_tier: Option<GeminiUserTier>,
    #[serde(default)]
    pub allowed_tiers: Option<Vec<GeminiUserTier>>,
    #[serde(default)]
    pub ineligible_tiers: Option<Vec<IneligibleTier>>,
    #[serde(default)]
    pub cloudaicompanion_project: Option<String>,
    #[serde(default)]
    pub paid_tier: Option<GeminiUserTier>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeminiUserTier {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_default: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IneligibleTier {
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub reason_message: Option<String>,
    #[serde(default)]
    pub validation_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardUserRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudaicompanion_project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ClientMetadata>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LongRunningOperationResponse {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub done: Option<bool>,
    #[serde(default)]
    pub response: Option<OnboardUserResponse>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardUserResponse {
    #[serde(default)]
    pub cloudaicompanion_project: Option<ProjectRef>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectRef {
    #[serde(default)]
    pub id: Option<String>,
}

pub fn google_cloud_project_from_env() -> Option<String> {
    let Ok(value) = jcode_env::var("GOOGLE_CLOUD_PROJECT")
        .or_else(|_| jcode_env::var("GOOGLE_CLOUD_PROJECT_ID"))
    else {
        return None;
    };
    let project = value.trim();
    (!project.is_empty()).then(|| project.to_owned())
}

pub fn load_code_assist_request(
    project_id: Option<String>,
    metadata: ClientMetadata,
) -> LoadCodeAssistRequest {
    LoadCodeAssistRequest {
        cloudaicompanion_project: project_id,
        metadata,
        mode: None,
    }
}

pub fn client_metadata(project_id: Option<String>) -> ClientMetadata {
    ClientMetadata {
        ide_type: "IDE_UNSPECIFIED",
        platform: "PLATFORM_UNSPECIFIED",
        plugin_type: "GEMINI",
        duet_project: project_id,
    }
}

pub fn validate_load_code_assist_response(res: &LoadCodeAssistResponse) -> Result<()> {
    if res.current_tier.is_none()
        && let Some((validation, url)) = res.ineligible_tiers.as_ref().and_then(|tiers| {
            tiers
                .iter()
                .filter(|tier| tier.reason_code.as_deref() == Some("VALIDATION_REQUIRED"))
                .find_map(|tier| Some((tier, tier.validation_url.as_deref()?)))
        })
    {
        let description = validation
            .reason_message
            .as_deref()
            .unwrap_or("Account validation required");
        anyhow::bail!("{description}. Complete account validation: {url}");
    }
    Ok(())
}

/// Message shown when Google refuses Code Assist for individuals and points the
/// user at Antigravity instead.
pub const CODE_ASSIST_INDIVIDUALS_RETIRED_HINT: &str = "Google no longer serves Gemini Code Assist for individuals to third-party clients. Personal Google accounts (including Google AI Pro/Ultra) should run `jcode login --provider antigravity`. For Gemini API access, run `jcode login --provider gemini` and choose the API key option. Paid Code Assist (Standard/Enterprise) users can set GOOGLE_CLOUD_PROJECT.";

/// Detects the `UNSUPPORTED_CLIENT` rejection of the individuals free tier.
/// Without an explicit Cloud project, the remaining paid tier cannot be
/// onboarded, so fail early with a helpful hint instead of an opaque error.
pub fn retired_individual_tier_error(
    res: &LoadCodeAssistResponse,
    has_cloud_project: bool,
) -> Option<anyhow::Error> {
    if res.current_tier.is_some() || has_cloud_project {
        return None;
    }
    let tier = res
        .ineligible_tiers
        .as_ref()?
        .iter()
        .find(|tier| tier.reason_code.as_deref() == Some("UNSUPPORTED_CLIENT"))?;
    let reason = tier
        .reason_message
        .as_deref()
        .unwrap_or("This client is no longer supported for Gemini Code Assist for individuals");
    Some(anyhow::anyhow!(
        "{reason}\n{CODE_ASSIST_INDIVIDUALS_RETIRED_HINT}"
    ))
}

pub fn ineligible_or_project_error(res: &LoadCodeAssistResponse) -> anyhow::Error {
    if let Some(reasons) = res
        .ineligible_tiers
        .as_ref()
        .filter(|tiers| !tiers.is_empty())
    {
        let joined = reasons
            .iter()
            .filter_map(|tier| tier.reason_message.as_deref())
            .collect::<Vec<_>>()
            .join(", ");
        return anyhow::anyhow!(joined);
    }

    anyhow::anyhow!(
        "This Google account requires setting GOOGLE_CLOUD_PROJECT or GOOGLE_CLOUD_PROJECT_ID. See Gemini Code Assist Workspace auth docs."
    )
}

pub fn choose_onboard_tier(res: &LoadCodeAssistResponse) -> GeminiUserTier {
    if let Some(default_tier) = res.allowed_tiers.as_ref().and_then(|tiers| {
        tiers
            .iter()
            .find(|tier| tier.is_default.unwrap_or(false))
            .cloned()
    }) {
        return default_tier;
    }

    GeminiUserTier {
        id: Some(USER_TIER_LEGACY.to_string()),
        name: Some(String::new()),
        is_default: None,
    }
}
