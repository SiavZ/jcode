// Purpose: Isolate home and config files, provider variables and cached state for authentication tests.
// Invariants: Hold the environment lock, write owner-only credential fixtures and restore globals before releasing the sandbox.
// Outbound module/file tree:
// crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/test_sandbox.rs
// ├── ./crates/jcode-app-core/src/{account_slot_tests.rs, agent_tests_credential_route_tests.rs}
// ├── ./crates/jcode-app-core/src/{serverless_reverse_worker_tests.rs, serverless_runtime_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor_tests.rs, model_usage_tests.rs, prompting_profile_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{prompting_recovery_tests.rs, provider_metadata_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{retry_rollback_usage_tests.rs, serverless_route_safety_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/{swarm_reminder_tests.rs, turn_loops_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/compaction/{image_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent/response_recovery/{malformed_tool_call_recovery_tests.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{compile_remote.rs, mcp_remote_cache.rs, native_agent_route.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{session_accounts.rs, soft_interrupt_images.rs, system_prompt_reminder.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{tool_streaming.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/mcp_remote_cache/{refresh.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/native_agent_route/{serverless_relay.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/{replay_guard.rs, usage_history.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{api_routes.rs, identity.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/tool_streaming/{interleave.rs, usage.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, comm_session_inherited_policy_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{session_accounts_tests.rs, swarm_tests.rs, turn_failover_instance_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{usage_limit_resume_tests.rs}
// ├── ./crates/jcode-app-core/src/server/account_usage/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/comm_control_tests/{resume_bookkeeping.rs}
// ├── ./crates/jcode-app-core/src/server/comm_session_tests/{selection.rs, visible.rs}
// ├── ./crates/jcode-app-core/src/server/credential_watch/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/runtime_ssh_loops_tests/{interruption.rs, progress.rs}
// ├── ./crates/jcode-app-core/src/server/session_accounts_tests/{pinning.rs}
// ├── ./crates/jcode-app-core/src/server/turn_failover/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/exact_route/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/handoff/{vault_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/inference/{tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{inference_routing_tests.rs, routing_catalog_part_01.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/worker_callback_tests/{worker_rpcs.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{conversation_part_01.rs, hosted_search_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{rolling_handoff_tests.rs, route_restore_tests.rs, swarm_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/swarm_tests/{hosted_workers.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs, migrate_pin_identity_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{creation_policy_tests.rs, mcp_ordering_tests.rs, mcp_tests.rs}
// ├── ./crates/jcode-app-core/src/tool/{registry_mcp_ready_tests.rs, skill_generation_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_control_tests.rs, account_pin_tests.rs, account_pins_fixture_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_cli_completion_tests.rs, claude_external_refresh_part_1_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_refresh_tests.rs, claude_publication_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_refresh_transaction_part_1_tests.rs, claude_refresh_transaction_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_source_store_tests.rs, claude_usage_rotation_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_validation_refresh_tests.rs, mod.rs, muse_tests.rs, provider_keys_1_tests.rs}
// ├── ./crates/jcode-base/src/auth/{status_cache_tests.rs} ./crates/jcode-base/src/auth/account_store/{tests.rs}
// ├── ./crates/jcode-base/src/auth/claude_refresh_transaction_tests/{aliases.rs}
// ├── ./crates/jcode-base/src/auth/google/{tests.rs} ./crates/jcode-base/src/auth/lifecycle_tests/{activation_matrix.rs}
// ├── ./crates/jcode-base/src/auth/lifecycle_tests/{mod.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{openai_refresh_deadline.rs}
// ├── ./crates/jcode-base/src/auth/refresh_state/{tests.rs} ./crates/jcode-base/src/{instruction_sources_tests.rs}
// ├── ./crates/jcode-base/src/{provider_catalog_muse_tests.rs, soft_interrupt_store_tests.rs}
// ├── ./crates/jcode-base/src/mcp/{channel_project_tests.rs, trust_compat_tests.rs}
// ├── ./crates/jcode-base/src/provider/{multi_provider.rs} ./crates/jcode-base/src/provider/tests/{context_budget.rs}
// ├── ./crates/jcode-base/src/provider_catalog_tests/{models.rs}
// ├── ./crates/jcode-base/src/usage/{claude_refresh_source_tests.rs, credential_keys.rs, recovery.rs}
// ├── ./crates/jcode-provider-doctor/src/{lifecycle_driver.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_credentials_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{stream_runtime_tests.rs}
// ├── ./crates/jcode-provider-openrouter-runtime/src/{muse_native_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli_tests.rs, turn_recovery_tests.rs, turn_usage_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn_recovery_tests/{response_receipts.rs, tool_receipts.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn_usage_tests/{accepted_prompts.rs} ./crates/jcode-voice/src/{tests.rs}
// ├── ./src/cli/args/tests/{account_pins.rs} ./src/cli/auth_test/{live_verification.rs}
// ├── ./src/cli/cloud_group_tests/{activation.rs} ./src/cli/commands/report_info/{tests.rs} ./src/cli/login/{tests.rs}
// └── ./src/cli/login/tests/{claude_identity.rs}
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use crate::provider_catalog::{OpenAiCompatibleProfile, openai_compatible_profiles};

