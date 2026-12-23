// Purpose: Dispatch host account settings, usage resets and reviewed account removals from SSH clients.
// Invariants: Bind pending actions to the session and account, retain uncertain resets and keep credentials out of replies.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts/settings.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts/tests.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// └── crates/jcode-app-core/src/server/runtime_ssh_accounts/tests.rs
//! Host-only account operations for SSH clients. Never serialize credentials or pending resets.
use crate::agent::Agent;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

mod settings;
use settings::{clear, doctor, save_compat, settings};

pub(super) fn handles(command: &str) -> bool {
    command == "ssh_account"
}

enum Pending {
    OpenAi(Box<crate::usage::PendingOpenAiUsageReset>),
    Claude(crate::usage::PendingAnthropicLimitReset),
}
impl Pending {
    fn provider(&self) -> &'static str {
        match self {
            Self::OpenAi(_) => "openai",
            Self::Claude(_) => "claude",
        }
    }
    fn message(&self) -> String {
        match self {
            Self::OpenAi(p) => p.confirmation_message(),
            Self::Claude(p) => format!(
                "Claude account: {}\n{}\nThis spends this week's session-limit reset and cannot be undone.\nConfirm: /reset usage limits claude confirm\nCancel: /reset usage limits claude cancel",
                p.account_display(),
                p.confirmation_details().join("\n")
            ),
        }
    }
}
#[derive(Default)]
struct Review {
    pending: Option<Pending>,
}
type Reviews = HashMap<String, (Instant, Arc<Mutex<Review>>)>;
static REVIEWS: OnceLock<Mutex<Reviews>> = OnceLock::new();
type Removals = HashMap<String, (Instant, String, String)>;
static REMOVALS: OnceLock<Mutex<Removals>> = OnceLock::new();

async fn remove_account(
    session: &str,
    provider: &str,
    label: &str,
    confirmed: bool,
) -> Result<String> {
    if !matches!(provider, "claude" | "openai") {
        bail!("Provider does not support named account removal")
    }
    let name = crate::auth::account_store::provider_account_name(provider, label);
    let mut reviews = REMOVALS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .await;
    reviews.retain(|_, (at, _, _)| at.elapsed() < Duration::from_secs(600));
    if !confirmed {
        if reviews.len() >= 128 && !reviews.contains_key(session) {
            bail!("Too many pending removal reviews")
        }
        reviews.insert(
            session.to_string(),
            (Instant::now(), provider.to_string(), label.to_string()),
        );
        return Ok(format!(
            "Remove {provider} account {name} from the runtime host? This cannot be undone.\nConfirm: /account {provider} remove {name} confirm\nNothing was removed."
        ));
    }
    if !reviews
        .get(session)
        .is_some_and(|(_, p, l)| p == provider && l == label)
    {
        bail!(
            "No matching removal review. Review the account in /account first. Nothing was removed."
        )
    }
    match provider {
        "claude" => crate::auth::claude::remove_account(label)?,
        "openai" => crate::auth::codex::remove_account(label)?,
        _ => unreachable!(),
    }
    reviews.remove(session);
    crate::auth::AuthStatus::invalidate_cache();
    Ok(format!(
        "Removed {provider} account {name} on runtime host."
    ))
}

