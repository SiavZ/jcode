// Purpose: Maintain Copilot account and model state and build the canonical chat or Responses payload with premium initiator policy.
// Invariants: Use the captured host for token renewal, send only supported effort levels and fingerprint the same request tree that is sent.
// Outbound module/file tree:
// crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/auth/copilot_protocol.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/routing.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-copilot/src/lib.rs
// ├── crates/jcode-provider-core/src/catalog_metadata.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/selection.rs
// ├── crates/jcode-provider-openai/src/request.rs
// ├── crates/jcode-provider-openai/src/request/tools.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-copilot-runtime/src/lib.rs
// ├── crates/jcode-provider-copilot-runtime/src/canonical_payload_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/catalog.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/effort.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/messages.rs
// ├── crates/jcode-provider-copilot-runtime/src/copilot_tests/routing_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/enterprise_tests.rs
// ├── crates/jcode-provider-copilot-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-copilot-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-copilot-runtime/src/transport.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// └── src/cli/startup/provider_runtimes.rs
#![deny(unsafe_code)]
//! GitHub Copilot provider runtime (direct API with bearer-token exchange,
//! tier detection, premium request modes), moved out of `jcode-base` so
//! provider edits compile only this crate plus a binary relink instead of
//! rebuilding the base -> app-core -> tui spine. The binary's composition
//! root registers [`CopilotApiProvider`] with `jcode_base::provider::external`
//! at startup.

mod catalog;
mod lifecycle;
mod transport;
use catalog::{ModelCatalog, ModelSelection};

use anyhow::Result;
use async_trait::async_trait;
use chrono::Utc;
use jcode_base::auth::copilot as copilot_auth;
use jcode_message_types::{
    ContentBlock, Message as ChatMessage, Role, StreamEvent, ToolDefinition,
};
#[cfg(test)]
use jcode_provider_copilot::max_token_parameter_for_model as copilot_max_token_parameter_for_model;
use jcode_provider_copilot::{
    COPILOT_API_VERSION, PersistedCatalog,
    add_max_token_parameter as add_copilot_max_token_parameter,
    build_messages as build_copilot_messages, build_tools as build_copilot_tools,
};
use jcode_provider_copilot::{DEFAULT_MODEL, FALLBACK_MODELS};
pub use jcode_provider_core::PremiumMode;
use jcode_provider_core::{EventStream, ModelMetadata, Provider};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;
mod routing;
use routing::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogSource {
    None,
    Cached,
    Live,
}

const DEFAULT_MAX_OUTPUT_TOKENS: usize = 32_768;
const DEFAULT_CONTEXT_WINDOW: usize = 128_000;

/// Copilot API provider - uses GitHub Copilot's OpenAI-compatible API.
/// Authenticates via GitHub OAuth token, exchanges for Copilot bearer token,
/// and pins requests to the configured public or enterprise endpoints.
#[derive(Clone)]
pub struct CopilotApiProvider {
    client: reqwest::Client,
    endpoints: copilot_auth::CopilotEndpoints,
    /// An env pin or `set_model` is `Pinned`; catalog refreshes must keep that choice.
    selection: Arc<RwLock<ModelSelection>>,
    github_token: String,
    bearer_token: Arc<tokio::sync::RwLock<Option<copilot_auth::CopilotApiToken>>>,
    catalog: Arc<RwLock<ModelCatalog>>,
    session_id: String,
    machine_id: String,
    init_ready: Arc<tokio::sync::Notify>,
    init_done: Arc<std::sync::atomic::AtomicBool>,
    premium_mode: Arc<std::sync::atomic::AtomicU8>,
    user_turn_count: Arc<std::sync::atomic::AtomicU64>,
    reasoning_effort: Arc<RwLock<Option<String>>>,
    /// Per-model reasoning efforts advertised by the live `/models` catalog.
    model_efforts: Arc<RwLock<std::collections::HashMap<String, Vec<String>>>>,
    /// Per-model inference endpoints advertised by the live `/models` catalog.
    model_endpoints: Arc<RwLock<std::collections::HashMap<String, Vec<String>>>>,
    model_metadata: Arc<RwLock<HashMap<String, ModelMetadata>>>,
    created_at: std::time::Instant,
}

// Diagnostics borrow the exact request tree that is subsequently moved to the stream.
// Responses fingerprints instructions as a string, chat fingerprints the system message.
fn canonical_diagnostic_parts(
    payload: &Value,
    responses: bool,
) -> (&[Value], Option<&Value>, Option<&Value>) {
    let items = payload[if responses { "input" } else { "messages" }]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let system = if responses {
        payload.get("instructions")
    } else {
        items
            .first()
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("system"))
    };
    (items, system, payload.get("tools"))
}

