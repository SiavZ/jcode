// Purpose: Verify the native debug model choice applies route and reasoning together and rejects missing routes.
// Invariants: Keep a route and its reasoning effort as one choice and broadcast ModelChanged only for valid routes.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_model_choice/tests.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::provider::{EventStream, ModelRoute, Provider};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct TestProvider(Mutex<(Option<RouteSelection>, Option<String>)>);

fn route(method: &str) -> ModelRoute {
    ModelRoute {
        model: "gpt-future-catalog-2099".into(),
        provider: "test".into(),
        api_method: method.into(),
        available: true,
        detail: String::new(),
        catalog_metadata: None,
        cheapness: None,
        usage: None,
    }
}

#[async_trait]
impl Provider for TestProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        bail!("model control must never run inference")
    }
    fn name(&self) -> &str {
        "test"
    }
    fn model(&self) -> String {
        self.0
            .lock()
            .unwrap()
            .0
            .as_ref()
            .map_or("before", |route| &route.model)
            .to_string()
    }
    fn model_routes(&self) -> Vec<ModelRoute> {
        let mut placeholder = route("remote-catalog");
        placeholder.model = "amazon.nova-pro-v1:0".into();
        let mut claude_code = route("claude-code:claude-fox");
        claude_code.model = "claude-opus-5-5".into();
        vec![
            route("openai-oauth"),
            route("openai-api-key"),
            placeholder,
            claude_code,
        ]
    }
    fn available_models_display(&self) -> Vec<String> {
        vec![
            "gpt-future-catalog-2099".into(),
            "amazon.nova-pro-v1:0".into(),
        ]
    }
    fn set_route_selection(&self, selection: &RouteSelection) -> Result<()> {
        self.0.lock().unwrap().0 = Some(selection.clone());
        Ok(())
    }
    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        if !["low", "high"].contains(&effort) {
            bail!("unsupported level");
        }
        self.0.lock().unwrap().1 = Some(effort.into());
        if effort == "low" {
            bail!("simulated persistence failure");
        }
        Ok(())
    }
    fn reasoning_effort(&self) -> Option<String> {
        self.0.lock().unwrap().1.clone()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self::default())
    }
}

