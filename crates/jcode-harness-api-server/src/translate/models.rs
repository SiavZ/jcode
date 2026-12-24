// Purpose: Translate model, context and effort controls and maintain the provider route and usage snapshot.
// Invariants: An empty catalog is authoritative. Provider switches clear stale effort and usage observations survive delayed snapshots.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs
// ├── crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// └── crates/jcode-harness-api-server/src/translate_tests/model_identity.rs

use super::*;

impl BridgeState {
    pub(super) fn list_models_request(&mut self, api_id: u64) -> Vec<Outbound> {
        // Attach pushes the catalog, but a client that asks in the
        // same breath as attaching can beat it. Returning an empty
        // list would look like "no models exist", so ask the daemon
        // and answer when the catalog lands.
        if !self.model_catalog_loaded {
            let id = self.legacy_id();
            self.pending_simple.push((id, api_id, SimpleKind::Models));
            return vec![Outbound::Legacy(
                json!({"type": "get_model_catalog", "id": id, "subscribe_usage_updates": true}),
            )];
        }
        vec![Outbound::Reply(ServerFrame::reply(
            api_id,
            ApiEvent::Models {
                session_id: self.session(),
                models: self.available_models.clone(),
                current: self.current_model.clone(),
            },
        ))]
    }

    pub(super) fn get_runtime_info_request(&mut self, api_id: u64) -> Vec<Outbound> {
        if !self.model_catalog_loaded {
            let id = self.legacy_id();
            self.pending_simple
                .push((id, api_id, SimpleKind::RuntimeInfo));
            return vec![Outbound::Legacy(
                json!({"type": "get_model_catalog", "id": id, "subscribe_usage_updates": true}),
            )];
        }
        vec![Outbound::Reply(ServerFrame::reply(
            api_id,
            self.runtime_info(),
        ))]
    }

    pub(super) fn set_context_cap_request(
        &mut self,
        api_id: u64,
        request: &Value,
    ) -> Vec<Outbound> {
        let cap = &request["max_context_tokens"];
        if !cap.is_null() && Self::token_count(cap).is_none() {
            return Self::error_reply(
                api_id,
                ErrorCode::InvalidRequest,
                "max_context_tokens must be a non-negative integer or null",
            );
        }
        let id = self.legacy_id();
        self.pending_simple
            .push((id, api_id, SimpleKind::ContextCap));
        vec![Outbound::Legacy(json!({
            "type": "set_context_cap", "id": id,
            "session_id": request["session_id"],
            "max_context_tokens": cap,
        }))]
    }

