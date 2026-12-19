// Purpose: Delegate reasoning effort, service tier, transport and native compaction settings.
// Invariants: Advertise only supported runtime options and retain setter errors when a selection is unavailable.
// Outbound module/file tree:
// crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/runtime_options.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-base/src/provider/provider_impl.rs
use super::*;

impl MultiProvider {
    pub(super) fn runtime_reasoning_effort(&self) -> Option<String> {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .and_then(|provider| provider.reasoning_effort()),
            ActiveProvider::OpenAI => self.openai_provider().and_then(|o| o.reasoning_effort()),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .and_then(|a| a.reasoning_effort()),
            ActiveProvider::Copilot => self.copilot_provider().and_then(|o| o.reasoning_effort()),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .and_then(|o| o.reasoning_effort()),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .and_then(|o| o.reasoning_effort()),
            _ => None,
        }
    }

    pub(super) fn runtime_set_reasoning_effort(&self, effort: &str) -> Result<()> {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .ok_or_else(|| anyhow::anyhow!("Anthropic provider not available"))?
                .set_reasoning_effort(effort),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .ok_or_else(|| anyhow::anyhow!("OpenAI provider not available"))?
                .set_reasoning_effort(effort),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .ok_or_else(|| anyhow::anyhow!("Antigravity provider not available"))?
                .set_reasoning_effort(effort),
            ActiveProvider::Copilot => self
                .copilot_provider()
                .ok_or_else(|| anyhow::anyhow!("Copilot provider not available"))?
                .set_reasoning_effort(effort),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .ok_or_else(|| anyhow::anyhow!("Claude Code provider not available"))?
                .set_reasoning_effort(effort),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .ok_or_else(|| anyhow::anyhow!("OpenAI-compatible provider not available"))?
                .set_reasoning_effort(effort),
            _ => Err(anyhow::anyhow!(
                "Reasoning effort is only supported for OpenAI, Anthropic, Antigravity, and compatible reasoning models"
            )),
        }
    }

    pub(super) fn runtime_available_efforts(&self) -> Vec<&'static str> {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .map(|provider| provider.available_efforts())
                .unwrap_or_default(),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.available_efforts())
                .unwrap_or_default(),
            ActiveProvider::Antigravity => self
                .antigravity_provider()
                .map(|a| a.available_efforts())
                .unwrap_or_default(),
            ActiveProvider::OpenRouter => self
                .active_openrouter_execution_provider()
                .map(|o| o.available_efforts())
                .unwrap_or_default(),
            ActiveProvider::Copilot => match self.copilot_provider() {
                Some(provider) => provider.available_efforts(),
                None => vec![],
            },
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|o| o.available_efforts())
                .unwrap_or_default(),
            _ => vec![],
        }
    }

    pub(super) fn runtime_input_token_limit(&self) -> usize {
        self.active_runtime_provider()
            .map_or(DEFAULT_CONTEXT_LIMIT, |provider| {
                let context = provider.context_window();
                match provider.input_token_limit() {
                    0 => context,
                    input => input.min(context),
                }
            })
    }

    pub(super) fn runtime_service_tier(&self) -> Option<String> {
        match self.active_provider() {
            ActiveProvider::Claude => self.anthropic_provider().and_then(|a| a.service_tier()),
            ActiveProvider::OpenAI => self.openai_provider().and_then(|o| o.service_tier()),
            ActiveProvider::Cursor => self.cursor_provider().and_then(|c| c.service_tier()),
            _ => None,
        }
    }

    pub(super) fn runtime_set_service_tier(&self, service_tier: &str) -> Result<()> {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .ok_or_else(|| anyhow::anyhow!("Anthropic provider not available"))?
                .set_service_tier(service_tier),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .ok_or_else(|| anyhow::anyhow!("OpenAI provider not available"))?
                .set_service_tier(service_tier),
            ActiveProvider::Cursor => self
                .cursor_provider()
                .ok_or_else(|| anyhow::anyhow!("Cursor provider not available"))?
                .set_service_tier(service_tier),
            _ => Err(anyhow::anyhow!(
                "Service tier switching is only supported for OpenAI models, Cursor models, and Claude Opus 4.8"
            )),
        }
    }

    pub(super) fn runtime_available_service_tiers(&self) -> Vec<&'static str> {
        match self.active_provider() {
            ActiveProvider::Claude => self
                .anthropic_provider()
                .map(|a| a.available_service_tiers())
                .unwrap_or_default(),
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.available_service_tiers())
                .unwrap_or_default(),
            ActiveProvider::Cursor => self
                .cursor_provider()
                .map(|c| c.available_service_tiers())
                .unwrap_or_default(),
            ActiveProvider::ClaudeCode => self
                .claude_code_provider()
                .map(|c| c.available_service_tiers())
                .unwrap_or_default(),
            _ => vec![],
        }
    }

    pub(super) fn runtime_native_compaction_mode(&self) -> Option<String> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self
                .openai_provider()
                .and_then(|o| o.native_compaction_mode()),
            _ => None,
        }
    }

    pub(super) fn runtime_native_compaction_threshold_tokens(&self) -> Option<usize> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self
                .openai_provider()
                .and_then(|o| o.native_compaction_threshold_tokens()),
            _ => None,
        }
    }

    pub(super) fn runtime_set_transport(&self, transport: &str) -> Result<()> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self
                .openai_provider()
                .ok_or_else(|| anyhow::anyhow!("OpenAI provider not available"))?
                .set_transport(transport),
            _ => Err(anyhow::anyhow!(
                "Transport switching is only supported for OpenAI models"
            )),
        }
    }

    pub(super) fn runtime_available_transports(&self) -> Vec<&'static str> {
        match self.active_provider() {
            ActiveProvider::OpenAI => self
                .openai_provider()
                .map(|o| o.available_transports())
                .unwrap_or_default(),
            ActiveProvider::Gemini => vec![],
            ActiveProvider::Cursor => vec![],
            _ => vec![],
        }
    }
}
