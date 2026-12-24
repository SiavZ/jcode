// Purpose: Define local and hosted tenant contexts, scoped paths and credential transports.
// Invariants: Reject unsafe remote keys and relative traversal, redact secret formatting and zeroize secrets on drop.
// Outbound module/file tree:
// crates/jcode-serverless/src/lib.rs
// ├── crates/jcode-serverless/src/alloc_meter.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/isolation.rs
// ├── crates/jcode-serverless/src/tenant.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// └── external: zeroize [runtime]
// Inbound consuming file tree:
// crates/jcode-serverless/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/lookup_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/worker_callback_tests/worker_rpcs.rs
// ├── crates/jcode-app-core/src/serverless_client_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/account_verifier.rs
// ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation_part_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime/live_routes_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm/status.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_part_01.rs
// ├── crates/jcode-app-core/src/serverless_runtime/swarm_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/tests.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/auth_proxy/grants.rs
// ├── crates/jcode-serverless/src/auth_proxy/oauth.rs
// ├── crates/jcode-serverless/src/auth_proxy/persistence.rs
// ├── crates/jcode-serverless/src/auth_proxy/persistence_tests.rs
// ├── crates/jcode-serverless/src/auth_proxy/routing.rs
// ├── crates/jcode-serverless/src/auth_proxy/vault.rs
// ├── crates/jcode-serverless/src/bin/jcode-auth-proxy.rs
// ├── crates/jcode-serverless/src/bin/jcode-serverless-gateway.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/gateway/admin_reads.rs
// ├── crates/jcode-serverless/src/gateway/cancellation/routes.rs
// ├── crates/jcode-serverless/src/gateway/exchange.rs
// ├── crates/jcode-serverless/src/gateway/handoff.rs
// ├── crates/jcode-serverless/src/gateway/handoff_tests.rs
// ├── crates/jcode-serverless/src/gateway/hardware.rs
// ├── crates/jcode-serverless/src/gateway/idle.rs
// ├── crates/jcode-serverless/src/gateway/mobile/tests.rs
// ├── crates/jcode-serverless/src/gateway/onboarding_helpers_01.rs
// ├── crates/jcode-serverless/src/gateway/request.rs
// ├── crates/jcode-serverless/src/gateway/sessions.rs
// ├── crates/jcode-serverless/src/gateway/startup.rs
// ├── crates/jcode-serverless/src/gateway/tests.rs
// ├── crates/jcode-serverless/src/gateway/tests/admin.rs
// ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
// ├── crates/jcode-serverless/src/gateway/turns.rs
// ├── crates/jcode-serverless/src/gateway/turns/checkpoint.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests.rs
// ├── crates/jcode-serverless/src/gateway/turns_tests/recovery.rs
// ├── crates/jcode-serverless/src/gateway/usage.rs
// ├── crates/jcode-serverless/src/gateway/usage_snapshot.rs
// ├── crates/jcode-serverless/src/gateway/usage_tests.rs
// └── src/cli/dispatch/server_commands.rs
#![deny(unsafe_code)]
//! Unified local-first and multi-tenant serverless primitives for Jcode.
//!
//! Both local `jcode` and a hosted multi-tenant runtime share the exact same
//! abstractions:
//! - [`TenantId`] / [`TenantContext`] scope every session, store, MCP pool, and
//!   prompt-cache key.
//! - [`TenantStore`] maps directly to `~/.jcode` in local mode and to isolated
//!   per-tenant directories/databases in multi-tenant mode.
//! - [`CredentialTransport`] is [`CredentialTransport::Direct`] locally (zero
//!   network hop) and [`CredentialTransport::AuthProxy`] in serverless mode for
//!   tenant-scoped access. Native provider calls can hold transient credentials.

pub mod alloc_meter;
pub mod auth_proxy;
pub mod gateway;

use std::fmt;

/// Secret wrapper that redacts itself in `Debug`/`Display` and zeroes memory on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.0);
    }
}

mod isolation;
mod tenant;
pub use tenant::{CredentialTransport, RemoteId, TenantContext, TenantId, TenantStore};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_string_redacts_debug_and_display() {
        let s = SecretString::new("sk-ant-super-secret-canary");
        assert_eq!(format!("{s}"), "[REDACTED]");
        assert_eq!(format!("{s:?}"), "[REDACTED]");
        assert_eq!(s.expose(), "sk-ant-super-secret-canary");
    }

    #[test]
    fn tenant_store_isolates_tenants_and_blocks_traversal() {
        let base = tempfile::tempdir().unwrap();
        let a =
            TenantStore::for_tenant(base.path(), TenantId::remote("tenant-a").unwrap()).unwrap();
        let b =
            TenantStore::for_tenant(base.path(), TenantId::remote("tenant-b").unwrap()).unwrap();

        a.write_scoped("sessions/s1.json", b"SECRET_A_TRANSCRIPT")
            .unwrap();
        b.write_scoped("sessions/s1.json", b"SECRET_B_TRANSCRIPT")
            .unwrap();

        assert_eq!(
            a.read_scoped("sessions/s1.json").unwrap(),
            b"SECRET_A_TRANSCRIPT"
        );
        assert_eq!(
            b.read_scoped("sessions/s1.json").unwrap(),
            b"SECRET_B_TRANSCRIPT"
        );

        // Tenant B cannot traverse into Tenant A's directory.
        assert!(b.resolve("../tenant-a/sessions/s1.json").is_err());
        assert!(b.resolve("/etc/passwd").is_err());
    }

    #[test]
    fn local_context_uses_direct_transport_and_exact_home() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = TenantContext::local(dir.path().to_path_buf());
        assert!(ctx.tenant_id().is_local());
        assert!(ctx.transport().is_direct());
        assert_eq!(ctx.store().root(), dir.path());
        assert_eq!(ctx.scoped_key("mcp"), "local:mcp");
    }
}