pub struct AuthTestSandbox {
    _lock: MutexGuard<'static, ()>,
    temp: tempfile::TempDir,
    saved_env: Vec<(String, Option<String>)>,
}

impl AuthTestSandbox {
    pub fn new() -> anyhow::Result<Self> {
        let lock = crate::storage::lock_test_env();
        let temp = tempfile::Builder::new()
            .prefix("jcode-auth-lifecycle-")
            .tempdir()?;
        let saved_env = tracked_env_vars()
            .into_iter()
            .map(|key| {
                let value = jcode_env::var(&key).ok();
                (key, value)
            })
            .collect::<Vec<_>>();

        for (key, _) in &saved_env {
            crate::env::remove_var(key);
        }

        std::fs::create_dir_all(temp.path().join("config").join("jcode"))?;
        std::fs::create_dir_all(temp.path().join("external"))?;
        crate::env::set_var("JCODE_HOME", temp.path());
        crate::provider_catalog::force_apply_openai_compatible_profile_env(None);
        reset_global_auth_state();

        Ok(Self {
            _lock: lock,
            temp,
            saved_env,
        })
    }

    pub fn root(&self) -> &Path {
        self.temp.path()
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root().join("config").join("jcode")
    }

    pub fn external_dir(&self) -> PathBuf {
        self.root().join("external")
    }

    pub fn env_file_path(&self, file_name: &str) -> PathBuf {
        self.config_dir().join(file_name)
    }

    pub fn write_env_file(
        &self,
        file_name: &str,
        env_key: &str,
        value: &str,
    ) -> anyhow::Result<PathBuf> {
        let path = self.env_file_path(file_name);
        std::fs::create_dir_all(self.config_dir())?;
        std::fs::write(&path, format!("{}={}\n", env_key, value))?;
        jcode_core::fs::set_permissions_owner_only(&path)?;
        reset_global_auth_state();
        Ok(path)
    }

    pub fn write_openai_compatible_api_key(
        &self,
        profile: OpenAiCompatibleProfile,
        value: &str,
    ) -> anyhow::Result<PathBuf> {
        let resolved = crate::provider_catalog::resolve_openai_compatible_profile(profile);
        self.write_env_file(&resolved.env_file, &resolved.api_key_env, value)
    }
}

impl Drop for AuthTestSandbox {
    fn drop(&mut self) {
        // Reset while JCODE_HOME still points at the sandbox; afterwards it
        // may resolve to the real ~/.jcode.
        reset_global_auth_state();
        for (key, value) in self.saved_env.drain(..) {
            if let Some(value) = value {
                crate::env::set_var(&key, value);
            } else {
                crate::env::remove_var(&key);
            }
        }
    }
}

