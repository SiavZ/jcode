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

use crate::provider::{AccountProviderKind, Provider};
use crate::server::comm_session::SwarmSpawnSelection;
use jcode_provider_core::{AuthRoute, ResolvedCredential};

/// Identity reported by the runtime after the switch. Profile names are
/// case-sensitive even when they share the same underlying transport.
#[derive(Debug)]
struct Served {
    model: String,
    key: String,
    method: Option<String>,
}

impl Served {
    fn read(worker: &dyn Provider) -> Self {
        let mut model = worker.model();
        if let Some(pin) = worker.explicit_provider_pin_for_current_model() {
            model = format!("{model}@{pin}");
        }
        let name = worker.name().to_ascii_lowercase().replace(' ', "-");
        let key = worker.config_profile().unwrap_or_else(|| {
            jcode_provider_core::parse_provider_hint(&name)
                .map_or(name, |p| jcode_provider_core::provider_key(p).to_owned())
        });
        let method = worker.active_route_api_method().or_else(|| {
            if key == "claude-code" {
                let label = worker.resolved_account_label(AccountProviderKind::ClaudeCode);
                return Some(jcode_provider_core::claude_code_api_method(
                    label.as_deref(),
                ));
            }
            let auth = AuthRoute::parse(&key)?;
            let method = match worker.active_resolved_credential()? {
                ResolvedCredential::ApiKey => match auth.provider {
                    jcode_provider_core::DualAuthProvider::Anthropic => "anthropic-api-key",
                    jcode_provider_core::DualAuthProvider::OpenAI => "openai-api-key",
                },
                ResolvedCredential::Oauth => {
                    let method = auth.route_api_method();
                    if let Some(label) = worker.oauth_account_label() {
                        return Some(format!("{method}@{label}"));
                    }
                    method
                }
            };
            Some(method.to_owned())
        });
        Self { model, key, method }
    }

    fn confirms(&self, key: &str) -> bool {
        let method = self.method.as_deref();
        if method == Some(key) {
            return true;
        }
        if let Some(auth) = AuthRoute::parse_explicit_credential_prefix(key) {
            return method.is_some_and(|served| {
                let method = served.split_once('@').map_or(served, |(method, _)| method);
                AuthRoute::parse(method) == Some(auth)
            });
        }
        if key == "claude-code" || key == "openai-compatible" {
            return self.key == key
                || method.is_some_and(|m| m.split_once(':').is_some_and(|(k, _)| k == key));
        }
        if let Some(profile) = key.strip_prefix("openai-compatible:") {
            return profile == self.key;
        }
        if key == "acp" {
            return self.key == "antigravity";
        }
        if let Some(provider) = jcode_provider_core::parse_provider_hint(key) {
            return jcode_provider_core::provider_key(provider) == self.key;
        }
        self.key == key
    }
}

/// Both window preflight and an in-process worker switch the actual fork and
/// verify its identity before creating a session. Never change billing on error.
pub(in crate::server) fn select_worker_model(
    selection: &mut SwarmSpawnSelection,
    worker: &dyn Provider,
    accounts: &mut crate::session_accounts::AccountInheritance,
) -> Result<()> {
    selection.preflight_gateway()?;
    let kind = AccountProviderKind::ClaudeCode;
    let method = selection
        .route_api_method
        .as_deref()
        .or(selection.provider_key.as_deref());
    if let Some(label) = method.and_then(|m| m.strip_prefix("claude-code:")) {
        let saved = accounts.pins.get(kind.key());
        if saved.is_none_or(|pin| pin.label != label) {
            anyhow::ensure!(
                !selection.inherited,
                "Cannot verify inherited Claude Code account '{label}'"
            );
            let pin = crate::session_accounts::pin_for_label(kind, label)?;
            accounts.pins.insert(kind.key().into(), pin);
        }
    } else if selection.inherited
        && method == Some("claude-code")
        && !accounts.pins.contains_key(kind.key())
    {
        worker.set_account_pin(kind, None)?;
    }

    let served = select(selection, |request, automatic| {
        let switched = crate::provider::set_model_with_auth_refresh(worker, request);
        if let Some(method) = automatic {
            worker.set_account_failover_for(&worker.model(), method, true);
        }
        // An explicitly selected OAuth login supersedes the coordinator's
        // pin for that same transport. Restore must see this choice too.
        if let Some((method, _)) = request.split_once(':')
            && let Some(label) = jcode_provider_core::oauth_account_label(method)
        {
            let login = if method.starts_with("claude-oauth@") {
                AccountProviderKind::Claude
            } else {
                AccountProviderKind::OpenAi
            };
            let pin = crate::session_accounts::pin_for_label(login, label)?;
            accounts.pins.insert(login.key().into(), pin);
        }
        if matches!(worker.name(), "Claude Code" | "claude-code")
            && let Some(pin) = accounts.pins.get(kind.key())
        {
            anyhow::ensure!(
                crate::session_accounts::resolve_pin(kind, pin).as_ref() == Some(&pin.label),
                "Claude Code account '{}' is no longer available",
                pin.label
            );
            worker.set_account_pin(kind, Some(pin.clone()))?;
            anyhow::ensure!(
                worker.resolved_account_label(kind).as_deref() == Some(&pin.label),
                "Cannot spawn worker on Claude Code account '{}'",
                pin.label
            );
        }
        Ok((switched, Served::read(worker)))
    })?;
    if let Some(served) = served {
        selection.verify_gateway(worker)?;
        selection.model = Some(served.model);
        if !selection.inherited && selection.route_api_method.is_none() {
            selection.provider_key = Some(served.key);
        }
        if let Some(method) = served.method {
            if let Some(auth) = AuthRoute::parse_explicit_credential_prefix(&method) {
                selection.provider_key = Some(auth.session_provider_key().into());
            }
            selection.route_api_method = Some(method);
        }
    }
    Ok(())
}

