// Purpose: Supply controllable provider catalogs and login delays and verify compact refresh notifications.
// Invariants: Serialize environment overrides, restore prior values and wait for the final catalog activity with a timeout.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control/catalog_activity.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/account_invalidation.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/account_switch.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/auth_selection.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/broadcast.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/gateway_renewal.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/model_catalog.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/model_in_place.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/provider_hints.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/refresh_order.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/route_selection.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/catalog_scheduler.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/provider_control_tests.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/account_invalidation.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/account_switch.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/auth_selection.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/broadcast.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/model_catalog.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/provider_hints.rs
// ├── crates/jcode-app-core/src/server/provider_control_tests/refresh_order.rs
// └── crates/jcode-app-core/src/server/provider_control_tests/route_selection.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, ModelRoute, Provider, catalog_scheduler::AuthRefreshGuard};
use crate::tool::Registry;
use async_trait::async_trait;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::RwLock as StdRwLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex as StdMutex, MutexGuard as StdMutexGuard};

async fn recv_final_catalog_notification(rx: &mut mpsc::UnboundedReceiver<ServerEvent>) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            match rx
                .recv()
                .await
                .expect("client event channel should stay open")
            {
                ServerEvent::Notification {
                    notification_type:
                        NotificationType::Message {
                            scope: Some(scope), ..
                        },
                    message,
                    ..
                } if scope == "catalog_activity" && message.contains("Model ready:") => {
                    break message;
                }
                _ => continue,
            }
        }
    })
    .await
    .expect("expected final auth catalog notification")
}

#[path = "provider_control_tests/account_invalidation.rs"]
mod account_invalidation;

#[test]
fn compact_auth_catalog_activity_reports_changed_and_unchanged_in_two_lines() {
    let changed = ModelCatalogRefreshSummary {
        model_count_before: 33,
        model_count_after: 37,
        models_added: 14,
        models_removed: 10,
        route_count_before: 33,
        route_count_after: 38,
        routes_added: 24,
        routes_removed: 19,
        routes_changed: 3,
        ..ModelCatalogRefreshSummary::default()
    };
    let changed_message =
        format_auth_catalog_refresh_complete(Some("OpenAI"), Some("gpt-5.6-sol"), &changed, false);
    assert_eq!(changed_message.lines().count(), 2);
    assert!(changed_message.contains("OpenAI catalog changed"));
    assert!(changed_message.contains("models +14/-10"));
    assert!(changed_message.contains("routes +24/-19/~3"));

    let unchanged = ModelCatalogRefreshSummary {
        model_count_before: 37,
        model_count_after: 37,
        route_count_before: 38,
        route_count_after: 38,
        ..ModelCatalogRefreshSummary::default()
    };
    let unchanged_message = format_auth_catalog_refresh_complete(
        Some("OpenAI"),
        Some("gpt-5.6-sol"),
        &unchanged,
        false,
    );
    assert_eq!(unchanged_message.lines().count(), 2);
    assert!(unchanged_message.contains("OpenAI catalog unchanged: 37 models, 38 routes"));
}

#[derive(Default)]
struct AuthChangeMockState {
    logged_in: StdRwLock<bool>,
    selected_model: StdRwLock<Option<String>>,
    account_pin: StdRwLock<Option<crate::provider::AccountPin>>,
    route_provider: StdRwLock<String>,
    route_api_method: StdRwLock<String>,
    routes_override: StdRwLock<Option<Vec<ModelRoute>>>,
    expose_selected_model_in_routes: StdRwLock<bool>,
    auth_refresh_delay_ms: AtomicUsize,
    auth_refresh_pending: Arc<AtomicUsize>,
    complete_calls: AtomicUsize,
    complete_models: StdMutex<Vec<String>>,
}

struct AuthChangeMockProvider {
    state: Arc<AuthChangeMockState>,
}

impl AuthChangeMockProvider {
    fn new() -> Self {
        let state = AuthChangeMockState {
            route_provider: StdRwLock::new("MockAuth".to_string()),
            route_api_method: StdRwLock::new("mock-auth".to_string()),
            expose_selected_model_in_routes: StdRwLock::new(true),
            ..AuthChangeMockState::default()
        };
        Self {
            state: Arc::new(state),
        }
    }
}

