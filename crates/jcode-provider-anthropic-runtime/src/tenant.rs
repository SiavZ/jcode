// Purpose: Resolve tenant reasoning effort, prompt cache lifetime and stream idle timeout independently of host settings.
// Invariants: Use provider defaults for tenant requests and avoid reading the host configuration or changing its account order.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/tenant.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/tenant.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// └── crates/jcode-provider-anthropic-runtime/src/transport.rs
//! Tenant request policy is independent of host configuration. Even reading the
//! global config can reconcile the host's saved account order on reload.
use super::*;

static DEFAULTS: std::sync::LazyLock<jcode_base::config::ProviderConfig> =
    std::sync::LazyLock::new(jcode_base::config::ProviderConfig::default);

// `new_tenant` lives in instance.rs, which builds the fork's account pin slot.
impl AnthropicProvider {
    /// A tenant swarm must not inherit the host's root effort setting. The
    /// ordinary model capability checks will clamp max to the strongest rung.
    pub(super) fn request_reasoning_effort(&self) -> Option<String> {
        let effort = self.stored_reasoning_effort();
        if self.tenant.is_some() && effort.as_deref() == Some("swarm") {
            Some("max".to_string())
        } else {
            effort
        }
    }

    pub(super) fn request_cache_ttl_1h(&self) -> bool {
        if self.tenant.is_some() {
            DEFAULTS.anthropic_cache_ttl_1h
        } else {
            is_cache_ttl_1h()
        }
    }
}

impl DirectTransportConfig {
    pub(super) fn stream_idle_timeout(&self) -> std::time::Duration {
        if self.tenant {
            std::time::Duration::from_secs(DEFAULTS.stream_idle_timeout_secs)
        } else {
            jcode_base::provider::stream_idle_timeout()
        }
    }
}