fn select(
    selection: &SwarmSpawnSelection,
    switch: impl FnOnce(&str, Option<&str>) -> Result<(Result<()>, Served)>,
) -> Result<Option<Served>> {
    let key = selection.provider_key.as_deref();
    let route = selection
        .route_api_method
        .as_deref()
        .or_else(|| key.filter(|key| key.starts_with("claude-code:")));
    let Some(model) = selection.model.as_deref() else {
        anyhow::ensure!(
            key.is_none() && route.is_none(),
            "Cannot spawn a worker on a named provider without a model"
        );
        return Ok(None);
    };
    anyhow::ensure!(!model.trim().is_empty(), "Missing worker model");
    let gateway = selection.gateway_binding.is_some();
    let request = if gateway {
        let key = key.ok_or_else(|| anyhow::anyhow!("Missing gateway profile"))?;
        let name = key.strip_prefix("openai-compatible:").unwrap_or(key);
        format!("{name}:{model}")
    } else if selection.inherited
        && route.is_some_and(|route| route == "claude-code" || route.starts_with("claude-code:"))
    {
        jcode_provider_core::claude_code_model_spec(model)
    } else if selection.inherited
        && route.is_none()
        && let Some(provider) = key
        && (model.contains('@') || model.contains(':'))
        && !model.starts_with(&format!("{provider}:"))
    {
        format!("{provider}:{model}")
    } else {
        crate::provider::MultiProvider::model_switch_request_for_session_route(model, key, route)
    };
    let automatic = route.filter(|_| selection.inherited && selection.allow_account_failover);
    let (switched, served) = switch(&request, automatic)?;
    let explicit = model.split_once(':').filter(|(prefix, _)| {
        !gateway
            && (key == Some(*prefix) || jcode_provider_core::oauth_account_label(prefix).is_some())
    });
    let pinned = gateway || selection.inherited || route.is_some() || explicit.is_some();
    let expected = if route.is_some_and(|m| m == "claude-code" || m.starts_with("claude-code:")) {
        model.strip_prefix("claude-code:").unwrap_or(model)
    } else {
        explicit.map_or(model, |(_, bare)| bare)
    };
    let matches = if selection.inherited || gateway || expected.contains('@') {
        served.model == expected
    } else {
        models_are_equivalent(&served.model, model)
    };
    let confirmed = !pinned
        || (switched.is_ok()
            && route.is_none_or(|method| served.confirms(method))
            && key.is_none_or(|key| {
                served.confirms(key) || served.key == "serverless" && route.is_some()
            })
            && explicit.is_none_or(|(prefix, _)| served.confirms(prefix)));
    if matches && !served.model.trim().is_empty() && confirmed {
        return Ok(Some(served));
    }
    let detail = switched.err().map_or_else(
        || " (the switch reported success)".to_string(),
        |error| format!(": {error}"),
    );
    anyhow::bail!(
        "Cannot spawn session on model '{model}' (request '{request}'){detail}. \
         The provider serves '{}' on '{}' ({:?}). Expected provider {key:?}, route {route:?}.",
        served.model,
        served.key,
        served.method
    )
}

/// Whether the model a provider serves is the requested one.
///
/// Only forms of one id are equal: a route in front of the requested id, a
/// vendor, release date or Bedrock region that one side leaves out, `[1m]`
/// and Copilot's dots. A suffix after `@` remains part of the selection.
fn models_are_equivalent(serves: &str, requested: &str) -> bool {
    same_model(serves, requested)
        || requested
            .split_once(':')
            .is_some_and(|(_, bare)| same_model(serves, bare))
}

