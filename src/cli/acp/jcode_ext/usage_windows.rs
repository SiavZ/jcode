// Purpose: Fetch account usage and send it as usage windows.
// Invariants: A failed probe is logged and leaves the last panel in place.
// Outbound module/file tree:
// src/cli/acp/jcode_ext/usage_windows.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: tokio [runtime]
// └── src/cli/acp/jcode_ext.rs
use super::*;
use crate::protocol::AccountUsageSnapshot;

/// Account usage in the shape of `_jcode/account_usage`.
pub(in crate::cli::acp) fn account_usage(event: &ServerEvent) -> Option<Value> {
    let ServerEvent::AccountUsage {
        anthropic,
        openai,
        cli_accounts,
        ..
    } = event
    else {
        return None;
    };
    let mut accounts: Vec<Value> = anthropic
        .iter()
        .map(|a| ("anthropic", a))
        .chain(openai.iter().map(|a| ("openai", a)))
        .map(|(provider, a)| usage_account(provider, a))
        .collect();
    // Provider CLIs' own logins (Claude Code), already in the account shape.
    accounts.extend(cli_accounts.iter().map(|account| json!(account)));
    let checked_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    Some(json!({"checkedAt": checked_at, "accounts": accounts}))
}

fn usage_account(provider: &str, a: &AccountUsageSnapshot) -> Value {
    let percent = |ratio: f32| (f64::from(ratio) * 1000.0).round() / 10.0;
    let mut windows = Vec::new();
    // Older daemons send only `resets_at`, the first known reset time. The TUI assigns it the same way.
    let primary_reset = a.five_hour_resets_at.as_ref().or(a
        .resets_at
        .as_ref()
        .filter(|_| a.seven_day_resets_at.is_none()));
    let secondary_reset = a
        .seven_day_resets_at
        .as_ref()
        .or(a.resets_at.as_ref().filter(|_| a.five_hour_ratio.is_none()));
    if let Some(ratio) = a.five_hour_ratio {
        windows.push(
            json!({"id":"primary","kind":"session","windowDurationMins":300,
            "label":a.primary_label.as_deref().unwrap_or("5h"),"usedPercent":percent(ratio),
            "resetsAt":primary_reset}),
        );
    }
    if let Some(ratio) = a.seven_day_ratio {
        let mut window = json!({"id":"secondary","kind":"weekly","windowDurationMins":10080,
            "label":a.secondary_label.as_deref().unwrap_or("7d"),"usedPercent":percent(ratio)});
        if let Some(reset) = secondary_reset {
            window["resetsAt"] = json!(reset);
        }
        windows.push(window);
    }
    windows.extend(a.additional_windows.iter().map(|w| {
        let kind = if w.label.to_ascii_lowercase().contains("month") {
            "monthly"
        } else {
            "other"
        };
        json!({"id":w.label,"kind":kind,"label":w.label,"usedPercent":percent(w.usage_ratio),
            "resetsAt":w.resets_at})
    }));
    json!({"provider":provider,"label":a.label,"email":a.email,"exhausted":a.exhausted,
        "windows":windows,"error":a.error})
}

/// Ask the daemon for account usage on a one-shot connection, so the session's
/// event stream (owned by a running prompt) is never read concurrently.
async fn fetch_account_usage() -> Result<Value> {
    let request = Request::AccountUsage {
        id: 1,
        recovery: false,
    };
    one_shot_request(&request, |event| match event {
        ServerEvent::Error { message, .. } => Some(Err(anyhow::anyhow!(message))),
        event => account_usage(&event).map(Ok),
    })
    .await
    .context("account usage request failed")
}

impl AcpRuntime {
    /// Push account usage after session setup and after each turn. Best effort:
    /// a failed probe leaves T3's last good panel in place.
    pub(in crate::cli::acp) fn push_account_usage(&self, session_id: &str) {
        if !self.ext_enabled(USAGE) {
            return;
        }
        let runtime = self.clone();
        let session_id = session_id.to_owned();
        tokio::spawn(async move {
            match fetch_account_usage().await {
                Ok(mut usage) => {
                    usage["sessionId"] = json!(session_id);
                    if let Err(error) = runtime
                        .write_notification("_jcode/account_usage", usage)
                        .await
                    {
                        crate::logging::debug(&format!(
                            "ACP account usage notification: {error:#}"
                        ));
                    }
                }
                Err(error) => crate::logging::warn(&format!("ACP account usage: {error:#}")),
            }
        });
    }

    /// `_jcode/account_usage` request: the same snapshot, on demand.
    pub(in crate::cli::acp) async fn handle_account_usage(
        &self,
        message: JsonRpcMessage,
    ) -> Result<()> {
        let Some(id) = message.id else {
            return Ok(());
        };
        match fetch_account_usage().await {
            Ok(usage) => self.write_result(id, usage).await,
            Err(error) => {
                self.write_error_value(id, JSONRPC_SERVER_ERROR, format!("{error:#}"))
                    .await
            }
        }
    }
}
