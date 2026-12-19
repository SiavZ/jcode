// Purpose: Provide the selected saved account's access token to the CLI and refresh it when near expiry.
// Invariants: Pass through an unrefreshable token and keep refresh tied to the requested account label.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude_code/access.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude_refresh_entrypoints.rs
// ├── external: anyhow [runtime]
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude_code/access.rs
// └── crates/jcode-base/src/auth/claude_code.rs
use anyhow::Result;

/// Access token of saved account `label`, refreshed (and saved) when it
/// expires within 5 minutes. Used to hand the token to the Claude Code CLI.
pub async fn fresh_access_token_for_account(label: &str) -> Result<String> {
    let creds = crate::auth::claude::load_credentials_for_account(label)?;
    let now = chrono::Utc::now().timestamp_millis();
    if creds.expires_at > now + 300_000 || creds.refresh_token.is_empty() {
        return Ok(creds.access_token);
    }
    Ok(
        crate::auth::oauth::refresh_claude_tokens_for_account(&creds.refresh_token, label)
            .await?
            .access_token,
    )
}