#[tokio::test]
async fn native_model_choice_keeps_route_and_reasoning_together_and_rejects_missing_routes() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            if let Some(home) = &self.0 {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _home = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider = Arc::new(TestProvider::default());
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let mut agent =
        Agent::new_with_initial_working_dir(provider.clone(), registry, home.path().to_str());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let selection = RouteSelection::from_model_route(&route("openai-api-key"));
    let mut choice = serde_json::json!({ "selection": selection, "reasoning_effort": "high" });
    let output: serde_json::Value =
        serde_json::from_str(&apply(&mut agent, &choice.to_string(), &tx).unwrap()).unwrap();
    assert_eq!(output["selection"], choice["selection"]);
    assert_eq!(output["reasoning_effort"], "high");
    assert_eq!(output["id"], selection.picker_choice_id());
    assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(|event| matches!(event, crate::protocol::ServerEvent::ModelChanged { reasoning_effort: Some(effort), .. } if effort == "high")));
    assert_eq!(
        provider.0.lock().unwrap().0.as_ref().unwrap().api_method,
        "openai-api-key"
    );
    choice["selection"]["model"] = "not-offered".into();
    assert!(
        apply(&mut agent, &choice.to_string(), &tx)
            .unwrap_err()
            .to_string()
            .contains("no longer available")
    );
    assert_eq!(agent.provider_model(), "gpt-future-catalog-2099");
    choice["selection"] =
        serde_json::to_value(RouteSelection::from_model_route(&route("openai-oauth"))).unwrap();
    for level in ["unsupported", "swarm"] {
        choice["reasoning_effort"] = level.into();
        assert!(
            apply(&mut agent, &choice.to_string(), &tx)
                .unwrap_err()
                .to_string()
                .contains("reasoning level offered")
        );
        assert_eq!(
            provider.0.lock().unwrap().0.as_ref().unwrap().api_method,
            "openai-api-key",
            "invalid levels cannot change the route"
        );
    }
    choice["reasoning_effort"] = "low".into();
    assert!(
        apply(&mut agent, &choice.to_string(), &tx)
            .unwrap_err()
            .to_string()
            .contains("actual reasoning is low")
    );
    assert!(
        std::iter::from_fn(|| rx.try_recv().ok()).any(
            |event| matches!(event, crate::protocol::ServerEvent::ModelChanged {
        route_selection: Some(route), reasoning_effort: Some(effort), ..
    } if route.api_method == "openai-oauth" && effort == "low")
        ),
        "a partial failure publishes the actual changed route and level"
    );

    let session = agent.session_id().to_owned();
    let agent = Arc::new(tokio::sync::Mutex::new(agent));
    let sessions = Arc::new(super::super::super::session_manager::SessionManager::new());
    sessions
        .write_for_test()
        .await
        .insert(session.clone(), agent.clone());
    let connections = Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::from([
        (
            "connection".into(),
            super::super::ClientConnectionInfo {
                client_id: "connection".into(),
                session_id: session.clone(),
                client_instance_id: None,
                debug_client_id: Some("native-token".into()),
                connected_at: std::time::Instant::now(),
                last_seen: std::time::Instant::now(),
                is_processing: false,
                current_tool_name: None,
                terminal_env: Vec::new(),
                supports_user_response: false,
                ask_user_tx: None,
                disconnect_tx: tokio::sync::mpsc::unbounded_channel().0,
            },
        ),
    ])));
    let members = Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new()));
    choice["selection"] = serde_json::to_value(selection).unwrap();
    choice["reasoning_effort"] = "high".into();
    assert!(
        handle(
            &choice.to_string(),
            Some(&session),
            &sessions,
            &connections,
            &members
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("Load client:model-options")
    );
    choice["client_id"] = "native-token".into();
    assert!(
        handle(&choice.to_string(), None, &sessions, &connections, &members)
            .await
            .is_err()
    );
    let busy = agent.lock().await;
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            handle(
                &choice.to_string(),
                Some(&session),
                &sessions,
                &connections,
                &members
            )
        )
        .await
        .unwrap()
        .unwrap_err()
        .to_string()
        .contains("busy")
    );
    drop(busy);
    tokio::task::yield_now().await;
    assert_eq!(
        provider.0.lock().unwrap().0.as_ref().unwrap().api_method,
        "openai-oauth",
        "a busy refusal must never queue a later mutation"
    );
    connections
        .write()
        .await
        .get_mut("connection")
        .unwrap()
        .debug_client_id = Some("reconnected-token".into());
    assert!(
        handle(
            &choice.to_string(),
            Some(&session),
            &sessions,
            &connections,
            &members
        )
        .await
        .is_err()
    );
    choice["client_id"] = "reconnected-token".into();
    connections
        .write()
        .await
        .get_mut("connection")
        .unwrap()
        .session_id = "another-conversation".into();
    assert!(
        handle(
            &choice.to_string(),
            Some(&session),
            &sessions,
            &connections,
            &members
        )
        .await
        .is_err()
    );
    connections
        .write()
        .await
        .get_mut("connection")
        .unwrap()
        .session_id = session.clone();
    handle(
        &choice.to_string(),
        Some(&session),
        &sessions,
        &connections,
        &members,
    )
    .await
    .unwrap();
    assert_eq!(
        provider.0.lock().unwrap().0.as_ref().unwrap().api_method,
        "openai-api-key"
    );
    let old_bedrock = jcode_env::var_os("JCODE_BEDROCK_ENABLE");
    crate::env::set_var("JCODE_BEDROCK_ENABLE", "1");
    crate::auth::AuthStatus::invalidate_cache();
    let native = crate::provider::remote_model_routes_fallback(
        Some("test"),
        &["amazon.nova-pro-v1:0".into()],
    );
    let selection = RouteSelection::from_model_route(
        native
            .iter()
            .find(|route| route.api_method == "bedrock" && route.available)
            .unwrap(),
    );
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let result = apply(
        &mut *agent.lock().await,
        &serde_json::json!({"selection": selection, "reasoning_effort": null}).to_string(),
        &tx,
    );
    match old_bedrock {
        Some(value) => crate::env::set_var("JCODE_BEDROCK_ENABLE", value),
        None => crate::env::remove_var("JCODE_BEDROCK_ENABLE"),
    }
    crate::auth::AuthStatus::invalidate_cache();
    assert!(
        result.is_ok(),
        "native fallback routes must be accepted: {result:?}"
    );

    // 30.11.2026: every level was refused on a saved Claude account's route.
    let mut claude_code = route("claude-code:claude-fox");
    claude_code.model = "claude-opus-5-5".into();
    choice["selection"] =
        serde_json::to_value(RouteSelection::from_model_route(&claude_code)).unwrap();
    let output: serde_json::Value = serde_json::from_str(
        &handle(
            &choice.to_string(),
            Some(&session),
            &sessions,
            &connections,
            &members,
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert_eq!(output["reasoning_effort"], "high");
}
