// Purpose: Capture an OpenAI login before awaiting exchange and commit only to its matching saved record.
// Invariants: Reject stale pins before polling the request and record the result against the original refresh token.
// Outbound module/file tree:
// crates/jcode-base/src/auth/openai_refresh_pin.rs
// ├── crates/jcode-base/src/auth/codex_refresh_cas.rs
// ├── crates/jcode-base/src/auth/oauth/types.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_provider_core [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/openai_refresh_pin.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// └── crates/jcode-base/src/auth/oauth_source_refresh.rs
//! Purpose: Commit scoped OpenAI refreshes to their captured persistent saved record.
use super::*;

pub(super) async fn refresh_openai_pin_with(
    refresh_token: &str,
    pin: &jcode_provider_core::AccountPin,
    request: impl std::future::Future<Output = Result<OAuthTokens>>,
) -> Result<OAuthTokens> {
    let result = async {
        let expected = crate::auth::codex::capture_refresh_pin(pin, refresh_token)?;
        let tokens = request.await?;
        crate::auth::codex::commit_refresh_account(&expected, &tokens)?;
        Ok(tokens)
    }
    .await;
    crate::auth::refresh_state::record_refresh_outcome("openai", refresh_token, &result);
    result
}
