// Purpose: Own Bedrock provider state, resolve configuration and create optional AWS clients with actionable errors.
// Invariants: Honor profile precedence over bearer credentials, keep SDK calls feature gated and preserve disjoint token counts.
// Outbound module/file tree:
// crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: aws-config [runtime]
// ├── external: aws-credential-types [runtime]
// ├── external: aws-sdk-bedrock [runtime]
// ├── external: aws-sdk-bedrockruntime [runtime]
// ├── external: aws-sdk-sts [runtime]
// ├── external: aws-smithy-types [runtime]
// ├── external: aws-types [runtime]
// ├── external: base64 [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: tokio-stream [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-bedrock/src/lib.rs
// ├── crates/jcode-base/src/provider/bedrock.rs
// ├── crates/jcode-provider-bedrock/src/catalog.rs
// ├── crates/jcode-provider-bedrock/src/default_model.rs
// ├── crates/jcode-provider-bedrock/src/models.rs
// ├── crates/jcode-provider-bedrock/src/provider.rs
// ├── crates/jcode-provider-bedrock/src/request.rs
// ├── crates/jcode-provider-bedrock/src/tests.rs
// ├── crates/jcode-provider-bedrock/src/tests/inference.rs
// └── crates/jcode-provider-bedrock/src/tests/routes.rs
#![deny(unsafe_code)]
mod catalog;
mod models;
mod provider;
#[cfg(feature = "aws-sdk")]
mod request;

#[cfg(feature = "aws-sdk")]
use anyhow::Context;
use anyhow::Result;
use async_trait::async_trait;
#[cfg(feature = "aws-sdk")]
use aws_config::BehaviorVersion;
#[cfg(feature = "aws-sdk")]
use aws_credential_types::Token;
#[cfg(feature = "aws-sdk")]
use aws_sdk_bedrock::Client as BedrockControlClient;
#[cfg(feature = "aws-sdk")]
use aws_sdk_bedrockruntime::Client as BedrockRuntimeClient;
#[cfg(feature = "aws-sdk")]
use aws_sdk_bedrockruntime::types::{
    ContentBlock, ContentBlockDelta, ContentBlockStart, ConversationRole, ConverseStreamOutput,
    ImageBlock, ImageFormat, ImageSource, InferenceConfiguration, Message,
    ReasoningContentBlockDelta, SystemContentBlock, Tool, ToolConfiguration, ToolInputSchema,
    ToolSpecification,
};
#[cfg(feature = "aws-sdk")]
use aws_smithy_types::Blob;
#[cfg(feature = "aws-sdk")]
use base64::Engine;
#[cfg(feature = "aws-sdk")]
use base64::engine::general_purpose::STANDARD as BASE64;
#[cfg(feature = "aws-sdk")]
use jcode_message_types::{ContentBlock as JContentBlock, Role as JRole, StreamEvent};
use jcode_message_types::{Message as JMessage, ToolDefinition};
#[cfg(feature = "aws-sdk")]
use jcode_provider_core::summarize_model_catalog_refresh;
use jcode_provider_core::{
    DEFAULT_CONTEXT_LIMIT, EventStream, ModelCatalogRefreshSummary, ModelRoute, Provider,
    RouteCheapnessEstimate, RouteCostConfidence, RouteCostSource,
};
use serde::{Deserialize, Serialize};
#[cfg(feature = "aws-sdk")]
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
#[cfg(feature = "aws-sdk")]
use std::pin::Pin;
use std::sync::{Arc, RwLock};
#[cfg(feature = "aws-sdk")]
use tokio::sync::mpsc;
#[cfg(feature = "aws-sdk")]
use tokio_stream::wrappers::ReceiverStream;

const DEFAULT_MODEL: &str = "anthropic.claude-opus-5-5";
const DEFAULT_MAX_OUTPUT_TOKENS: usize = 4096;

#[cfg(feature = "aws-sdk")]
fn bedrock_token_usage(usage: &aws_sdk_bedrockruntime::types::TokenUsage) -> StreamEvent {
    // Bedrock input is disjoint from the cache counters. Leave normalization
    // to the usage-report boundary, rather than folding cache tokens in here.
    StreamEvent::TokenUsage {
        input_tokens: u64::try_from(usage.input_tokens()).ok(),
        output_tokens: u64::try_from(usage.output_tokens()).ok(),
        cache_read_input_tokens: usage
            .cache_read_input_tokens()
            .and_then(|v| u64::try_from(v).ok()),
        cache_creation_input_tokens: usage
            .cache_write_input_tokens()
            .and_then(|v| u64::try_from(v).ok()),
    }
}
pub const ENV_FILE: &str = "bedrock.env";
pub const API_KEY_ENV: &str = "AWS_BEARER_TOKEN_BEDROCK";
pub const REGION_ENV: &str = "JCODE_BEDROCK_REGION";
#[cfg(not(feature = "aws-sdk"))]
const NO_AWS_SDK_SUPPORT: &str =
    "jcode was built without AWS Bedrock support (feature `bedrock` disabled)";

