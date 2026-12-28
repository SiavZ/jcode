// Purpose: Put a worker on the model and route of its selection, or refuse the spawn.
// Invariants: Only forms of one id are equal, and a chosen route that was refused never counts as served.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/headless/worker_model.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/account_routing.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/headless/worker_model.rs
// └── crates/jcode-app-core/src/server/headless.rs
use anyhow::Result;

/// Put a worker on the model and route of its selection, or refuse the spawn.
///
/// A worker that silently runs another model burns the wrong quota and its
/// results are credited to the wrong model (#512, #514, #519). `switch` takes a
/// request and its automatic source, and returns the result with the model the
/// provider serves afterwards. That model decides, not the result alone: a
/// provider that cannot switch is fine while it already serves the model. Not
/// when a route was chosen too, as nothing shows that the provider is on it.
pub(in crate::server) fn select_worker_model(
    selection: &crate::server::comm_session::SwarmSpawnSelection,
    mut switch: impl FnMut(&str, Option<&str>) -> (Result<()>, String),
) -> Result<()> {
    let Some(model) = selection.model.as_deref() else {
        return Ok(());
    };
    let provider_key = selection.provider_key.as_deref();
    let route = selection.route_api_method.as_deref();
    let request = crate::provider::MultiProvider::model_switch_request_for_session_route(
        model,
        provider_key,
        route,
    );
    let automatic_source =
        route.filter(|_| selection.allow_account_failover && !model.contains([':', '@']));
    let (switched, mut serves) = switch(&request, automatic_source);
    let mut refused = switched.err();
    // The inherited route can name a credential this process no longer has (the
    // coordinator's session predates a credential-type change). Keep the
    // model on the credential that does exist instead of refusing the spawn.
    if let Some(error) = refused.as_ref()
        && let Some((fallback, _)) = crate::provider::stale_credential_route_fallback(&request)
    {
        crate::logging::warn(&format!(
            "Worker route '{request}' is not usable ({error}); retrying via '{fallback}'"
        ));
        let (switched, now) = switch(&fallback, None);
        serves = now;
        if switched.is_ok() {
            refused = None;
        }
    }
    let route_chosen = route.is_some()
        || model.split_once(':').is_some_and(|(prefix, _)| {
            provider_key == Some(prefix.trim())
                || jcode_provider_core::oauth_account_label(prefix).is_some()
        });
    if models_are_equivalent(&serves, model) && !(route_chosen && refused.is_some()) {
        return Ok(());
    }
    let detail = refused.map_or_else(
        || " (the switch reported success)".to_string(),
        |error| format!(": {error}"),
    );
    anyhow::bail!(
        "Cannot spawn session on model '{model}' (request '{request}'){detail}. \
         The provider still serves '{serves}'; refusing to silently use a different \
         model or route. Check the model id and that its provider is authenticated."
    )
}

/// Whether the model a provider serves is the requested one.
///
/// Only forms of one id are equal: a route in front of the requested id, a
/// vendor, release date or Bedrock region that one side leaves out, `[1m]`, an
/// `@provider` pin, and Copilot's dots. A longer or shorter id is another model.
fn models_are_equivalent(serves: &str, requested: &str) -> bool {
    // A provider that does not say what it serves is no mismatch.
    serves.trim().is_empty()
        || same_model(serves, requested)
        || requested
            .split_once(':')
            .is_some_and(|(_, bare)| same_model(serves, bare))
}