#[async_trait]
impl Provider for AuthChangeMockProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        self.state.complete_calls.fetch_add(1, Ordering::SeqCst);
        self.state
            .complete_models
            .lock()
            .unwrap()
            .push(self.model());
        let stream = futures::stream::iter([
            Ok(StreamEvent::TextDelta("ok".to_string())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ]);
        Ok(Box::pin(stream) as Pin<Box<dyn futures::Stream<Item = _> + Send>>)
    }

    fn name(&self) -> &str {
        "mock-auth"
    }

    fn model(&self) -> String {
        if let Some(model) = self.state.selected_model.read().unwrap().clone() {
            return model;
        }

        if *self.state.logged_in.read().unwrap() {
            "logged-in-model".to_string()
        } else {
            "logged-out-model".to_string()
        }
    }

    fn available_models_display(&self) -> Vec<String> {
        if let Some(routes) = self.state.routes_override.read().unwrap().as_ref() {
            return routes.iter().map(|route| route.model.clone()).collect();
        }
        let mut models = if *self.state.logged_in.read().unwrap() {
            vec!["logged-in-model".to_string(), "second-model".to_string()]
        } else {
            vec!["logged-out-model".to_string()]
        };

        if *self.state.expose_selected_model_in_routes.read().unwrap()
            && let Some(model) = self.state.selected_model.read().unwrap().clone()
            && !models.iter().any(|candidate| candidate == &model)
        {
            models.insert(0, model);
        }

        models
    }

    fn available_models_for_switching(&self) -> Vec<String> {
        self.available_models_display()
    }

    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        let model = model.trim();
        let model = model
            .split_once(':')
            .map(|(_, model)| model)
            .unwrap_or(model)
            .trim();
        if model.is_empty() {
            anyhow::bail!("model cannot be empty");
        }

        *self.state.selected_model.write().unwrap() = Some(model.to_string());
        Ok(())
    }

    fn set_route_selection(
        &self,
        selection: &crate::provider::RouteSelection,
    ) -> anyhow::Result<()> {
        self.set_model(&selection.routed_model_spec())?;
        *self.state.account_pin.write().unwrap() = selection
            .account_label()
            .map(|label| crate::provider::AccountPin::new(label, None));
        Ok(())
    }

    fn account_pin(
        &self,
        kind: crate::provider::AccountProviderKind,
    ) -> Option<crate::provider::AccountPin> {
        (kind == crate::provider::AccountProviderKind::OpenAi)
            .then(|| self.state.account_pin.read().unwrap().clone())
            .flatten()
    }

    fn set_account_pin(
        &self,
        kind: crate::provider::AccountProviderKind,
        pin: Option<crate::provider::AccountPin>,
    ) -> anyhow::Result<()> {
        assert_eq!(kind, crate::provider::AccountProviderKind::OpenAi);
        if pin.as_ref().is_some_and(|pin| pin.label == "missing") {
            anyhow::bail!("No saved account named missing");
        }
        *self.state.account_pin.write().unwrap() = pin;
        Ok(())
    }

    fn model_routes(&self) -> Vec<ModelRoute> {
        if let Some(routes) = self.state.routes_override.read().unwrap().as_ref() {
            return routes.clone();
        }
        let provider = self.state.route_provider.read().unwrap().clone();
        let api_method = self.state.route_api_method.read().unwrap().clone();
        self.available_models_display()
            .into_iter()
            .map(|model| ModelRoute {
                catalog_metadata: None,
                model,
                provider: provider.clone(),
                api_method: api_method.clone(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .collect()
    }

    fn on_auth_changed(&self) {
        let delay_ms = self.state.auth_refresh_delay_ms.load(Ordering::Acquire);
        if delay_ms == 0 {
            *self.state.logged_in.write().unwrap() = true;
            crate::bus::Bus::global().publish_models_updated();
            return;
        }

        let pending = AuthRefreshGuard::start(&self.state.auth_refresh_pending);
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms as u64)).await;
            *state.logged_in.write().unwrap() = true;
            crate::bus::Bus::global().publish_models_updated();
            drop(pending);
        });
    }

    fn auth_model_refresh_pending(&self) -> bool {
        self.state.auth_refresh_pending.load(Ordering::Acquire) > 0
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            state: Arc::clone(&self.state),
        })
    }
}

/// Shared process-wide lock: env vars are global, so a private mutex here would
/// race every other env-mutating test (issue #593).
fn lock_env() -> StdMutexGuard<'static, ()> {
    crate::storage::lock_test_env()
}

struct EnvGuard {
    saved: Vec<(&'static str, Option<String>)>,
    _temp_home: tempfile::TempDir,
    _lock: StdMutexGuard<'static, ()>,
}

impl EnvGuard {
    /// Save and clear the given env vars, and redirect `JCODE_HOME` to a fresh
    /// empty temp dir for the lifetime of the guard.
    ///
    /// The temp home keeps these tests hermetic: provider activation reads
    /// on-disk model catalog caches (`~/.jcode/cache/<profile>_models.json`) to
    /// pick a profile's newest default model, so without an isolated home the
    /// host's real caches leak in and a stale or non-chat model (e.g. Groq's
    /// `canopylabs/orpheus-*` TTS) can be auto-selected, breaking the test on
    /// developer machines while passing on clean CI.
    fn save(keys: &[&'static str]) -> Self {
        let lock = lock_env();
        let mut all_keys: Vec<&'static str> = keys.to_vec();
        if !all_keys.contains(&"JCODE_HOME") {
            all_keys.push("JCODE_HOME");
        }
        let saved = all_keys
            .iter()
            .map(|key| (*key, jcode_env::var(key).ok()))
            .collect();
        for key in &all_keys {
            crate::env::remove_var(key);
        }
        let temp_home = tempfile::tempdir().expect("create temp JCODE_HOME");
        crate::env::set_var("JCODE_HOME", temp_home.path());
        Self {
            saved,
            _temp_home: temp_home,
            _lock: lock,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

#[path = "provider_control_tests/auth_selection.rs"]
mod auth_selection;

#[path = "provider_control_tests/model_catalog.rs"]
mod model_catalog;

#[path = "provider_control_tests/account_switch.rs"]
mod account_switch;
#[path = "provider_control_tests/broadcast.rs"]
mod broadcast;
#[path = "provider_control_tests/gateway_renewal.rs"]
mod gateway_renewal;
#[path = "provider_control_tests/model_in_place.rs"]
mod model_in_place;
#[path = "provider_control_tests/provider_hints.rs"]
mod provider_hints;
#[path = "provider_control_tests/refresh_order.rs"]
mod refresh_order;
#[path = "provider_control_tests/route_selection.rs"]
mod route_selection;
