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
