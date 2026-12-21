// Purpose: Exercise provider forks and session overrides and verify Claude system blocks and credential mode.
// Invariants: Use stub completions and ensure a later active provider switch cannot redirect an existing client.
// Outbound module/file tree:
// crates/jcode-base/src/sidecar_part_02_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar/response_helpers.rs
// ├── crates/jcode-base/src/sidecar_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
// ---- Provider-backed sidecar (works on ALL providers) -------------------

/// Minimal provider stub that echoes a fixed reply for `complete`, so the
/// default `complete_simple` path the sidecar uses can be exercised without
/// network access. Stands in for any of the 8 real providers.
struct StubProvider {
    name: &'static str,
    reply: String,
}

#[async_trait::async_trait]
impl crate::provider::Provider for StubProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        let reply = self.reply.clone();
        let stream =
            futures::stream::once(
                async move { Ok(jcode_message_types::StreamEvent::TextDelta(reply)) },
            );
        Ok(Box::pin(stream))
    }

    fn name(&self) -> &str {
        self.name
    }

    fn model(&self) -> String {
        format!("{}-model", self.name)
    }

    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(StubProvider {
            name: self.name,
            reply: self.reply.clone(),
        })
    }
}

/// Stub that records the model it was switched to.
struct SwitchableProvider(std::sync::Mutex<String>);
#[async_trait::async_trait]
impl crate::provider::Provider for SwitchableProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        anyhow::bail!("no network in tests")
    }

    fn name(&self) -> &str {
        "switchable"
    }

    fn model(&self) -> String {
        self.0.lock().unwrap().clone()
    }

    fn set_model(&self, model: &str) -> Result<()> {
        *self.0.lock().unwrap() = model.to_string();
        Ok(())
    }

    fn fork(&self) -> std::sync::Arc<dyn crate::provider::Provider> {
        std::sync::Arc::new(SwitchableProvider(std::sync::Mutex::new(self.model())))
    }
}

/// The local TUI end-of-session path builds its sidecar with
/// `for_session`, so a session's `/agents memory` choice must win over the
/// global default there too.
#[test]
fn session_sidecar_uses_session_memory_model_override() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _global_home = EnvVarGuard::set_path("JCODE_GLOBAL_HOME", temp.path());
    std::fs::write(
        temp.path().join("config.toml"),
        "[agents]\nmemory_model = \"global-memory-model\"\n",
    )
    .unwrap();
    crate::provider::set_active_provider(std::sync::Arc::new(SwitchableProvider(
        std::sync::Mutex::new("coordinator-model".into()),
    )));
    let mut session = crate::session::Session::create_with_id("sidecar_memory".into(), None, None);
    session.save_prepared().unwrap();
    session
        .set_agent_model_override("memory", Some("session-memory-model".into()))
        .unwrap();
    assert_eq!(
        Sidecar::for_session(&session).model_name(),
        "session-memory-model"
    );
    session.set_agent_model_override("memory", None).unwrap();
    assert_eq!(
        Sidecar::for_session(&session).model_name(),
        "global-memory-model"
    );
}

/// With NO OpenAI/Claude credentials, the sidecar must select the live
/// agent provider (the universal path) instead of failing. This is the core
/// guarantee that memory features work on every provider, not just two.
#[test]
fn sidecar_uses_active_provider_when_no_oauth_creds() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _openai = EnvVarGuard::unset("OPENAI_API_KEY");

    // Simulate running on a non-OpenAI/Claude provider (e.g. Gemini).
    crate::provider::set_active_provider(std::sync::Arc::new(StubProvider {
        name: "gemini",
        reply: "[2,1]".to_string(),
    }));

    let sidecar = Sidecar::with_configured_model(None);
    assert_eq!(
        sidecar.backend_name(),
        "provider",
        "with no OAuth creds, the sidecar must route through the active provider"
    );

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let out = rt
        .block_on(sidecar.complete("rank these", "1. a\n2. b"))
        .expect("provider-backed completion should succeed");
    assert_eq!(out, "[2,1]", "sidecar must return the provider's text");
}

#[test]
fn provider_sidecar_keeps_the_route_selected_at_construction() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _openai = EnvVarGuard::unset("OPENAI_API_KEY");

    crate::provider::set_active_provider(std::sync::Arc::new(StubProvider {
        name: "configured-profile",
        reply: "configured-profile-response".to_string(),
    }));
    let sidecar = Sidecar::with_configured_model(None);

    // Model switches and catalog refreshes can replace the process-global
    // provider while a background memory request is queued. Dispatch must
    // still use the exact profile fork selected above.
    crate::provider::set_active_provider(std::sync::Arc::new(StubProvider {
        name: "fallback-route",
        reply: "wrong-fallback-response".to_string(),
    }));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let out = rt
        .block_on(sidecar.complete("extract memories", "conversation"))
        .expect("provider-backed completion should retain its route");

    assert_eq!(sidecar.model_name(), "configured-profile-model");
    assert_eq!(out, "configured-profile-response");
}

