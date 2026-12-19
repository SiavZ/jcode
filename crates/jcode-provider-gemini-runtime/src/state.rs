// Purpose: Cache Gemini runtime state by authentication route and configured project, onboarding Code Assist accounts as needed.
// Invariants: Skip onboarding for API keys, validate eligibility before tier selection and cache only successfully initialized state.
// Outbound module/file tree:
// crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-provider-gemini-runtime/src/http.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// ├── crates/jcode-provider-gemini/src/onboarding.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini-runtime/src/state.rs
// ├── crates/jcode-provider-gemini-runtime/src/gemini_tests.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib.rs
// └── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
use super::*;

impl GeminiProvider {
    pub(super) async fn ensure_state(&self) -> Result<GeminiRuntimeState> {
        let key = Self::state_key();
        let mut guard = self.state.lock().await;
        if let Some(cached) = guard.as_ref()
            && cached.key == key
        {
            return Ok(cached.state.clone());
        }
        // The Developer API key path is stateless: there is no Code Assist
        // project/onboarding handshake, so synthesize a lightweight session.
        let state = if key.api_key {
            GeminiRuntimeState {
                project_id: String::new(),
                session_id: Uuid::new_v4().to_string(),
            }
        } else {
            self.setup_runtime_state().await?
        };
        *guard = Some(CachedGeminiState {
            key,
            state: state.clone(),
        });
        Ok(state)
    }

    pub(super) fn state_key() -> GeminiStateKey {
        let api_key = matches!(Self::auth_mode(), GeminiAuthMode::ApiKey(_));
        GeminiStateKey {
            api_key,
            project: if api_key {
                None
            } else {
                gemini_auth::cloud_project()
            },
        }
    }

    async fn setup_runtime_state(&self) -> Result<GeminiRuntimeState> {
        let project_id_env = gemini_auth::cloud_project();
        let metadata = client_metadata(project_id_env.clone());
        let load_req = load_code_assist_request(project_id_env.clone(), metadata.clone());
        let load_res: LoadCodeAssistResponse = match self
            .post_json(&Self::base_url(), "loadCodeAssist", &load_req)
            .await
        {
            Ok(response) => response,
            Err(err) if is_vpc_sc_error(&err) => LoadCodeAssistResponse {
                current_tier: Some(GeminiUserTier {
                    id: Some("standard-tier".to_string()),
                    name: None,
                    is_default: None,
                }),
                allowed_tiers: None,
                ineligible_tiers: None,
                cloudaicompanion_project: None,
                paid_tier: None,
            },
            Err(err) => {
                return Err(err).context("Gemini Code Assist setup failed during loadCodeAssist");
            }
        };

        validate_load_code_assist_response(&load_res)?;
        if let Some(err) = retired_individual_tier_error(&load_res, project_id_env.is_some()) {
            return Err(err);
        }

        let project_id = if load_res.current_tier.is_some() {
            if let Some(project_id) = load_res.cloudaicompanion_project.clone() {
                project_id
            } else if let Some(project_id) = project_id_env.clone() {
                project_id
            } else {
                return Err(ineligible_or_project_error(&load_res));
            }
        } else {
            let tier = choose_onboard_tier(&load_res);
            let onboard_req = if tier.id.as_deref() == Some(USER_TIER_FREE) {
                OnboardUserRequest {
                    tier_id: tier.id.clone(),
                    cloudaicompanion_project: None,
                    metadata: Some(ClientMetadata {
                        ide_type: "IDE_UNSPECIFIED",
                        platform: "PLATFORM_UNSPECIFIED",
                        plugin_type: "GEMINI",
                        duet_project: None,
                    }),
                }
            } else {
                OnboardUserRequest {
                    tier_id: tier.id.clone(),
                    cloudaicompanion_project: project_id_env.clone(),
                    metadata: Some(metadata.clone()),
                }
            };
            let mut lro: LongRunningOperationResponse = self
                .post_json(&Self::base_url(), "onboardUser", &onboard_req)
                .await
                .context("Gemini Code Assist onboarding failed")?;
            while !lro.done.unwrap_or(false) {
                let op_name = lro.name.clone().ok_or_else(|| {
                    anyhow::anyhow!("Gemini onboarding returned no operation name")
                })?;
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                lro = self
                    .get_operation(&op_name)
                    .await
                    .context("Gemini onboarding polling failed")?;
            }

            if let Some(project_id) = lro
                .response
                .and_then(|response| response.cloudaicompanion_project)
                .and_then(|project| project.id)
            {
                project_id
            } else if let Some(project_id) = project_id_env.clone() {
                project_id
            } else {
                return Err(ineligible_or_project_error(&load_res));
            }
        };

        Ok(GeminiRuntimeState {
            project_id,
            session_id: Uuid::new_v4().to_string(),
        })
    }
}