fn reset_global_auth_state() {
    crate::auth::AuthStatus::invalidate_cache();
    crate::provider::clear_all_provider_unavailability_for_account();
    crate::provider::clear_all_model_unavailability_for_account();
}

fn tracked_env_vars() -> Vec<String> {
    let mut keys = [
        "JCODE_HOME",
        "JCODE_SERVERLESS_RUNTIME",
        "JCODE_SERVERLESS_GRANT",
        "JCODE_SERVERLESS_URL",
        "JCODE_SERVERLESS_PROVIDER",
        "JCODE_SERVERLESS_TENANT",
        "JCODE_SERVERLESS_STORED_PROVIDERS",
        "CLAUDE_CONFIG_DIR",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "JCODE_TRUSTED_EXTERNAL_AUTH_SOURCES",
        "JCODE_EXPERIMENTAL_MUSE_SUBSCRIPTION",
        "XDG_CONFIG_HOME",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_TRANSPORT_STATE",
        "JCODE_OPENROUTER_ALLOW_NO_AUTH",
        "JCODE_OPENROUTER_PROVIDER",
        "JCODE_OPENROUTER_NO_FALLBACK",
        "JCODE_OPENROUTER_MODEL",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_STATIC_MODELS",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_AUTH_HEADER_NAME",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_OPENAI_COMPAT_API_BASE",
        "JCODE_OPENAI_COMPAT_API_KEY_NAME",
        "JCODE_OPENAI_COMPAT_ENV_FILE",
        "JCODE_OPENAI_COMPAT_SETUP_URL",
        "JCODE_OPENAI_COMPAT_DEFAULT_MODEL",
        "JCODE_OPENAI_COMPAT_LOCAL_ENABLED",
        "JCODE_NAMED_PROVIDER_PROFILE",
        "JCODE_PROVIDER_PROFILE_ACTIVE",
        "JCODE_PROVIDER_PROFILE_NAME",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
        "OPENAI_API_KEY",
        "OPENROUTER_API_KEY",
        "ANTHROPIC_API_KEY",
        "AZURE_OPENAI_ENDPOINT",
        "AZURE_OPENAI_MODEL",
        "AZURE_OPENAI_API_KEY",
        "AZURE_OPENAI_USE_ENTRA",
        "GOOGLE_API_KEY",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "BEDROCK_API_KEY",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect::<std::collections::HashSet<_>>();

    for profile in openai_compatible_profiles() {
        keys.insert(profile.api_key_env.to_string());
    }

    let mut keys = keys.into_iter().collect::<Vec<_>>();
    keys.sort();
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_isolates_jcode_home_and_config_dir() {
        let sandbox = AuthTestSandbox::new().expect("sandbox");

        assert_eq!(
            jcode_env::var("JCODE_HOME").ok().as_deref(),
            Some(sandbox.root().to_str().unwrap())
        );
        assert_eq!(
            crate::storage::app_config_dir().unwrap(),
            sandbox.config_dir()
        );
        assert!(sandbox.config_dir().starts_with(sandbox.root()));
        assert!(sandbox.external_dir().starts_with(sandbox.root()));
        assert!(sandbox.external_dir().exists());
    }

    #[test]
    fn sandbox_openai_compatible_key_file_is_read_from_temp_config() {
        let sandbox = AuthTestSandbox::new().expect("sandbox");
        sandbox
            .write_openai_compatible_api_key(
                crate::provider_catalog::CEREBRAS_PROFILE,
                "test-cerebras-key",
            )
            .expect("write key");

        assert_eq!(
            crate::provider_catalog::load_api_key_from_env_or_config(
                "CEREBRAS_API_KEY",
                "cerebras.env",
            )
            .as_deref(),
            Some("test-cerebras-key")
        );
        assert!(sandbox.env_file_path("cerebras.env").exists());
    }
}
