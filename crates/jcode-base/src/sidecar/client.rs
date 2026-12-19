// Purpose: Choose a session-aware completion backend and run relevance, contradiction and memory extraction prompts.
// Invariants: Keep the provider fork selected at construction and account for provider completion usage on success or failure.
// Outbound module/file tree:
// crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/agent_models.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar/transport.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/sidecar/client.rs
// ├── crates/jcode-base/src/sidecar.rs
// ├── crates/jcode-base/src/sidecar_part_01_tests.rs
// └── crates/jcode-base/src/sidecar_part_02_tests.rs
use super::*;
use crate::auth;

impl Sidecar {
    /// Create a new sidecar client, auto-selecting the best available backend.
    /// Prefers OpenAI (GPT-5.6 Luna with no reasoning) if creds exist, falls back to Claude.
    pub fn new() -> Self {
        let configured_model = crate::config::config().agents.memory_model.clone();
        Self::with_configured_model(configured_model)
    }

    pub fn for_session(session: &crate::session::Session) -> Self {
        let model = session
            .effective_agent_model("memory", crate::config::Config::load().agents.memory_model);
        let inherit = model.as_deref() == Some("inherit");
        let model = if inherit {
            session.model.clone()
        } else {
            model
        };
        if let Some(model) = model.as_deref()
            && let Some(provider) = crate::provider::active_provider_fork()
        {
            let request = if inherit {
                crate::provider::MultiProvider::model_switch_request_for_session_route(
                    model,
                    session.provider_key.as_deref(),
                    session.route_api_method.as_deref(),
                )
            } else {
                model.to_string()
            };
            if crate::provider::set_model_with_auth_refresh(provider.as_ref(), &request).is_ok() {
                return Self {
                    client: crate::provider::shared_http_client(),
                    model: provider.model(),
                    max_tokens: DEFAULT_MAX_TOKENS,
                    backend: SidecarBackend::Provider,
                    provider: Some(provider),
                    reasoning_override: None,
                };
            }
        }
        // No live routing provider: retain extraction auto-selection as fallback
        // for unsupported coordinator models and strip transport prefixes for
        // the dedicated OpenAI/Claude clients.
        let model = model.map(|model| {
            model
                .split_once(':')
                .map(|(_, id)| id.to_string())
                .unwrap_or(model)
        });
        Self::with_configured_model(model)
    }

    pub(super) fn with_configured_model(configured_model: Option<String>) -> Self {
        let (backend, model, provider) = if let Some(model) = configured_model {
            match crate::provider::provider_for_model(&model) {
                Some("openai") => (SidecarBackend::OpenAI, model, None),
                Some("claude") => (SidecarBackend::Claude, model, None),
                _ => {
                    crate::logging::warn(&format!(
                        "Ignoring unsupported memory sidecar model override '{}'; expected an OpenAI or Claude model",
                        model
                    ));
                    Self::auto_select_backend()
                }
            }
        } else {
            Self::auto_select_backend()
        };

        Self {
            client: crate::provider::shared_http_client(),
            model,
            max_tokens: DEFAULT_MAX_TOKENS,
            backend,
            provider,
            reasoning_override: None,
        }
    }

    /// Pick the best available sidecar backend.
    ///
    /// Preference order:
    /// 1. OpenAI GPT-5.6 Luna at reasoning=none if Codex creds exist.
    /// 2. Claude haiku (dedicated fast/cheap OAuth path) if Claude creds exist.
    /// 3. The live agent provider (works for EVERY provider jcode supports:
    ///    Copilot, Antigravity, Gemini, Cursor, Bedrock, OpenRouter, and even
    ///    OpenAI/Claude API-key setups), dispatched via `complete_simple`.
    ///
    /// Only when no provider is registered at all do we fall back to Claude,
    /// which then fails on use with a clear credentials error.
    fn auto_select_backend() -> (
        SidecarBackend,
        String,
        Option<Arc<dyn crate::provider::Provider>>,
    ) {
        if auth::codex::load_credentials().is_ok() {
            (
                SidecarBackend::OpenAI,
                SIDECAR_OPENAI_MODEL.to_string(),
                None,
            )
        } else if auth::claude::load_credentials().is_ok() {
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        } else if let Some(provider) = crate::provider::active_provider_fork() {
            // Dispatch through whatever provider the user is running on. The
            // model string is informational here; the provider already has the
            // user's selected model and routes accordingly.
            (SidecarBackend::Provider, provider.model(), Some(provider))
        } else {
            // No credentials and no live provider: default to Claude so the
            // eventual error message is actionable.
            (
                SidecarBackend::Claude,
                SIDECAR_CLAUDE_MODEL.to_string(),
                None,
            )
        }
    }