async fn reset(agent: &Agent, args: &[String]) -> Result<String> {
    let (provider, action) = match args {
        [] => (
            if agent
                .provider_name()
                .to_ascii_lowercase()
                .contains("openai")
            {
                "openai"
            } else {
                "claude"
            },
            "prepare",
        ),
        [usage, limits, provider] if usage == "usage" && limits == "limits" => {
            (provider.as_str(), "prepare")
        }
        [usage, limits, provider, action] if usage == "usage" && limits == "limits" => {
            (provider.as_str(), action.as_str())
        }
        _ => bail!("Usage: /reset usage limits <openai|claude> [confirm|cancel]"),
    };
    let provider = match provider {
        "openai" | "codex" | "chatgpt" => "openai",
        "claude" | "anthropic" => "claude",
        _ => bail!("Reset provider must be openai or claude"),
    };
    if !matches!(action, "prepare" | "confirm" | "cancel") {
        bail!("Reset action must be confirm or cancel")
    }
    let state = {
        let mut reviews = REVIEWS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .await;
        reviews.retain(|_, (at, state)| {
            at.elapsed() < Duration::from_secs(1800) || Arc::strong_count(state) > 1
        });
        if !reviews.contains_key(agent.session_id()) && reviews.len() >= 128 {
            bail!("Too many pending reset reviews. Cancel an existing review first.")
        }
        let entry = reviews
            .entry(agent.session_id().to_string())
            .or_insert_with(|| (Instant::now(), Arc::new(Mutex::new(Review::default()))));
        entry.0 = Instant::now();
        entry.1.clone()
    };
    let mut review = state.lock().await;
    // Bare /reset repeats the pending review even after a provider switch.
    let provider = if args.is_empty() {
        review
            .pending
            .as_ref()
            .map(Pending::provider)
            .unwrap_or(provider)
    } else {
        provider
    };
    if let Some(pending) = &review.pending
        && pending.provider() != provider
    {
        bail!(
            "A {} reset is pending. Cancel it before reviewing another provider.",
            pending.provider()
        )
    }
    match action {
        "cancel" => {
            review.pending = None;
            Ok("Reset confirmation cleared. This does not undo a submitted reset.".into())
        }
        "confirm" => {
            let Some(pending) = &review.pending else {
                bail!(
                    "No reset is pending. Run /reset usage limits {provider} and review it first."
                )
            };
            let result = match pending {
                Pending::OpenAi(p) => crate::usage::consume_openai_usage_reset(p)
                    .await
                    .map(|o| o.message()),
                Pending::Claude(p) => crate::usage::consume_anthropic_limit_reset(p)
                    .await
                    .map(|o| o.message()),
            };
            super::account_usage::refresh_in_background();
            match result {
                Ok(message) => {
                    review.pending = None;
                    Ok(message)
                }
                Err(_) => bail!(
                    "Reset outcome is uncertain. The same account-pinned request remains pending. Check /usage, then retry /reset usage limits {provider} confirm or cancel explicitly."
                ),
            }
        }
        _ => {
            if let Some(pending) = &review.pending {
                return Ok(pending.message());
            }
            let handle = agent.provider_handle();
            let session_provider = handle.name().to_ascii_lowercase();
            let session_matches = if provider == "openai" {
                session_provider == "openai"
            } else {
                matches!(session_provider.as_str(), "claude" | "anthropic")
            };
            let account = if session_matches {
                handle
                    .serving_oauth_account_label()
                    .or_else(|| handle.oauth_account_label())
            } else {
                None
            };
            review.pending = if provider == "openai" {
                crate::usage::prepare_openai_usage_reset_for_account(
                    account.or_else(crate::auth::codex::active_account_label),
                )
                .await?
                .map(|p| Pending::OpenAi(Box::new(p)))
            } else {
                match crate::usage::prepare_anthropic_limit_reset(
                    account.or_else(crate::auth::claude::active_account_label),
                )
                .await?
                {
                    Ok(p) => Some(Pending::Claude(p)),
                    Err(unavailable) => return Ok(unavailable.message()),
                }
            };
            Ok(review
                .pending
                .as_ref()
                .map(Pending::message)
                .unwrap_or_else(|| {
                    "No banked OpenAI usage resets are available. Nothing changed.".into()
                }))
        }
    }
}

