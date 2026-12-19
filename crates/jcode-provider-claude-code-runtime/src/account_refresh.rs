// Purpose: Resolve and answer live credential refresh requests on the existing control channel.
// Invariants: Require the original account record and keep bearer values out of failure replies.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── external: chrono [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// └── crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
//! Purpose: Answer Claude Code's OAuth refresh requests without restarting its session.

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::{control, process::ChildHandle};

pub(crate) async fn answer(child: &ChildHandle, line: &Value) {
    let request_id = line["request_id"].as_str().unwrap_or("");
    let response = match access_token(child, &line["request"]).await {
        Ok(token) => control::control_success(request_id, json!({"accessToken": token})),
        Err(_) => {
            // Auth failures can contain credential response bodies. Keep them out of the stream.
            jcode_base::logging::warn(&format!(
                "Claude Code: OAuth refresh failed for instance '{}'",
                child.launch.instance.id
            ));
            control::control_error(
                request_id,
                "Could not refresh this Claude account's credentials",
            )
        }
    };
    if child.send(&response).await.is_err() {
        jcode_base::logging::warn("Claude Code: could not deliver OAuth refresh response");
    }
}

async fn access_token(child: &ChildHandle, request: &Value) -> Result<String> {
    ensure!(
        request.get("kind").is_none(),
        "Unsupported OAuth token kind"
    );
    let pin = child
        .account_pin
        .as_ref()
        .context("This instance owns its Claude Code login")?;
    let mut previous = child.account_token.lock().await;
    let (saved, _) = jcode_base::auth::claude::load_credentials_scoped(
        jcode_base::auth::AccountScope::Pinned(pin),
    )?;
    // Reuse a replacement another session saved before forcing another refresh.
    let now = chrono::Utc::now().timestamp_millis();
    let token = if (request["token_state"] != "not_refused"
        && previous.as_ref() == Some(&saved.access_token)
        || saved.expires_at <= now + 300_000)
        && !saved.refresh_token.is_empty()
    {
        jcode_base::auth::oauth::refresh_claude_tokens_scoped(
            &saved.refresh_token,
            jcode_base::auth::AccountScope::Pinned(pin),
        )
        .await?
        .access_token
    } else {
        ensure!(saved.expires_at > now, "Saved Claude access token expired");
        saved.access_token
    };
    *previous = Some(token.clone());
    Ok(token)
}
