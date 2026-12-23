// Purpose: Resolve host-local selectors and qualified model names into per-family pins for session startup.
// Invariants: Reject empty or ambiguous selectors, duplicate families and conflicts between a captured login and a model prefix.
// Outbound module/file tree:
// crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_selector_tests.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-app-core/src/agent/startup_accounts.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-base/src/auth/account_selector_tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// └── crates/jcode-tui/src/tui/backend/startup_accounts.rs
//! Capture startup account identities on their owning runtime host.
//! Resolve startup choices on the host that owns the saved accounts.
use super::{account_pins, claude, codex};
use anyhow::{Context, Result};
use jcode_provider_core::{AccountPin, AccountProviderKind as Kind};
use std::collections::BTreeMap;

/// Metadata-only bootstrap correlation; selectors are resolved by the runtime host.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartupAccountRequest {
    pub attempt: String,
    pub client_instance_id: String,
    pub target_session_id: Option<String>,
    pub selectors: Vec<String>,
    pub model: Option<String>,
}

/// Capture identity before startup waits; a later rename may update its label.
pub fn resolve(values: &[String]) -> Result<BTreeMap<String, AccountPin>> {
    if values.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut candidates = Vec::new();
    for account in claude::list_accounts().context("Cannot read saved Claude accounts")? {
        candidates.push((
            Kind::Claude,
            AccountPin {
                label: account.label.clone(),
                identity: account_pins::claude_identity(&account),
                record_id: account.record_id.clone(),
            },
            account.email,
        ));
    }
    for account in codex::list_accounts().context("Cannot read saved OpenAI accounts")? {
        let email = account
            .email
            .clone()
            .or_else(|| account.id_token.as_deref().and_then(codex::extract_email));
        candidates.push((
            Kind::OpenAi,
            AccountPin {
                label: account.label.clone(),
                identity: account_pins::openai_identity(&account),
                record_id: account.record_id.clone(),
            },
            email,
        ));
    }
    if !super::claude_code::settings().instances.is_empty() {
        for id in super::claude_code::instance_ids() {
            candidates.push((
                Kind::ClaudeCode,
                super::claude_code::pin_for_label(&id)?,
                None,
            ));
        }
    }
    let mut pins = BTreeMap::new();
    for value in values {
        let value = value.trim();
        anyhow::ensure!(!value.is_empty(), "--account cannot be empty");
        let exact = candidates.iter().any(|(_, pin, _)| pin.label == value);
        let mut matches = candidates.iter().filter(|(_, pin, email)| {
            if exact {
                pin.label == value
            } else {
                email
                    .as_deref()
                    .is_some_and(|email| email.trim().eq_ignore_ascii_case(value))
            }
        });
        let (kind, pin, _) = matches.next().with_context(|| {
            let labels = candidates.iter().map(|(_, pin, _)| pin.label.as_str()).collect::<Vec<_>>().join(", ");
            format!("--account {value}: no saved account has that label or email. Saved accounts: {labels}")
        })?;
        anyhow::ensure!(
            matches.next().is_none(),
            "--account {value} is ambiguous; use a unique saved account label"
        );
        let pin = match kind {
            Kind::Claude => account_pins::normalize_claude_pin(pin)?,
            Kind::OpenAi => account_pins::normalize_openai_pin(pin)?,
            Kind::ClaudeCode => account_pins::normalize_claude_code_pin(pin)?,
        };
        anyhow::ensure!(
            !pins.contains_key(kind.key()),
            "Use one --account per provider ({} was given twice)",
            kind.key()
        );
        pins.insert(kind.key().into(), pin);
    }
    Ok(pins)
}

/// Revalidate captured identities together before a window selection is changed.
pub fn normalize(requested: &BTreeMap<String, AccountPin>) -> Result<BTreeMap<String, AccountPin>> {
    let mut selected = BTreeMap::new();
    for (family, pin) in requested {
        let kind = Kind::from_key(family)
            .with_context(|| format!("Unknown startup account provider: {family}"))?;
        let pin = match kind {
            Kind::Claude => account_pins::normalize_claude_pin(pin)?,
            Kind::OpenAi => account_pins::normalize_openai_pin(pin)?,
            Kind::ClaudeCode => account_pins::normalize_claude_code_pin(pin)?,
        };
        anyhow::ensure!(
            !selected.contains_key(kind.key()),
            "Duplicate startup account provider"
        );
        selected.insert(kind.key().to_owned(), pin);
    }
    Ok(selected)
}

/// Capture a qualified model's account before startup can wait or labels can change.
pub fn capture_model(model: &str, pins: &mut BTreeMap<String, AccountPin>) -> Result<String> {
    let Some((prefix, model_id)) = model.split_once(':') else {
        return Ok(model.to_owned());
    };
    let kind = match prefix
        .split_once('@')
        .map(|(method, _)| method)
        .unwrap_or(prefix)
    {
        "claude-oauth" => Kind::Claude,
        "openai-oauth" => Kind::OpenAi,
        "claude-code" | "claude_code" => Kind::ClaudeCode,
        _ => return Ok(model.to_owned()),
    };
    let label = if kind == Kind::ClaudeCode {
        prefix.split_once('@').map(|(_, label)| label)
    } else {
        jcode_provider_core::oauth_account_label(prefix)
    };
    let Some(label) = label else {
        return Ok(model.to_owned());
    };
    let qualified = match kind {
        Kind::Claude => account_pins::claude_pin(label)?,
        Kind::OpenAi => account_pins::openai_pin(label)?,
        Kind::ClaudeCode => super::claude_code::pin_for_label(label)?,
    };
    if let Some(pin) = pins.get(kind.key()) {
        anyhow::ensure!(
            qualified == *pin || (pin.record_id.is_some() && qualified.record_id == pin.record_id),
            "The model's saved account conflicts with --account"
        );
    } else {
        pins.insert(kind.key().into(), qualified);
    }
    Ok(if kind == Kind::ClaudeCode {
        format!("claude-code:{model_id}")
    } else {
        format!("{}-oauth:{model_id}", kind.key())
    })
}

#[cfg(test)]
#[path = "account_selector_tests.rs"]
mod tests;
