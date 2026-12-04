//! `--account <label>`: per-window / per-run account pins.

use anyhow::Result;

/// Resolve `--account` values to `(provider, label)` pins. The provider is
/// inferred from the label prefix (`claude-fox`, `openai-otter`) or, for an
/// email or custom label, from the stored accounts. One pin per provider.
pub fn resolve_account_pins(values: &[String]) -> Result<Vec<(String, String)>> {
    Ok(crate::auth::account_selectors::resolve(values)?
        .into_iter()
        .map(|(family, pin)| (family, pin.label))
        .collect())
}

/// `jcode --account X run --account Y`: the top-level values apply to `run`
/// too. A `run` value wins for the same provider.
pub fn merge_account_values(
    global: &[String],
    subcommand: &[String],
) -> Result<Vec<(String, String)>> {
    let mut pins = resolve_account_pins(subcommand)?;
    for (provider, label) in resolve_account_pins(global)? {
        if !pins.iter().any(|(existing, _)| *existing == provider) {
            pins.push((provider, label));
        }
    }
    Ok(pins)
}

/// Pin a standalone provider (`jcode run`) to the requested accounts. This
/// affects only this process's provider instance, never the stored default.
pub fn apply_to_provider(
    provider: &std::sync::Arc<dyn crate::provider::Provider>,
    pins: &[(String, String)],
) -> Result<()> {
    for (provider_key, label) in pins {
        let Some(kind) = crate::auth::AccountProviderKind::from_key(provider_key) else {
            continue;
        };
        let pin = match kind {
            crate::auth::AccountProviderKind::Claude => crate::auth::claude::pin_for_label(label)?,
            crate::auth::AccountProviderKind::OpenAi => crate::auth::codex::pin_for_label(label)?,
            crate::auth::AccountProviderKind::ClaudeCode => {
                crate::auth::claude_code::pin_for_label(label)?
            }
        };
        provider.set_account_pin(kind, Some(pin))?;
        // One-shot processes may also use the process-local override
        // (design section 0). It never writes auth.json, so the stored default
        // and other windows are unaffected.
        match kind {
            crate::auth::AccountProviderKind::Claude => {
                crate::auth::claude::set_active_account_override(Some(label.clone()))
            }
            crate::auth::AccountProviderKind::OpenAi => {
                crate::auth::codex::set_active_account_override(Some(label.clone()))
            }
            // Claude Code instances live in config; the pin alone selects one.
            crate::auth::AccountProviderKind::ClaudeCode => {}
        }
    }
    Ok(())
}