    pub(super) fn set_model_request(&mut self, api_id: u64, request: &Value) -> Vec<Outbound> {
        let model = request["model"].as_str().unwrap_or("");
        if model.is_empty() {
            return vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::InvalidRequest,
                    message: "set_model needs a non-empty `model`".into(),
                },
            ))];
        }
        let id = self.legacy_id();
        self.pending_simple.push((id, api_id, SimpleKind::Model));
        vec![Outbound::Legacy(json!({
            "type": "set_model",
            "id": id,
            "model": model,
        }))]
    }

    pub(super) fn set_reasoning_effort_request(
        &mut self,
        api_id: u64,
        request: &Value,
    ) -> Vec<Outbound> {
        let effort = request["effort"].as_str().unwrap_or("");
        if effort.is_empty() {
            return vec![Outbound::Reply(ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::InvalidRequest,
                    message: "set_reasoning_effort needs a non-empty `effort`".into(),
                },
            ))];
        }
        let id = self.legacy_id();
        self.pending_simple
            .push((id, api_id, SimpleKind::ReasoningEffort));
        vec![Outbound::Legacy(json!({
            "type": "set_reasoning_effort",
            "id": id,
            "effort": effort,
        }))]
    }

    pub(super) fn context_cap_changed_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let reply_to = self.take_simple(id, SimpleKind::ContextCap);
        let changed = ApiEvent::ContextCapChanged {
            session_id: event["session_id"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| self.session()),
            max_context_tokens: Self::token_count(&event["max_context_tokens"]).filter(|n| *n != 0),
            effective_budget: Self::token_count(&event["effective_budget"]).unwrap_or(0),
        };
        let mut frames = vec![ServerFrame::event(changed.clone())];
        if let Some(api_id) = reply_to {
            frames.push(ServerFrame::reply(api_id, changed));
        }
        frames
    }

    pub(super) fn model_changed_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        let reply_to = self.take_simple(id, SimpleKind::Model);
        // The daemon reports a rejected switch in-band, as an `error`
        // field on the success event rather than as an error frame.
        // Relayed as a real error so a client sees a failed request
        // instead of a silent no-op that leaves the picker wrong.
        if let Some(error) = event["error"].as_str() {
            let frame = ApiEvent::Error {
                code: ErrorCode::InvalidRequest,
                message: error.to_string(),
            };
            return match reply_to {
                Some(api_id) => vec![ServerFrame::reply(api_id, frame)],
                None => vec![],
            };
        }
        if let Some(model) = event["model"].as_str() {
            self.current_model = Some(model.to_string());
        }
        if let Some(provider) = event["provider_name"].as_str() {
            self.note_provider(provider);
        }
        self.note_credential(event);
        // Newer daemons report the effort the switched-to model runs
        // with (`null` when the switch cleared it). Older ones omit
        // the key, so the cached value is kept as before.
        if event.get("reasoning_effort").is_some() {
            self.current_effort = event["reasoning_effort"].as_str().map(str::to_string);
        }
        let info = ApiEvent::ModelInfo {
            session_id: self.session(),
            provider: self.current_provider.clone(),
            model: self.current_model.clone(),
            reasoning_effort: self.current_effort.clone(),
            auth_method: self.current_credential.clone(),
            account_label: self.current_account.clone(),
        };
        // Both a reply and a broadcast: the caller needs its request
        // resolved, and every other client watching the session needs
        // to know the model moved under them.
        match reply_to {
            Some(api_id) => vec![
                ServerFrame::reply(api_id, ApiEvent::Ok),
                ServerFrame::event(info),
            ],
            None => vec![ServerFrame::event(info)],
        }
    }

    pub(super) fn reasoning_effort_changed_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        // Remember the new effort even when the change was requested by
        // another client, so later identity events stay truthful.
        // A success without `effort` means the provider now runs with
        // none (e.g. `none` normalised away), which is also a change.
        let changed = event["error"].as_str().is_none() && {
            let effort = event["effort"].as_str().map(str::to_string);
            let model = event["model"].as_str().map(str::to_string);
            let moved = self.current_effort != effort
                || model
                    .as_ref()
                    .is_some_and(|m| self.current_model.as_ref() != Some(m));
            self.current_effort = effort;
            if let Some(model) = model {
                self.current_model = Some(model);
            }
            moved
        };
        // A successful change is also broadcast as identity, mirroring
        // model_changed: every attached client needs to know the
        // effort moved under it, not only the one that asked.
        let info = changed.then(|| {
            ServerFrame::event(ApiEvent::ModelInfo {
                session_id: self.session(),
                provider: self.current_provider.clone(),
                model: self.current_model.clone(),
                reasoning_effort: self.current_effort.clone(),
                auth_method: self.current_credential.clone(),
                account_label: self.current_account.clone(),
            })
        });
        let Some(api_id) = self.take_simple(id, SimpleKind::ReasoningEffort) else {
            return info.into_iter().collect();
        };
        match event["error"].as_str() {
            Some(error) => vec![ServerFrame::reply(
                api_id,
                ApiEvent::Error {
                    code: ErrorCode::InvalidRequest,
                    message: error.to_string(),
                },
            )],
            None => std::iter::once(ServerFrame::reply(api_id, ApiEvent::Ok))
                .chain(info)
                .collect(),
        }
    }

    pub(super) fn model_usage_updated_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        let route = &event["route"];
        let (Some(model), Some(provider), Some(api_method), Ok(usage)) = (
            route["model"].as_str(),
            route["provider"].as_str(),
            route["api_method"].as_str(),
            serde_json::from_value::<jcode_harness_api::ModelUsage>(route["usage"].clone()),
        ) else {
            return vec![];
        };
        let observed = self
            .model_usage_updates
            .entry((model.into(), provider.into(), api_method.into()))
            .or_default();
        observed.merge_observation(&usage);
        for cached in &mut self.available_routes {
            if model == cached.model
                && provider == cached.provider
                && api_method == cached.api_method
            {
                cached
                    .usage
                    .get_or_insert_with(Default::default)
                    .merge_observation(observed);
            }
        }
        vec![ServerFrame::event(self.runtime_info())]
    }

    pub(super) fn available_models_updated_event(&mut self, event: &Value) -> Vec<ServerFrame> {
        self.note_models(event);
        vec![
            ServerFrame::event(self.model_info(self.session(), event)),
            ServerFrame::event(self.runtime_info()),
        ]
    }

    /// Read provider/model identity out of any legacy event that carries the
    /// `provider_name`/`provider_model` pair (the catalog reply and the
    /// available-models push both do).
    /// Remember the catalog carried by any legacy event that has one.
    ///
    /// The daemon reports models on attach and on every change; caching here
    /// is what lets `list_models` answer without a round trip.
    pub(super) fn note_models(&mut self, event: &Value) {
        self.model_catalog_loaded = true;
        if let Some(models) = event["available_models"].as_array() {
            let names: Vec<String> = models
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect();
            self.available_models = names;
        }
        if let Some(model) = event["provider_model"].as_str() {
            self.current_model = Some(model.to_string());
        }
        if let Some(provider) = event["provider_name"].as_str() {
            self.note_provider(provider);
        }
        self.note_credential(event);
        if event.get("reasoning_effort").is_some() {
            self.current_effort = event["reasoning_effort"].as_str().map(str::to_string);
        }
        if let Some(routes) = event["available_model_routes"].as_array() {
            self.available_routes = routes
                .iter()
                .filter_map(|route| {
                    Some(ModelRouteInfo {
                        model: route["model"].as_str()?.to_string(),
                        provider: route["provider"].as_str()?.to_string(),
                        api_method: route["api_method"].as_str()?.to_string(),
                        available: route["available"].as_bool().unwrap_or(false),
                        detail: route["detail"].as_str().unwrap_or("").to_string(),
                        usage: serde_json::from_value(route["usage"].clone()).unwrap_or(None),
                    })
                })
                .collect();
            for route in &mut self.available_routes {
                if let Some(usage) = self.model_usage_updates.get(&(
                    route.model.clone(),
                    route.provider.clone(),
                    route.api_method.clone(),
                )) {
                    route
                        .usage
                        .get_or_insert_with(Default::default)
                        .merge_observation(usage);
                }
            }
        }
    }

    fn note_provider(&mut self, provider: &str) {
        if self.current_provider.as_deref() != Some(provider) {
            // Effort is provider-specific. ModelChanged and auth pushes can
            // omit it, so never carry the previous provider's setting across.
            self.current_effort = None;
        }
        self.current_provider = Some(provider.to_string());
    }

    /// Remember the credential the daemon resolved, when the event says.
    /// Older daemons omit the key, which keeps the last known value.
    fn note_credential(&mut self, event: &Value) {
        if let Some(credential) = event.get("resolved_credential") {
            self.current_credential = credential.as_str().map(str::to_string);
        }
        if let Some(label) = event.get("provider_oauth_account_label") {
            self.current_account = label
                .as_str()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string);
        }
    }

    pub(super) fn runtime_info(&self) -> ApiEvent {
        ApiEvent::RuntimeInfo {
            session_id: self.session(),
            provider: self.current_provider.clone(),
            model: self.current_model.clone(),
            reasoning_effort: self.current_effort.clone(),
            auth_method: self.current_credential.clone(),
            account_label: self.current_account.clone(),
            routes: self.available_routes.clone(),
        }
    }

    pub(super) fn model_info(&self, session_id: String, event: &Value) -> ApiEvent {
        ApiEvent::ModelInfo {
            session_id,
            provider: event["provider_name"].as_str().map(str::to_string),
            model: event["provider_model"].as_str().map(str::to_string),
            reasoning_effort: event["reasoning_effort"]
                .as_str()
                .map(str::to_string)
                .or_else(|| self.current_effort.clone()),
            auth_method: self.current_credential.clone(),
            account_label: self.current_account.clone(),
        }
    }
}