fn same_model(serves: &str, requested: &str) -> bool {
    use jcode_provider_core::model_id;
    let key = |model: &str| model_id::canonical(model.split('@').next().unwrap_or(model));
    let (serves, requested) = (key(serves), key(requested));
    let regional = ["us.", "eu.", "au.", "jp.", "apac.", "global."]
        .iter()
        .any(|region| serves.strip_prefix(region) == Some(requested.as_str()));
    if regional {
        return true;
    }
    let (serves, requested) = (serves.replace('.', "-"), requested.replace('.', "-"));
    let vendor = |model: &str| model.rsplit_once('/').map(|(vendor, _)| vendor.to_string());
    if let (Some(a), Some(b)) = (vendor(&serves), vendor(&requested))
        && a != b
    {
        return false;
    }
    let (a, b) = (
        model_id::slash_base(&serves),
        model_id::slash_base(&requested),
    );
    let undated = |model: &str| model_id::strip_date_suffix(model).len() == model.len();
    a == b
        || ((undated(a) || undated(b))
            && model_id::strip_date_suffix(a) == model_id::strip_date_suffix(b))
}

#[cfg(test)]
mod tests {
    use super::models_are_equivalent;

    #[test]
    fn equivalent_models_tolerate_route_canonicalization() {
        // Routes legitimately rewrite ids; these must not look like mismatches.
        assert!(models_are_equivalent(
            "claude-sonnet-4-6",
            "claude-sonnet-4-6"
        ));
        assert!(models_are_equivalent(
            "claude-sonnet-4-5-20250929",
            "claude-sonnet-4-5"
        ));
        assert!(models_are_equivalent(
            "anthropic/claude-sonnet-4-6",
            "claude-sonnet-4-6"
        ));
        assert!(models_are_equivalent(
            "claude-opus-4-6",
            "claude-opus-4-6[1m]"
        ));
        assert!(models_are_equivalent(
            "gpt-5.6-pro",
            "openai-api:gpt-5.6-pro"
        ));
        // Unknown/empty resolution should stay quiet rather than cry wolf.
        assert!(models_are_equivalent("", "claude-sonnet-4-6"));
    }

    #[test]
    fn different_models_are_reported_as_mismatched() {
        // The #519 symptom: a worker asked for one model and got the
        // coordinator's instead.
        assert!(!models_are_equivalent(
            "deepseek-v4-pro",
            "deepseek-v4-flash"
        ));
        assert!(!models_are_equivalent("deepseek-v4-pro", "MiniMax-M3"));
        assert!(!models_are_equivalent(
            "claude-fable-5",
            "deepseek-v4-flash"
        ));
        assert!(!models_are_equivalent("gpt-5.6-sol", "gpt-5.5"));
    }

    #[test]
    fn a_longer_or_shorter_id_is_another_model() {
        for (resolved, requested) in [
            ("claude-opus-5-6", "claude-opus-5"),
            ("claude-opus-5", "claude-opus-5-6"),
            ("gpt-5.6-pro", "gpt-5.6"),
            ("gpt-5.6-pro", "gpt-5.6-pro[web]"),
            ("claude-sonnet-4-5-20250929", "claude-sonnet-4-5-20251101"),
            ("vendor-a/some-model", "vendor-b/some-model"),
            // Both end in the same Bedrock revision.
            (
                "us.anthropic.claude-opus-4-20250514-v1:0",
                "anthropic.claude-3-haiku-20240307-v1:0",
            ),
        ] {
            assert!(
                !models_are_equivalent(resolved, requested),
                "{requested} is not {resolved}"
            );
        }
    }

    #[test]
    fn supported_forms_of_one_model_stay_equal() {
        for (resolved, requested) in [
            ("claude-sonnet-4-5", "claude-sonnet-4-5-20250929"),
            ("claude-opus-4-6", "claude-opus-4.6"),
            ("openai/gpt-5.4", "openai/gpt-5.4@OpenAI"),
            ("anthropic/claude-opus-4.6", "claude-opus-4-6@Anthropic"),
            (
                "us.anthropic.claude-opus-4-20250514-v1:0",
                "anthropic.claude-opus-4-20250514-v1:0",
            ),
            ("qwen3-coder:30b", "qwen3-coder:30b"),
        ] {
            assert!(
                models_are_equivalent(resolved, requested),
                "{requested} is {resolved}"
            );
        }
    }
}
