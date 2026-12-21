// Purpose: Expose Cursor completion streams, model switching, service tiers and persistent discovery through Provider.
// Invariants: Retain cached models on failed discovery and never infer the served model from the requested ID.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/command.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-cursor-runtime/src/prompt.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [test]
// ├── external: tokio [runtime]
// ├── external: tokio-stream [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// └── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
//! Cursor provider runtime (direct ChatService HTTP/2 streaming), moved out
//! of `jcode-base` so provider edits compile only this crate plus a binary
//! relink instead of rebuilding the base -> app-core -> tui spine. The
//! binary's composition root registers [`CursorCliProvider`] with
//! `jcode_base::provider::external` at startup.
//!
//! The pure model-catalog data (`AVAILABLE_MODELS`, `is_known_model`) stays in
//! `jcode_base::provider::cursor` because base's model-routing logic needs it
//! without a runtime.
//!
//! Response model attribution is currently unavailable: the decoded ChatService
//! and AgentService response schemas do not expose a verified served-model
//! field. Catalog IDs and AgentService's locally resolved request model are
//! request metadata, not evidence of which model answered. Do not emit
//! `StreamEvent::ResolvedModel` from those values. Unknown protobuf fields must
//! not be guessed to contain model identity.
#![deny(unsafe_code)]

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::Utc;
use jcode_base::auth::cursor as cursor_auth;
use jcode_base::provider::cursor::{AVAILABLE_MODELS, DEFAULT_MODEL};
use jcode_message_types::{Message, ToolDefinition};
use jcode_provider_core::{EventStream, NativeToolResult, NativeToolResultSender, Provider};
use serde::Deserialize;
use serde::Serialize;
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

mod agent_transport;
pub mod wire;

mod catalog;
mod command;
mod multiplexer;
mod prompt;
use catalog::*;
use command::run_native_text_command;
pub use multiplexer::{StreamGuard, ToolResultMultiplexer};
use prompt::{build_cli_prompt, canonical_input_payload};

