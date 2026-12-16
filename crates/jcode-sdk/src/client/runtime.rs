// Purpose: Read model routes, runtime information, files and todos and forward account configuration.
// Invariants: Runtime commands preserve correlated errors and never replay a rejected request.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/types.rs
// └── crates/jcode-todo-policy/src/lib.rs
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/client.rs
// └── crates/jcode-sdk/src/sdk_tests/parity.rs
use super::*;

impl JcodeClient {
    /// Models this session can switch to, and which one is serving it.
    pub fn list_models(&self, session_id: &str) -> Result<(Vec<String>, Option<String>)> {
        match self
            .request_ok(ApiRequest::ListModels {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::Models {
                models, current, ..
            } => Ok((models, current)),
            other => Err(unexpected("models", &other)),
        }
    }

    /// Runtime identity, route catalog, protocol metadata, and a live health
    /// check for a session.
    pub fn runtime_command(
        &self,
        session_id: &str,
        command: jcode_harness_api::RuntimeCommand,
        args: Vec<String>,
    ) -> Result<jcode_harness_api::RuntimeCommandOutput> {
        // Hello capabilities describe a point-in-time probe. A busy daemon may
        // omit this capability temporarily, and an updated bridge can recheck
        // it without disturbing the attached session. Send the typed request
        // once and let the bridge enforce support before forwarding it.
        match self
            .request_ok(ApiRequest::RuntimeCommand {
                session_id: session_id.into(),
                command,
                args,
            })?
            .event
        {
            ApiEvent::RuntimeCommandResult {
                session_id,
                command,
                data,
                message,
            } => Ok(jcode_harness_api::RuntimeCommandOutput {
                session_id,
                command,
                data,
                message,
            }),
            other => Err(unexpected("runtime_command_result", &other)),
        }
    }

    pub fn get_runtime_info(&self, session_id: &str) -> Result<RuntimeInfo> {
        self.ping()?;
        match self
            .request_ok(ApiRequest::GetRuntimeInfo {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::RuntimeInfo {
                session_id,
                provider,
                model,
                reasoning_effort,
                auth_method,
                account_label,
                routes,
            } => {
                let mut providers = Vec::new();
                if let Some(provider) = provider.as_ref() {
                    providers.push(provider.clone());
                }
                for route in &routes {
                    if !providers.contains(&route.provider) {
                        providers.push(route.provider.clone());
                    }
                }
                Ok(RuntimeInfo {
                    server: self.server.clone(),
                    protocol_version: API_VERSION_MAJOR,
                    capabilities: self.capabilities.clone(),
                    healthy: true,
                    session_id,
                    provider,
                    model,
                    reasoning_effort,
                    auth_method,
                    account_label,
                    providers,
                    routes,
                })
            }
            other => Err(unexpected("runtime_info", &other)),
        }
    }

    /// Persist an API key in jcode's owner-only provider store and hot-reload
    /// provider credentials.
    pub fn set_api_key(&self, provider: &str, api_key: &str) -> Result<()> {
        match self
            .request_ok(ApiRequest::SetApiKey {
                provider: provider.to_string(),
                api_key: api_key.to_string(),
            })?
            .event
        {
            ApiEvent::CredentialUpdated { .. } => Ok(()),
            other => Err(unexpected("credential_updated", &other)),
        }
    }

    /// Reload credentials saved by an out-of-band OAuth login. This does not
    /// send a chat message or transport any credential material.
    pub fn notify_auth_changed(&self, provider: &str) -> Result<()> {
        match self
            .request_ok(ApiRequest::NotifyAuthChanged {
                provider: provider.to_string(),
            })?
            .event
        {
            ApiEvent::Ok => Ok(()),
            other => Err(unexpected("ok", &other)),
        }
    }

    /// Tell the daemon a banked usage reset was redeemed for one subscription
    /// login (`claude` or `openai`), so it refetches quota instead of keeping a
    /// pre-reset cooldown. Carries no credentials and never redeems anything.
    pub fn invalidate_usage(&self, provider: &str, account_label: Option<&str>) -> Result<()> {
        match self
            .request_ok(ApiRequest::InvalidateUsage {
                provider: provider.to_string(),
                account_label: account_label.map(str::to_string),
            })?
            .event
        {
            ApiEvent::Ok => Ok(()),
            other => Err(unexpected("ok", &other)),
        }
    }

    /// Remove a persisted API-key credential and hot-reload provider
    /// credentials.
    pub fn clear_api_key(&self, provider: &str) -> Result<()> {
        match self
            .request_ok(ApiRequest::ClearApiKey {
                provider: provider.to_string(),
            })?
            .event
        {
            ApiEvent::CredentialUpdated { .. } => Ok(()),
            other => Err(unexpected("credential_updated", &other)),
        }
    }

    /// Read one UTF-8 file under the session working directory.
    pub fn read_file(
        &self,
        session_id: &str,
        path: &str,
        max_bytes: Option<u64>,
    ) -> Result<FileContent> {
        match self
            .request_ok(ApiRequest::ReadFile {
                session_id: session_id.to_string(),
                path: path.to_string(),
                max_bytes,
            })?
            .event
        {
            ApiEvent::FileContent {
                path,
                content,
                size,
                truncated,
                ..
            } => Ok(FileContent {
                path,
                content,
                size,
                truncated,
            }),
            other => Err(unexpected("file_content", &other)),
        }
    }

    /// Find files by case-insensitive path substring under the session root.
    pub fn find_files(
        &self,
        session_id: &str,
        query: &str,
        limit: Option<u32>,
    ) -> Result<Vec<String>> {
        match self
            .request_ok(ApiRequest::FindFiles {
                session_id: session_id.to_string(),
                query: query.to_string(),
                limit,
            })?
            .event
        {
            ApiEvent::Files { paths, .. } => Ok(paths),
            other => Err(unexpected("files", &other)),
        }
    }

    /// Search UTF-8 files under the session root for a literal string.
    pub fn search_text(
        &self,
        session_id: &str,
        query: &str,
        options: SearchTextOptions,
    ) -> Result<Vec<TextMatch>> {
        match self
            .request_ok(ApiRequest::SearchText {
                session_id: session_id.to_string(),
                query: query.to_string(),
                path: options.path,
                limit: options.limit,
            })?
            .event
        {
            ApiEvent::TextMatches { matches, .. } => Ok(matches),
            other => Err(unexpected("text_matches", &other)),
        }
    }

    /// Read safe filesystem metadata for a path under the session root.
    /// The session's persisted todo state for the auto-poke and quality-gate
    /// policy. Requires the `todo_state` capability.
    pub fn todo_state(&self, session_id: &str) -> Result<jcode_todo_policy::TodoSnapshot> {
        match self
            .request_ok(ApiRequest::GetTodoState {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::TodoState { state, .. } => Ok(state),
            other => Err(unexpected("todo_state", &other)),
        }
    }

    /// Apply a follow-up decision's persistent effects. A no-op when empty.
    pub fn ack_todo_follow_up(
        &self,
        session_id: &str,
        effects: jcode_todo_policy::TodoEffects,
    ) -> Result<()> {
        if effects.is_empty() {
            return Ok(());
        }
        self.request_ok(ApiRequest::AckTodoFollowUp {
            session_id: session_id.to_string(),
            effects,
        })
        .map(drop)
    }

    pub fn file_status(&self, session_id: &str, path: &str) -> Result<FileStatus> {
        match self
            .request_ok(ApiRequest::FileStatus {
                session_id: session_id.to_string(),
                path: path.to_string(),
            })?
            .event
        {
            ApiEvent::FileStatus {
                path,
                exists,
                kind,
                size,
                modified_ms,
                ..
            } => Ok(FileStatus {
                path,
                exists,
                kind,
                size,
                modified_ms,
            }),
            other => Err(unexpected("file_status", &other)),
        }
    }
}