fn same_model(serves: &str, requested: &str) -> bool {
    use jcode_provider_core::model_id;
    let key = model_id::canonical;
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
        for (served, requested) in [
            ("claude-sonnet-4-6", "claude-sonnet-4-6"),
            ("claude-sonnet-4-5-20250929", "claude-sonnet-4-5"),
            ("anthropic/claude-sonnet-4-6", "claude-sonnet-4-6"),
            ("claude-opus-4-6", "claude-opus-4-6[1m]"),
            ("gpt-5.6-pro", "openai-api:gpt-5.6-pro"),
        ] {
            assert!(
                models_are_equivalent(served, requested),
                "{served} vs {requested}"
            );
        }
        assert!(!models_are_equivalent("", "claude-sonnet-4-6"));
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
            ("openai/gpt-5.4", "openai/gpt-5.4@OpenAI"),
            ("anthropic/claude-opus-4.6", "claude-opus-4-6@Anthropic"),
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
            ("openai/gpt-5.4@OpenAI", "openai/gpt-5.4@OpenAI"),
            (
                "anthropic/claude-opus-4.6@Anthropic",
                "claude-opus-4-6@Anthropic",
            ),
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

#[cfg(test)]
mod routing_tests {
    use super::*;
    fn cli(model: &str) -> Served {
        Served {
            model: model.into(),
            key: "claude-code".into(),
            method: Some("claude-code:b".into()),
        }
    }

    fn selected(key: &str, method: Option<&str>) -> SwarmSpawnSelection {
        SwarmSpawnSelection {
            model: Some("claude-opus-5-6".into()),
            provider_key: Some(key.into()),
            route_api_method: method.map(str::to_owned),
            inherited: true,
            ..Default::default()
        }
    }

    #[test]
    fn removed_gateway_cannot_use_the_same_model_on_another_provider() {
        let selection = selected("missing-gateway-fixture", None);
        let result = select(&selection, |_, _| Ok((Ok(()), cli("claude-opus-5-6"))));
        assert!(result.is_err(), "{result:?}");
    }

    #[test]
    fn explicit_oauth_worker_never_retries_with_api_billing() {
        let mut selection = selected("claude-oauth", Some("claude-oauth"));
        selection.inherited = false;
        let mut requests = Vec::new();
        let result = select(&selection, |request, _| {
            requests.push(request.to_owned());
            let switched = if request.starts_with("claude-oauth:") {
                Err(anyhow::anyhow!("no subscription"))
            } else {
                Ok(())
            };
            Ok((
                switched,
                Served {
                    model: "claude-opus-5-6".into(),
                    key: "claude".into(),
                    method: Some("anthropic-api-key".into()),
                },
            ))
        });
        assert_eq!(requests, ["claude-oauth:claude-opus-5-6"]);
        assert!(result.is_err());
    }

    #[test]
    fn inherited_opaque_model_keeps_its_transport_and_suffix() {
        let mut selection = selected("claude-code", Some("claude-code:b"));
        selection.model = Some("claude-opus-5-6@20261001".into());
        let result = select(&selection, |request, _| {
            assert_eq!(request, "claude-code:claude-opus-5-6@20261001");
            Ok((Ok(()), cli("claude-opus-5-6")))
        });
        assert!(result.is_err());
    }

    #[test]
    fn the_actual_account_and_billing_have_to_match_even_after_success() {
        let request = selected("claude-code:b", None);
        assert!(
            select(&request, |_, _| Ok((
                Ok(()),
                Served {
                    method: Some("claude-code:a".into()),
                    ..cli("claude-opus-5-6")
                }
            )))
            .is_err()
        );
        let oauth = selected("claude-oauth", Some("claude-oauth"));
        assert!(
            select(&oauth, |_, _| Ok((
                Ok(()),
                Served {
                    model: "claude-opus-5-6".into(),
                    key: "claude".into(),
                    method: Some("anthropic-api-key".into())
                }
            )))
            .is_err()
        );
        assert!(
            select(&request, |request, _| {
                assert_eq!(request, "claude-code:claude-opus-5-6");
                Ok((Ok(()), cli("claude-opus-5-6")))
            })
            .is_ok()
        );
        assert!(
            select(&SwarmSpawnSelection::default(), |_, _| unreachable!())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn provider_only_request_must_not_select_a_default() {
        let mut selection = selected("claude-oauth", None);
        selection.model = None;
        let result = select(&selection, |_, _| unreachable!());
        assert!(result.is_err());
    }

    #[test]
    fn empty_served_model_cannot_prove_a_failed_switch() {
        let selection = selected("claude-code", None);
        let result = select(&selection, |_, _| {
            Ok((Err(anyhow::anyhow!("missing")), cli("")))
        });
        assert!(result.is_err());
    }
}