#[derive(Debug, Clone)]
struct BedrockModelInfo {
    context_tokens: usize,
    max_output_tokens: usize,
    supports_tools: bool,
    supports_vision: bool,
    supports_reasoning: bool,
    pricing: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedCatalog {
    models: Vec<String>,
    inference_profiles: Vec<String>,
    #[serde(default)]
    profile_required_models: Vec<String>,
    #[serde(default)]
    inference_profile_routes: HashMap<String, String>,
    #[serde(default)]
    legacy_models: Vec<String>,
    region: Option<String>,
    fetched_at_rfc3339: String,
}

pub struct BedrockProvider {
    model: Arc<RwLock<String>>,
    effort: Arc<RwLock<Option<String>>>,
    fetched_models: Arc<RwLock<Vec<String>>>,
    fetched_inference_profiles: Arc<RwLock<Vec<String>>>,
    profile_required_models: Arc<RwLock<HashSet<String>>>,
    inference_profile_routes: Arc<RwLock<HashMap<String, String>>>,
    legacy_models: Arc<RwLock<HashSet<String>>>,
}

#[path = "default_model.rs"]
mod default_model;

impl BedrockProvider {
    pub fn has_credentials() -> bool {
        let explicitly_enabled = jcode_env::var("JCODE_BEDROCK_ENABLE")
            .ok()
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);
        if explicitly_enabled {
            return true;
        }

        let has_region = Self::configured_region().is_some();
        let has_credential_hint = Self::configured_bearer_token().is_some()
            || Self::configured_profile().is_some()
            || jcode_env::var_os("AWS_ACCESS_KEY_ID").is_some()
            || jcode_env::var_os("AWS_WEB_IDENTITY_TOKEN_FILE").is_some()
            || jcode_env::var_os("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI").is_some()
            || jcode_env::var_os("AWS_CONTAINER_CREDENTIALS_FULL_URI").is_some()
            || jcode_env::var_os("AWS_SHARED_CREDENTIALS_FILE").is_some()
            || jcode_env::var_os("AWS_CONFIG_FILE").is_some();

        has_region && has_credential_hint
    }

    #[cfg(feature = "aws-sdk")]
    async fn sdk_config() -> aws_types::SdkConfig {
        let mut loader = aws_config::defaults(BehaviorVersion::latest());
        let profile = Self::configured_profile();
        if let Some(region) = Self::configured_region() {
            loader = loader.region(aws_types::region::Region::new(region));
        }
        if let Some(profile) = profile {
            // Pin the credential provider itself, not just the profile name.
            // The default AWS chain checks process-wide AWS_ACCESS_KEY_ID first,
            // which could otherwise override an explicit Jcode Bedrock profile.
            // The SDK profile provider resolves `aws login` sessions
            // (`login_session`), SSO, and static keys natively, so no `aws` CLI
            // subprocess is needed.
            loader = loader.credentials_provider(
                aws_config::profile::ProfileFileCredentialsProvider::builder()
                    .profile_name(profile.clone())
                    .build(),
            );
            loader = loader.profile_name(profile);
        }
        loader.load().await
    }

    #[cfg(feature = "aws-sdk")]
    async fn runtime_client() -> BedrockRuntimeClient {
        let sdk_config = Self::sdk_config().await;
        let mut config = aws_sdk_bedrockruntime::config::Builder::from(&sdk_config);
        if let Some(token) = Self::configured_bearer_token_for_runtime() {
            // Configure bearer authentication on this client only. Mutating the
            // process environment races with concurrent provider construction
            // and can leak one account's credential choice into another route.
            config = config.bearer_token(Token::new(token, None));
        }
        BedrockRuntimeClient::from_conf(config.build())
    }

    #[cfg(feature = "aws-sdk")]
    async fn control_client() -> BedrockControlClient {
        let sdk_config = Self::sdk_config().await;
        let mut config = aws_sdk_bedrock::config::Builder::from(&sdk_config);
        if let Some(token) = Self::configured_bearer_token_for_runtime() {
            config = config.bearer_token(Token::new(token, None));
        }
        BedrockControlClient::from_conf(config.build())
    }