async fn forward_turn(
    tx: mpsc::Sender<Result<jcode_message_types::StreamEvent>>,
    guard: StreamGuard,
    turn: impl Future<Output = Result<()>>,
) {
    // Consumer cancellation also covers credential resolution, handshakes,
    // receipt waits and a stream which never emits another byte.
    let result = tokio::select! {
        biased;
        _ = tx.closed() => return,
        result = turn => result,
    };
    drop(guard);
    if let Err(error) = result {
        let _ = tx.send(Err(error)).await;
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
struct PersistedCatalog {
    models: Vec<String>,
    fetched_at_rfc3339: String,
}

/// Write-only view that keeps the caller's model strings in place.
#[derive(Serialize)]
struct PersistedCatalogRef<'a> {
    models: &'a [String],
    fetched_at_rfc3339: String,
}

pub struct CursorCliProvider {
    client: reqwest::Client,
    model: Arc<RwLock<String>>,
    fetched_models: Arc<RwLock<Vec<String>>>,
    /// `/fast` override. `None` keeps the model's own default (Composer runs
    /// Fast, other models run Standard unless their id carries `-fast`).
    fast: Arc<RwLock<Option<bool>>>,
    multiplexer: ToolResultMultiplexer,
    result_tx: NativeToolResultSender,
    loop_started: Arc<std::sync::atomic::AtomicBool>,
    result_rx: Arc<Mutex<Option<mpsc::Receiver<NativeToolResult>>>>,
}

impl CursorCliProvider {
    fn persisted_catalog_path() -> Result<std::path::PathBuf> {
        Ok(jcode_base::storage::app_config_dir()?.join("cursor_models_cache.json"))
    }

    fn load_persisted_catalog() -> Option<PersistedCatalog> {
        let path = Self::persisted_catalog_path().ok()?;
        jcode_base::storage::read_json(&path)
            .ok()
            .filter(|catalog: &PersistedCatalog| !catalog.models.is_empty())
    }

    fn persist_catalog(models: &[String]) {
        if models.is_empty() {
            return;
        }
        let Ok(path) = Self::persisted_catalog_path() else {
            return;
        };
        let payload = PersistedCatalogRef {
            models,
            fetched_at_rfc3339: Utc::now().to_rfc3339(),
        };
        if let Err(error) = jcode_base::storage::write_json(&path, &payload) {
            jcode_base::logging::warn(&format!(
                "Failed to persist Cursor model catalog {}: {}",
                path.display(),
                error
            ));
        }
    }

    fn seed_cached_catalog(&self) {
        if let Some(catalog) = Self::load_persisted_catalog()
            && let Ok(mut models) = self.fetched_models.write()
        {
            *models = catalog.models;
        }
    }

    fn ensure_forwarder_loop(&self) {
        if !self
            .loop_started
            .swap(true, std::sync::atomic::Ordering::SeqCst)
            && let Ok(mut rx_opt) = self.result_rx.lock()
            && let Some(mut rx) = rx_opt.take()
        {
            let multiplexer = self.multiplexer.clone();
            tokio::spawn(async move {
                while let Some(result) = rx.recv().await {
                    if let Err(error) = multiplexer.dispatch(result) {
                        jcode_base::logging::warn(&error.to_string());
                    }
                }
            });
        }
    }

    pub fn new() -> Self {
        let model = jcode_env::var("JCODE_CURSOR_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
        let multiplexer = ToolResultMultiplexer::new();
        let (result_tx, result_rx) = mpsc::channel::<NativeToolResult>(64);
        let provider = Self {
            client: jcode_provider_core::shared_http_client(),
            model: Arc::new(RwLock::new(model)),
            fetched_models: Arc::new(RwLock::new(Vec::new())),
            fast: Arc::new(RwLock::new(None)),
            multiplexer,
            result_tx,
            loop_started: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            result_rx: Arc::new(Mutex::new(Some(result_rx))),
        };
        provider.seed_cached_catalog();
        provider
    }
}

impl Default for CursorCliProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Provider for CursorCliProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let prompt = build_cli_prompt(system, messages);
        let model = self
            .model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let payload = canonical_input_payload(&model, system, &prompt);
        let prompt_items = std::slice::from_ref(
            payload
                .get("prompt")
                .ok_or_else(|| anyhow::anyhow!("canonical payload is missing prompt"))?,
        );
        let system_value = payload.get("system").filter(|value| !value.is_null());
        jcode_provider_core::fingerprint::log_provider_canonical_input(
            "cursor",
            &model,
            "cursor_cli_prompt",
            &payload,
            prompt_items,
            system_value,
            None,
            Some(0),
            &[
                ("logical_message_count", messages.len().to_string()),
                ("advertised_tool_count", tools.len().to_string()),
            ],
        );
        let client = self.client.clone();
        let resume_session_id = resume_session_id.map(str::to_string);
        let (tx, rx) = mpsc::channel::<Result<jcode_message_types::StreamEvent>>(100);
        let stream_uuid = uuid::Uuid::new_v4().to_string();
        let (tool_result_tx, tool_result_rx) = mpsc::channel::<NativeToolResult>(16);
        let stream_guard = self.multiplexer.register(&stream_uuid, tool_result_tx);
        let tools = tools.to_vec();
        let system = system.to_string();
        self.ensure_forwarder_loop();
        let fast_override = *self
            .fast
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let model_catalog = self
            .fetched_models
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();

        tokio::spawn(async move {
            let turn = run_native_text_command(
                client,
                tx.clone(),
                &prompt,
                &model,
                fast_override,
                &model_catalog,
                None,
                resume_session_id.as_deref(),
                &stream_uuid,
                &tools,
                &system,
                tool_result_rx,
            );
            forward_turn(tx, stream_guard, turn).await;
        });

        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &'static str {
        "cursor"
    }

    fn model(&self) -> String {
        self.model
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        // See `strip_own_model_prefix`: `--provider cursor` routes through this
        // runtime directly, so session restore hands it `cursor:<model>`.
        let trimmed = jcode_provider_core::strip_own_model_prefix(model, "cursor:");
        if trimmed.is_empty() {
            anyhow::bail!("Cursor model cannot be empty");
        }
        *self
            .model
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = trimmed.to_string();
        Ok(())
    }

    fn available_models(&self) -> Vec<&'static str> {
        AVAILABLE_MODELS.to_vec()
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.available_models_display()
    }

    fn available_models_display(&self) -> Vec<String> {
        let dynamic = self
            .fetched_models
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        merge_cursor_models(&dynamic, &self.model())
    }

    fn model_routes(&self) -> Vec<jcode_provider_core::ModelRoute> {
        self.available_models_display()
            .into_iter()
            .map(|model| jcode_provider_core::ModelRoute {
                catalog_metadata: None,
                model,
                provider: "Cursor".to_string(),
                api_method: "cursor".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .collect()
    }

    async fn prefetch_models(&self) -> Result<()> {
        // Prefer the API key endpoint for backwards compatibility. When no
        // key is configured, use the same managed/IDE OAuth resolution as the
        // native AgentService transport. This is read-only and failures retain
        // the static and persisted fallback catalog.
        let fetched = if let Some(api_key) = runtime_cursor_api_key() {
            fetch_available_models(&self.client, CursorModelsAuth::ApiKey(&api_key)).await
        } else {
            match cursor_auth::resolve_direct_tokens(&self.client).await {
                Ok(tokens) => match fetch_agent_models(&self.client, &tokens.access_token).await {
                    Ok(models) if !models.is_empty() => Ok(models),
                    Ok(_) => {
                        fetch_available_models(
                            &self.client,
                            CursorModelsAuth::Bearer(&tokens.access_token),
                        )
                        .await
                    }
                    Err(agent_error) => fetch_available_models(
                        &self.client,
                        CursorModelsAuth::Bearer(&tokens.access_token),
                    )
                    .await
                    .with_context(|| {
                        format!("AgentService discovery also failed: {agent_error:#}")
                    }),
                },
                Err(error) => Err(error).context("no Cursor API key or OAuth credentials"),
            }
        };

        match fetched {
            Ok(models) => {
                if !models.is_empty() {
                    jcode_base::logging::info(&format!(
                        "Discovered Cursor models: {}",
                        models.join(", ")
                    ));
                    Self::persist_catalog(&models);
                    *self
                        .fetched_models
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = models;
                }
            }
            Err(err) => {
                jcode_base::logging::warn(&format!(
                    "Cursor model catalog refresh failed; keeping fallback list: {}",
                    err
                ));
                return Err(err);
            }
        }

        Ok(())
    }

    fn handles_tools_internally(&self) -> bool {
        true
    }

    fn supports_compaction(&self) -> bool {
        // complete_simple uses build_cli_prompt, which truncates long prompts.
        // Do not mark history summarized when the summary request can silently
        // omit its oldest messages. Enable only with a non-truncating path.
        false
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            client: self.client.clone(),
            model: Arc::new(RwLock::new(self.model())),
            fetched_models: self.fetched_models.clone(),
            fast: Arc::new(RwLock::new(
                *self
                    .fast
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()),
            )),
            multiplexer: self.multiplexer.clone(),
            result_tx: self.result_tx.clone(),
            loop_started: self.loop_started.clone(),
            result_rx: self.result_rx.clone(),
        })
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        self.ensure_forwarder_loop();
        Some(self.result_tx.clone())
    }

    /// Cursor carries speed as a separate `fast` model param rather than as a
    /// service tier, but `/fast` maps onto it naturally: `priority` pins Fast,
    /// `off` pins Standard. Report the effective state for the current model.
    fn service_tier(&self) -> Option<String> {
        let fast_override = *self
            .fast
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        agent_transport::resolve_model_id(&self.model(), fast_override)
            .fast
            .then(|| "priority".to_string())
    }

    fn set_service_tier(&self, service_tier: &str) -> Result<()> {
        let value = match service_tier.trim().to_ascii_lowercase().as_str() {
            "priority" | "fast" | "on" | "true" => Some(true),
            "off" | "standard" | "false" | "none" => Some(false),
            "default" | "auto" | "" => None,
            other => anyhow::bail!(
                "Unsupported Cursor speed '{other}'. Use 'priority' (fast) or 'off' (standard)."
            ),
        };
        *self
            .fast
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = value;
        Ok(())
    }

    fn available_service_tiers(&self) -> Vec<&'static str> {
        vec!["priority", "off"]
    }
}