pub(super) async fn execute(
    agent: &mut Agent,
    command: &str,
    args: &[String],
) -> Result<(Value, String)> {
    if !handles(command) {
        bail!("Unknown account runtime command")
    }
    let Some((operation, args)) = args.split_first() else {
        bail!("Missing account operation")
    };
    let message = match (operation.as_str(), args) {
        ("reset", args) => reset(agent, args).await?,
        ("usage", []) => {
            let usage = crate::usage::fetch_all_provider_usage().await;
            let mut lines = vec!["Usage on runtime host".to_string()];
            for provider in usage {
                lines.push(provider.provider_name);
                for limit in provider.limits {
                    lines.push(format!(
                        "  {}: {:.0}%{}",
                        limit.name,
                        limit.usage_percent,
                        limit
                            .resets_at
                            .map_or_else(String::new, |at| format!(" (resets {at})"))
                    ));
                }
                if provider.error.is_some() {
                    lines.push("  Usage unavailable. Run /account doctor on this host.".into());
                }
                if let Some(credits) = provider.openai_reset_credits {
                    lines.push(format!(
                        "  {} banked resets. Review /reset usage limits openai",
                        credits.available_count
                    ));
                }
                if provider
                    .anthropic_limit_reset
                    .is_some_and(|offer| offer.available)
                {
                    lines.push(
                        "  Session-limit reset available. Review /reset usage limits claude".into(),
                    );
                }
            }
            lines.join("\n")
        }
        ("doctor", []) => doctor(None)?,
        ("doctor", [provider]) => doctor(Some(provider))?,
        ("settings", [provider]) => settings(provider)?,
        ("remove", [provider, label]) => {
            remove_account(agent.session_id(), provider, label, false).await?
        }
        ("remove", [provider, label, confirm]) if confirm == "confirm" => {
            remove_account(agent.session_id(), provider, label, true).await?
        }
        ("default-provider", [value]) => {
            let value = clear(value);
            if value.is_some_and(|v| {
                !matches!(v, "claude" | "openai" | "copilot" | "gemini" | "openrouter")
                    && jcode_provider_core::AuthRoute::parse(v).is_none()
            }) {
                bail!("Unsupported default provider")
            }
            crate::config::Config::set_default_provider(value)?;
            "Saved default provider on runtime host for future sessions.".into()
        }
        ("default-model", [value]) => {
            crate::config::Config::set_default_model_only(clear(value))?;
            "Saved default model on runtime host for future sessions.".into()
        }
        ("openai", [setting, value]) => {
            let provider = agent.provider_handle();
            match setting.as_str() {
                "transport" => {
                    let value = clear(value).unwrap_or("auto");
                    if !matches!(value, "auto" | "https" | "websocket") {
                        bail!("Transport must be auto, https, or websocket")
                    }
                    crate::config::Config::set_openai_transport(Some(value))?;
                    if agent
                        .provider_name()
                        .to_ascii_lowercase()
                        .contains("openai")
                    {
                        provider.set_transport(value)?;
                    }
                }
                "effort" => {
                    let value = if value == "none" {
                        Some(value.as_str())
                    } else {
                        clear(value)
                    };
                    if value.is_some_and(|v| {
                        !matches!(
                            v,
                            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
                        )
                    }) {
                        bail!("Invalid reasoning effort")
                    }
                    crate::config::Config::set_openai_reasoning_effort(value)?;
                    if let Some(value) = value
                        && agent
                            .provider_name()
                            .to_ascii_lowercase()
                            .contains("openai")
                    {
                        provider.set_reasoning_effort(value)?;
                    }
                }
                "fast" => {
                    let tier = match value.as_str() {
                        "on" => Some("priority"),
                        "off" => Some("off"),
                        _ => bail!("Fast must be on or off"),
                    };
                    crate::config::Config::set_openai_service_tier(tier)?;
                    if agent
                        .provider_name()
                        .to_ascii_lowercase()
                        .contains("openai")
                    {
                        provider.set_service_tier(tier.unwrap_or("off"))?;
                    }
                }
                "web" => {
                    crate::provider::chatgpt_web_instance::set_enabled(match value.as_str() {
                        "on" => true,
                        "off" => false,
                        _ => bail!("Web must be on or off"),
                    })?
                }
                _ => bail!("Unsupported OpenAI account setting"),
            }
            "Saved OpenAI preference on runtime host.".into()
        }
        ("compat", [setting, value]) => save_compat(setting, value)?,
        ("claude", [setting, label, value]) if setting == "cli" => {
            let cli = match value.as_str() {
                "on" => true,
                "off" => false,
                _ => bail!("Claude Code CLI must be on or off"),
            };
            format!(
                "{} Saved on runtime host.",
                crate::auth::claude_code::set_account_transport(label, cli)?
            )
        }
        ("copilot", [setting, value]) if setting == "premium" => {
            let value = match value.as_str() {
                "normal" | "clear" => None,
                "one" | "zero" => Some(value.as_str()),
                _ => bail!("Premium must be normal, one, or zero"),
            };
            crate::config::Config::set_copilot_premium(value)?;
            "Saved Copilot premium preference on runtime host.".into()
        }
        _ => bail!("Unsupported account operation or arguments. Nothing changed."),
    };
    Ok((
        json!({"scope": "runtime host", "operation": operation}),
        message,
    ))
}

#[cfg(test)]
mod tests;
