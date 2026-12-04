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
    let _ = child.send(&response).await;
}

async fn access_token(child: &ChildHandle, request: &Value) -> Result<String> {
    ensure!(
        request.get("kind").is_none(),
        "Unsupported OAuth token kind"
    );
    let label = child
        .launch
        .instance
        .jcode_account
        .as_deref()
        .context("This instance owns its Claude Code login")?;
    let mut previous = child.account_token.lock().await;
    let saved = jcode_base::auth::claude::load_credentials_for_account(label)?;
    // Reuse a replacement another session saved before forcing another refresh.
    let token = if request["token_state"] != "not_refused"
        && previous.as_ref() == Some(&saved.access_token)
        && !saved.refresh_token.is_empty()
    {
        jcode_base::auth::oauth::refresh_claude_tokens_for_account(&saved.refresh_token, label)
            .await?
            .access_token
    } else {
        jcode_base::auth::claude_code::fresh_access_token_for_account(label).await?
    };
    *previous = Some(token.clone());
    Ok(token)
}