    #[cfg(feature = "aws-sdk")]
    async fn validate_credentials_if_requested() -> Result<()> {
        let validate = jcode_env::var("JCODE_BEDROCK_VALIDATE_STS")
            .ok()
            .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no"))
            .unwrap_or(false);
        if !validate {
            return Ok(());
        }
        let config = Self::sdk_config().await;
        let client = aws_sdk_sts::Client::new(&config);
        client
            .get_caller_identity()
            .send()
            .await
            .map(|_| ())
            .map_err(|err| {
                anyhow::anyhow!(Self::classify_error_message(&Self::sdk_error_message(&err)))
            })
    }

    fn configured_region() -> Option<String> {
        Self::env_or_config(REGION_ENV)
            .or_else(|| Self::env_or_config("AWS_REGION"))
            .or_else(|| Self::env_or_config("AWS_DEFAULT_REGION"))
    }

    fn configured_profile() -> Option<String> {
        Self::env_or_config("JCODE_BEDROCK_PROFILE").or_else(|| Self::env_or_config("AWS_PROFILE"))
    }

    pub fn configured_bearer_token() -> Option<String> {
        jcode_provider_env::load_api_key_from_env_or_config(API_KEY_ENV, ENV_FILE)
    }

    #[cfg(any(feature = "aws-sdk", test))]
    fn configured_bearer_token_for_runtime() -> Option<String> {
        Self::configured_profile()
            .is_none()
            .then(Self::configured_bearer_token)
            .flatten()
    }

    fn env_or_config(name: &str) -> Option<String> {
        jcode_env::var(name)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| jcode_provider_env::load_env_value_from_env_or_config(name, ENV_FILE))
    }

    // Pure string logic; only reachable from aws-sdk request paths and tests.
    #[cfg_attr(not(feature = "aws-sdk"), allow(dead_code))]
    fn classify_error_message(raw: &str) -> String {
        let lower = raw.to_ascii_lowercase();
        let is_legacy_model_error = lower.contains("marked by provider as legacy")
            || lower.contains("model is marked") && lower.contains("legacy")
            || lower.contains("have not been actively using the model in the last 30 days");
        if is_legacy_model_error {
            return format!(
                "{} Original error: {}",
                "This Bedrock model is marked as legacy for this account. Choose an active Bedrock model or an active inference profile instead.",
                raw.trim()
            );
        } else if lower.contains("doesn't support tool use")
            || lower.contains("does not support tool use")
            || lower.contains("tool use in streaming mode")
        {
            return format!(
                "{} Original error: {}",
                "This Bedrock model does not support tool use with streaming. Choose a Bedrock model with tool support, such as a Claude or Nova profile, or use a no-tools Bedrock model route.",
                raw.trim()
            );
        } else if lower.contains("no credentials")
            || lower.contains("could not load credentials")
            || lower.contains("credentials") && lower.contains("not loaded")
        {
            return "AWS credentials were not found. Set AWS_BEARER_TOKEN_BEDROCK, AWS_PROFILE, AWS_ACCESS_KEY_ID/AWS_SECRET_ACCESS_KEY, or run `aws sso login`.".to_string();
        } else if lower.contains("expired") || lower.contains("sso") && lower.contains("token") {
            return "AWS SSO/session credentials look expired. Run `aws sso login --profile <profile>` and retry.".to_string();
        }

        let hint = if lower.contains("accessdenied")
            || lower.contains("access denied")
            || lower.contains("not authorized")
        {
            "AWS IAM denied the Bedrock request. Ensure the principal can call bedrock:InvokeModel, bedrock:InvokeModelWithResponseStream, bedrock:ListFoundationModels, and bedrock:ListInferenceProfiles as needed."
        } else if lower.contains("validationexception") && lower.contains("model")
            || lower.contains("model") && lower.contains("not found")
            || lower.contains("resource not found")
        {
            "Bedrock did not recognize this model in the selected region/account. Check model ID, inference profile ID, region, and model access."
        } else if lower.contains("throttl")
            || lower.contains("too many requests")
            || lower.contains("rate exceeded")
        {
            "Bedrock throttled the request. Retry later or request a quota increase."
        } else if lower.contains("region") && lower.contains("missing") {
            "AWS region is missing. Set AWS_REGION or JCODE_BEDROCK_REGION."
        } else {
            "Bedrock request failed. Check AWS credentials, region, model access, and IAM permissions."
        };
        format!("{} Original error: {}", hint, raw.trim())
    }

    #[cfg(feature = "aws-sdk")]
    fn sdk_error_message(err: &(impl std::fmt::Display + std::fmt::Debug)) -> String {
        let display = err.to_string();
        let trimmed = display.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("service error")
            || trimmed.eq_ignore_ascii_case("dispatch failure")
        {
            format!("{err:?}")
        } else {
            display
        }
    }
}

#[cfg(test)]
mod tests;