    /// Whether a usable LLM backend is actually reachable for the sidecar right
    /// now. Unlike [`Sidecar::auto_select_backend`] this does NOT fall back to a
    /// Claude placeholder when nothing is logged in: it returns `true` only when
    /// real Codex/Claude credentials exist or a live agent provider is
    /// registered.
    ///
    /// Re-evaluated live (reads credentials/provider state on each call) so that
    /// adding or removing a login is reflected without a restart. This is the
    /// signal the memory system uses to decide whether the LLM precision judge
    /// can run; if it returns `false`, memory's sidecar mode is treated as
    /// unavailable rather than silently degrading to the no-LLM path.
    pub fn llm_backend_available() -> bool {
        auth::codex::load_credentials().is_ok()
            || auth::claude::load_credentials().is_ok()
            || crate::provider::active_provider_fork().is_some()
    }

    /// Return the currently selected sidecar model name.
    pub fn model_name(&self) -> &str {
        &self.model
    }

    /// Construct a sidecar pinned to a specific Claude model (used by the
    /// memory recall benchmark judge so the relevance labels come from a strong,
    /// fixed model regardless of the user's configured memory model).
    pub fn with_claude_model(model: impl Into<String>) -> Self {
        Self {
            client: crate::provider::shared_http_client(),
            model: model.into(),
            max_tokens: DEFAULT_MAX_TOKENS,
            backend: SidecarBackend::Claude,
            provider: None,
            reasoning_override: None,
        }
    }

    /// Construct a sidecar pinned to a specific OpenAI model via Codex/OpenAI
    /// OAuth, with an optional explicit reasoning effort (e.g. "none"/"minimal"
    /// for no-thinking). Used by the memory recall benchmark judge.
    pub fn with_openai_model(model: impl Into<String>, reasoning_effort: Option<String>) -> Self {
        Self {
            client: crate::provider::shared_http_client(),
            model: model.into(),
            max_tokens: DEFAULT_MAX_TOKENS,
            backend: SidecarBackend::OpenAI,
            provider: None,
            reasoning_override: reasoning_effort,
        }
    }