impl CopilotApiProvider {
    fn canonical_payload(
        &self,
        model: &str,
        responses: bool,
        messages: &[ChatMessage],
        tools: &[ToolDefinition],
        system: &str,
    ) -> Value {
        let max_output_tokens = self.max_output_tokens_for(model);
        let (mut payload, built_tools) = if responses {
            let mut input = jcode_provider_openai::build_responses_input(messages);
            // Copilot never declares OpenAI's hosted web_search tool.
            jcode_provider_openai::downgrade_web_search_calls(&mut input);
            let mut payload = json!({
                "model": model,
                "stream": true,
                "max_output_tokens": max_output_tokens,
            });
            payload["input"] = Value::Array(input);
            if !system.is_empty() {
                payload["instructions"] = json!(system);
            }
            (payload, jcode_provider_openai::build_tools(tools))
        } else {
            let mut payload = json!({ "model": model, "stream": true });
            payload["messages"] = Value::Array(Self::build_messages(system, messages));
            Self::add_max_token_parameter(
                &mut payload,
                model,
                u32::try_from(max_output_tokens).unwrap_or(u32::MAX),
            );
            (payload, Self::build_tools(tools))
        };
        self.add_reasoning_effort_parameter(&mut payload, model, responses);
        if !built_tools.is_empty() {
            payload["tools"] = Value::Array(built_tools);
            if let Some(supports_parallel) = self
                .lookup_metadata(model)
                .and_then(|metadata| metadata.supports_parallel_tool_calls)
            {
                payload["parallel_tool_calls"] = json!(supports_parallel);
            }
        }
        payload
    }

