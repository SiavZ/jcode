// Purpose: Bind an existing Claude session and reset conversation state on installed provider runtimes.
// Invariants: Reset collects failures across runtimes before reporting an error and includes installed compatible profiles.
// Outbound module/file tree:
// crates/jcode-base/src/provider/conversation_lifecycle.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/conversation_lifecycle.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-base/src/provider/provider_impl.rs

//! Conversation lifecycle operations shared by all instantiated runtime slots.
use super::*;

impl MultiProvider {
    pub(super) fn bind_existing_claude_session(&self, session_id: &str) {
        self.with_claude_code(|provider| provider.bind_session(session_id));
    }

    /// Claude Code keeps reporting background tasks after a model switch away
    /// from it, so bind it whenever it exists.
    pub(super) fn with_claude_code(&self, bind: impl FnOnce(&dyn Provider)) {
        if let Some(provider) = self.claude_code_provider() {
            bind(provider.as_ref());
        }
    }

    pub(super) async fn reset_existing_conversation_state(
        &self,
        replace_history: bool,
    ) -> Result<()> {
        // Do not create lazy providers or hold synchronous locks across awaits.
        let mut providers = Vec::new();
        for slot in [
            &self.anthropic,
            &self.openai,
            &self.copilot_api,
            &self.antigravity,
            &self.gemini,
            &self.cursor,
            &self.claude_code,
            &self.openrouter,
        ] {
            if let Some(provider) = slot.read().unwrap_or_else(|p| p.into_inner()).clone() {
                providers.push(provider);
            }
        }
        if let Some(provider) = self
            .bedrock
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            providers.push(provider as Arc<dyn Provider>);
        }
        providers.extend(
            self.openai_compatible_profiles
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .values()
                .cloned(),
        );
        // Reset every slot even on failure: inactive children must not keep the
        // discarded future alive until the user switches back to that provider.
        let mut errors = Vec::new();
        for provider in providers {
            let reset = if replace_history {
                provider.reset_conversation_state()
            } else {
                provider.reset_native_session()
            };
            if let Err(error) = reset.await {
                errors.push(format!("{}: {error:#}", provider.name()));
            }
        }
        if !errors.is_empty() {
            anyhow::bail!(
                "Could not reset provider conversation state: {}",
                errors.join("; ")
            );
        }
        Ok(())
    }
}