    /// Return the currently selected backend label.
    pub fn backend_name(&self) -> &'static str {
        match self.backend {
            SidecarBackend::OpenAI => "openai",
            SidecarBackend::Claude => "claude",
            SidecarBackend::Provider => "provider",
        }
    }

    /// Simple completion - send a prompt, get a response.
    /// Routes to the correct API based on the detected backend.
    pub async fn complete(&self, system: &str, user_message: &str) -> Result<String> {
        match self.backend {
            SidecarBackend::OpenAI => self.complete_openai(system, user_message).await,
            SidecarBackend::Claude => self.complete_claude(system, user_message).await,
            SidecarBackend::Provider => self.complete_via_provider(system, user_message).await,
        }
    }

    /// Complete via the live agent provider (`complete_simple_with_usage`).
    ///
    /// This is the universal path: it works for every provider jcode supports,
    /// because `complete_simple_with_usage` is a default method on `Provider` that
    /// collects the streamed `TextDelta`s into a single string. The provider was
    /// forked at construction time, so it carries the user's selected model.
    async fn complete_via_provider(&self, system: &str, user_message: &str) -> Result<String> {
        let provider = self.provider.as_ref().context(
            "No active provider registered for sidecar; memory features require a logged-in provider",
        )?;
        let (text, usage) = provider
            .complete_simple_with_usage(user_message, system)
            .await
            .inspect_err(|error| {
                crate::telemetry::record_simple_completion_failure_usage(
                    None,
                    crate::telemetry::UsageSource::Sidecar,
                    error,
                );
            })
            .context("Sidecar completion via active provider failed")?;
        crate::telemetry::record_simple_completion_usage(
            None,
            provider.name(),
            &provider.model(),
            crate::telemetry::UsageSource::Sidecar,
            usage,
        );
        Ok(text)
    }
    /// Check if a memory is relevant to the current context
    /// Returns (is_relevant, explanation)
    pub async fn check_relevance(
        &self,
        memory_content: &str,
        current_context: &str,
    ) -> Result<(bool, String)> {
        let system = r#"You are a memory relevance checker. Your job is to determine if a stored memory is relevant to the current context.

Respond in this exact format:
RELEVANT: yes/no
REASON: <brief explanation>

Be conservative - only say "yes" if the memory would actually be useful for the current task."#;

        let prompt = format!(
            "## Stored Memory\n{}\n\n## Current Context\n{}\n\nIs this memory relevant to the current context?",
            memory_content, current_context
        );

        let response = self.complete(system, &prompt).await?;

        // Parse response
        let mut is_relevant = false;
        for line in response.lines() {
            let line = line.trim();
            if line.len() >= 9 && line[..9].eq_ignore_ascii_case("relevant:") {
                let value = line[9..].trim();
                is_relevant = value.eq_ignore_ascii_case("yes") || value.starts_with("yes");
                break;
            }
        }
        let reason = response
            .lines()
            .find(|line| line.to_lowercase().starts_with("reason:"))
            .map(|line| line.trim_start_matches(|c: char| !c.is_alphabetic()).trim())
            .unwrap_or(&response)
            .to_string();

        Ok((is_relevant, reason))
    }

    /// Check if new information contradicts existing information
    /// Returns true if the two statements are contradictory
    pub async fn check_contradiction(
        &self,
        new_content: &str,
        existing_content: &str,
    ) -> Result<bool> {
        let system = "You are a contradiction detector. Given two statements, determine if the new information directly contradicts the existing information. Reply with exactly YES or NO.";

        let prompt = format!(
            "## Existing Information\n{}\n\n## New Information\n{}\n\nDoes the new information contradict the existing information?",
            existing_content, new_content
        );

        let response = self.complete(system, &prompt).await?;
        let trimmed = response.trim().to_uppercase();
        Ok(trimmed.starts_with("YES"))
    }

    /// Extract memories from a session transcript
    pub async fn extract_memories(&self, transcript: &str) -> Result<Vec<ExtractedMemory>> {
        self.extract_memories_with_existing(transcript, &[]).await
    }

    /// Extract memories from a session transcript, aware of what's already stored.
    pub async fn extract_memories_with_existing(
        &self,
        transcript: &str,
        existing: &[String],
    ) -> Result<Vec<ExtractedMemory>> {
        let mut system = String::from(
            r#"You are a memory extraction assistant. Extract important NEW learnings from the conversation that should be remembered for future sessions.

Categories (use EXACTLY one of these):
- fact: Technical facts about the codebase, architecture, patterns, dependencies, tools, environment
- preference: User preferences, workflow habits, UX expectations, coding style, conventions, how they want the assistant to behave
- correction: Mistakes that were corrected, bugs found and fixed, wrong assumptions, things the user corrected
- entity: Named entities worth tracking - people, projects, services, repos, teams

Categorization rules:
- If it describes what the USER WANTS or HOW THEY LIKE THINGS, it is "preference", not "fact"
- If it describes a BUG FIX or MISTAKE, it is "correction", not "fact"
- "fact" is for objective technical information about code/systems, not user behavior

IMPORTANT - Do NOT extract:
- Transient debugging details, compile errors, or intermediate build steps
- Specific commit hashes, git operations, or "changes were committed/pushed" details
- Line-by-line code changes like "X was updated to Y in file Z" - these belong in git history, not memory
- Self-evident project context (e.g., the project name, repo URL, language) that is already in the system prompt
- Redundant variations of information already known (check the "Already known" list carefully)

Quality bar: Only extract information that would ACTUALLY BE USEFUL if recalled in a future session on a different topic. Ask: "Would a developer benefit from knowing this weeks from now?"

For each memory, output in this format (one per line):
CATEGORY|CONTENT|TRUST

Where:
- CATEGORY is one of: fact, preference, correction, entity
- CONTENT is a concise statement (1-2 sentences max, under 200 characters preferred)
- TRUST is one of: high (user stated), medium (observed), low (inferred)

Output ONLY the formatted lines, no other text. If no NEW memories worth extracting, output nothing."#,
        );

        if !existing.is_empty() {
            system.push_str("\n\nAlready known (do NOT re-extract these or close paraphrases):\n");
            for mem in existing.iter().take(80) {
                system.push_str("- ");
                system.push_str(crate::util::truncate_str(mem, 150));
                system.push('\n');
            }
        }

        let response = self.complete(&system, transcript).await?;

        let memories = response
            .lines()
            .filter(|line| line.contains('|'))
            .filter_map(|line| {
                let parts: Vec<&str> = line.split('|').collect();
                if parts.len() >= 3 {
                    Some(ExtractedMemory {
                        category: parts[0].trim().to_lowercase(),
                        content: parts[1].trim().to_string(),
                        trust: parts[2].trim().to_lowercase(),
                    })
                } else {
                    None
                }
            })
            .collect();

        Ok(memories)
    }
}

impl Default for Sidecar {
    fn default() -> Self {
        Self::new()
    }
}