#[cfg(test)]
mod catalog_persistence_tests {
    use super::*;

    #[test]
    fn borrowed_catalog_matches_owned_json_without_copying_models() {
        for models in [
            Vec::<String>::new(),
            vec![
                "future-cursor-model-2099".to_string(),
                "模型-🦀".to_string(),
                "escaped-\"model\"\\path\n\t".to_string(),
            ],
        ] {
            let timestamp = "2026-11-16T06:29:12.910+00:00";
            let legacy = PersistedCatalog {
                models: models.clone(),
                fetched_at_rfc3339: timestamp.to_string(),
            };
            let borrowed = PersistedCatalogRef {
                models: &models,
                fetched_at_rfc3339: timestamp.to_string(),
            };
            assert_eq!(borrowed.models.as_ptr(), models.as_ptr());
            for (view, source) in borrowed.models.iter().zip(&models) {
                assert!(std::ptr::eq(view, source));
                assert_eq!(view.as_ptr(), source.as_ptr());
            }
            assert_eq!(
                serde_json::to_vec(&borrowed).unwrap(),
                serde_json::to_vec(&legacy).unwrap()
            );
            assert_eq!(
                serde_json::to_vec_pretty(&borrowed).unwrap(),
                serde_json::to_vec_pretty(&legacy).unwrap()
            );
            let round_trip: PersistedCatalog =
                serde_json::from_slice(&serde_json::to_vec(&borrowed).unwrap()).unwrap();
            assert_eq!(round_trip.models, models);
            assert_eq!(round_trip.fetched_at_rfc3339, timestamp);
        }
    }
}

#[cfg(test)]
mod cursor_tests;