/// Every provider jcode supports should drive the sidecar end-to-end via the
/// universal `complete_simple` path. We iterate over each provider label to
/// make the "works for ALL providers" guarantee explicit and regression-proof.
#[test]
fn sidecar_provider_path_works_for_all_providers() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp jcode home");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _openai = EnvVarGuard::unset("OPENAI_API_KEY");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    for provider in [
        "claude",
        "openai",
        "copilot",
        "antigravity",
        "gemini",
        "cursor",
        "bedrock",
        "openrouter",
    ] {
        crate::provider::set_active_provider(std::sync::Arc::new(StubProvider {
            name: provider,
            reply: "[1]".to_string(),
        }));
        let sidecar = Sidecar::with_configured_model(None);
        assert_eq!(
            sidecar.backend_name(),
            "provider",
            "{provider}: sidecar should use the provider path with no OAuth creds"
        );
        let out = rt
            .block_on(sidecar.complete("sys", "user"))
            .unwrap_or_else(|e| panic!("{provider}: provider-backed completion failed: {e}"));
        assert_eq!(out, "[1]", "{provider}: sidecar must echo provider output");
    }
}

#[test]
fn test_is_anthropic_oauth_forbidden() {
    // The exact error string the sidecar surfaces from a forbidden OAuth org.
    let forbidden = anyhow::anyhow!(
        "Claude API error (403 Forbidden): {{\"type\":\"error\",\"error\":{{\"type\":\"permission_error\",\"message\":\"OAuth authentication is currently not allowed for this organization.\"}}}}"
    );
    assert!(is_anthropic_oauth_forbidden(&forbidden));

    // Unrelated failures must NOT trigger the API-key fallback.
    assert!(!is_anthropic_oauth_forbidden(&anyhow::anyhow!(
        "Claude API error (401 Unauthorized): bad token"
    )));
    assert!(!is_anthropic_oauth_forbidden(&anyhow::anyhow!(
        "Failed to send request to Claude API"
    )));
    // A 403 from a permission_error (the organization gate) still counts even
    // if the human-readable message phrasing changes slightly.
    assert!(is_anthropic_oauth_forbidden(&anyhow::anyhow!(
        "Claude API error (403 Forbidden): {{\"error\":{{\"type\":\"permission_error\"}}}}"
    )));
}

#[test]
fn claude_serialized_builder_body_survives_request_drop() {
    for oauth in [false, true] {
        for system in ["", "be terse λ"] {
            let request = ClaudeMessagesRequest {
                model: "test-claude",
                max_tokens: 42,
                system: if oauth {
                    build_claude_system_param(system)
                } else {
                    build_claude_api_key_system_param(system)
                },
                messages: vec![ClaudeMessage {
                    role: "user",
                    content: "hello\n\"world\"",
                }],
            };
            let builder = reqwest::Client::new()
                .post("http://127.0.0.1/unused")
                .json(&request);
            drop(request);
            let built = builder.build().unwrap();
            let actual: serde_json::Value =
                serde_json::from_slice(built.body().unwrap().as_bytes().unwrap()).unwrap();
            let mut expected = serde_json::json!({
                "model": "test-claude", "max_tokens": 42,
                "messages": [{"role": "user", "content": "hello\n\"world\""}]
            });
            let mut blocks = Vec::new();
            if oauth {
                blocks
                    .push(serde_json::json!({"type": "text", "text": CLAUDE_OAUTH_BILLING_BLOCK}));
            }
            if !system.is_empty() {
                blocks.push(serde_json::json!({"type": "text", "text": system}));
            }
            if !blocks.is_empty() {
                expected["system"] = serde_json::json!(blocks);
            }
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn test_build_claude_api_key_system_param_omits_identity_spoof() {
    // API-key path carries no OAuth billing block.
    let none = build_claude_api_key_system_param("");
    assert!(none.is_none(), "empty system => no system param");

    let ClaudeApiSystem::Blocks(blocks) =
        build_claude_api_key_system_param("be terse").expect("system present");
    assert_eq!(blocks.len(), 1, "only the caller's system prompt is sent");
    assert_eq!(blocks[0].text, "be terse");

    // The OAuth builder adds only the billing block, no identity sentence.
    let ClaudeApiSystem::Blocks(oauth_blocks) =
        build_claude_system_param("be terse").expect("oauth system present");
    assert_eq!(oauth_blocks.len(), 2);
    assert_eq!(oauth_blocks[0].text, CLAUDE_OAUTH_BILLING_BLOCK);
    assert_eq!(oauth_blocks[1].text, "be terse");
    assert!(
        !oauth_blocks
            .iter()
            .any(|b| b.text.contains("You are Claude Code") || b.text.contains("Agent SDK")),
        "oauth path must not inject a Claude identity sentence"
    );
}

#[test]
fn test_anthropic_sidecar_prefers_api_key_respects_pinned_mode() {
    let _guard = crate::storage::lock_test_env();
    // Pinning the runtime to API-key mode must make the sidecar prefer the key.
    let _g = EnvVarGuard::set_path("JCODE_RUNTIME_PROVIDER", std::path::Path::new("claude-api"));
    assert!(
        anthropic_sidecar_prefers_api_key(),
        "claude-api runtime => prefer API key"
    );

    // Pinning to OAuth mode must NOT prefer the key.
    let _g2 = EnvVarGuard::set_path("JCODE_RUNTIME_PROVIDER", std::path::Path::new("claude"));
    assert!(
        !anthropic_sidecar_prefers_api_key(),
        "claude (oauth) runtime => do not force API key"
    );
}