    #[cfg(test)]
    fn max_token_parameter_for_model(model: &str) -> &'static str {
        copilot_max_token_parameter_for_model(model)
    }

    fn add_max_token_parameter(body: &mut Value, model: &str, max_tokens: u32) {
        add_copilot_max_token_parameter(body, model, max_tokens);
    }

    fn current_reasoning_effort(&self) -> Option<String> {
        self.reasoning_effort
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn install_model_metadata(&self, metadata: HashMap<String, ModelMetadata>) {
        *self
            .model_efforts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = metadata
            .iter()
            .map(|(model, info)| (model.clone(), info.reasoning_efforts.clone()))
            .collect();
        *self
            .model_endpoints
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = metadata
            .iter()
            .map(|(model, info)| (model.clone(), info.supported_endpoints.clone()))
            .collect();
        *self
            .model_metadata
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = metadata.clone();
        jcode_provider_core::register_copilot_model_metadata(metadata);
        jcode_base::provider::bump_catalog_generation();
    }

    fn configured_reasoning_effort(&self, model: &str) -> Option<String> {
        let metadata = self.lookup_metadata(model)?;
        let config = jcode_base::config::config();
        let configured = if model.starts_with("gpt-") {
            config.provider.openai_reasoning_effort.as_deref()
        } else if model.starts_with("claude-") {
            config.provider.anthropic_reasoning_effort.as_deref()
        } else {
            None
        }?;
        metadata
            .reasoning_efforts
            .into_iter()
            .find(|effort| effort.eq_ignore_ascii_case(configured.trim()))
    }

    fn reconcile_reasoning_effort(&self, model: &str) {
        let supported = self.efforts_for(model);
        let mut effort = self
            .reasoning_effort
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if effort
            .as_ref()
            .is_some_and(|effort| supported.contains(effort))
        {
            return;
        }
        let configured = self.configured_reasoning_effort(model);
        if let Some(previous) = effort.as_ref() {
            jcode_base::logging::info(&format!(
                "Copilot model '{model}' does not support reasoning effort '{previous}'; selected effort -> {}",
                configured.as_deref().unwrap_or("unset")
            ));
        }
        *effort = configured;
    }

    fn max_output_tokens_for(&self, model: &str) -> usize {
        self.lookup_metadata(model)
            .and_then(|metadata| metadata.max_output_tokens)
            .filter(|limit| *limit > 0)
            .unwrap_or(DEFAULT_MAX_OUTPUT_TOKENS)
    }

    fn efforts_for(&self, model: &str) -> Vec<String> {
        let catalog = self
            .model_efforts
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        copilot_model_efforts(&catalog, model)
    }

    fn uses_responses_api(&self, model: &str) -> bool {
        let catalog = self
            .model_endpoints
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        copilot_model_uses_responses_api_with_catalog(&catalog, model)
    }

    /// Selected effort, only if the model supports that exact level, so
    /// switching models never sends an unsupported level.
    fn effective_reasoning_effort(&self, model: &str) -> Option<String> {
        let effort = self.current_reasoning_effort()?;
        self.efforts_for(model).contains(&effort).then_some(effort)
    }

    /// Add the effort as `reasoning.effort` (Responses) or top-level
    /// `reasoning_effort` (Chat Completions) when supported.
    fn add_reasoning_effort_parameter(&self, body: &mut Value, model: &str, responses: bool) {
        if let Some(effort) = self.effective_reasoning_effort(model) {
            if responses {
                body["reasoning"] = json!({ "effort": effort });
            } else {
                body["reasoning_effort"] = json!(effort);
            }
        }
    }

    fn selected_model(&self) -> String {
        let selection = self.selection.read().unwrap_or_else(|p| p.into_inner());
        selection.resolve(&self.catalog.read().unwrap_or_else(|p| p.into_inner()))
    }

    fn lookup_metadata(&self, model: &str) -> Option<ModelMetadata> {
        let model = jcode_provider_core::strip_own_model_prefix(model, "copilot:");
        self.model_metadata
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(model)
            .cloned()
    }

    fn is_user_initiated_raw(messages: &[ChatMessage]) -> bool {
        for msg in messages.iter().rev() {
            if msg.role != Role::User {
                return true;
            }
            let has_tool_result = msg
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::ToolResult { .. }));
            if has_tool_result {
                return false;
            }
            let is_text_only = msg
                .content
                .iter()
                .all(|block| matches!(block, ContentBlock::Text { .. }));
            if !is_text_only || msg.content.is_empty() {
                return true;
            }
            let is_system_reminder = msg.content.iter().any(|block| {
                if let ContentBlock::Text { text, .. } = block {
                    text.contains("<system-reminder>")
                } else {
                    false
                }
            });
            if is_system_reminder {
                continue;
            }
            return true;
        }
        true
    }

    fn is_user_initiated(&self, messages: &[ChatMessage]) -> bool {
        let raw = Self::is_user_initiated_raw(messages);
        if !raw {
            return false;
        }
        let mode = self.premium_mode.load(std::sync::atomic::Ordering::Relaxed);
        match mode {
            2 => false,
            1 => {
                let count = self
                    .user_turn_count
                    .load(std::sync::atomic::Ordering::Relaxed);
                count == 0
            }
            _ => true,
        }
    }

    pub fn set_premium_mode(&self, mode: PremiumMode) {
        self.premium_mode
            .store(mode as u8, std::sync::atomic::Ordering::Relaxed);
        if mode != PremiumMode::Normal {
            jcode_base::logging::info(&format!("Copilot premium mode set to {:?}", mode));
        }
    }

    pub fn get_premium_mode(&self) -> PremiumMode {
        match self.premium_mode.load(std::sync::atomic::Ordering::Relaxed) {
            1 => PremiumMode::OnePerSession,
            2 => PremiumMode::Zero,
            _ => PremiumMode::Normal,
        }
    }

    async fn wait_for_init(&self) {
        if self.init_done.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        let notified = self.init_ready.notified();
        if self.init_done.load(std::sync::atomic::Ordering::Acquire) {
            return;
        }
        notified.await;
    }

    /// Get a valid Copilot bearer token, refreshing if expired
    async fn get_bearer_token(&self) -> Result<String> {
        {
            let guard = self.bearer_token.read().await;
            if let Some(ref token) = *guard
                && !token.is_expired()
            {
                return Ok(token.token.clone());
            }
        }

        // Need to refresh
        let new_token = copilot_auth::exchange_github_token_with_endpoints(
            &self.client,
            &self.github_token,
            &self.endpoints,
        )
        .await?;
        let token_str = new_token.token.clone();
        *self.bearer_token.write().await = Some(new_token);
        Ok(token_str)
    }

    fn should_refresh_bearer(status: reqwest::StatusCode, body: &str) -> bool {
        matches!(
            status,
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) && jcode_provider_core::recovery::turn_stop(body).is_none()
    }

    /// Build OpenAI-compatible messages array from our message format.
    fn build_messages(system: &str, messages: &[ChatMessage]) -> Vec<Value> {
        build_copilot_messages(system, messages)
    }

    /// Build OpenAI-compatible tools array.
    fn build_tools(tools: &[ToolDefinition]) -> Vec<Value> {
        build_copilot_tools(tools)
    }

    fn inference_url(&self, uses_responses_api: bool) -> String {
        format!(
            "{}/{}",
            self.endpoints.api_base,
            copilot_api_path(uses_responses_api)
        )
    }
}

#[cfg(test)]
mod catalog_tests;
#[cfg(test)]
#[path = "enterprise_tests.rs"]
mod enterprise_tests;
#[path = "lib_provider_impl.rs"]
mod provider_impl;
#[cfg(test)]
#[path = "copilot_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "canonical_payload_tests.rs"]
mod canonical_payload_tests;
