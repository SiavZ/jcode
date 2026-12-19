// Purpose: Persist consent for a resolved external credential path and invalidate cached authentication state.
// Invariants: Propagate path resolution or configuration errors before broadcasting a credential change.
// Outbound module/file tree:
// crates/jcode-base/src/auth/external/trust.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/external/trust.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/profile_tests.rs
// └── crates/jcode-base/src/auth/external_tests.rs
use super::ExternalAuthSource;
use crate::auth::AuthStatus;
use anyhow::Result;

pub fn trust_external_auth_source(source: ExternalAuthSource) -> Result<()> {
    crate::config::Config::allow_external_auth_source_for_path(
        source.source_id(),
        &source.path()?,
    )?;
    AuthStatus::invalidate_cache();
    Ok(())
}
