// Purpose: Resolve the selected Jev route and build its clients, endpoint and entitlement URL.
// Invariants: Keep credentials bound to their provider, restrict voice routes and disable redirects on decision clients.
// Outbound module/file tree:
// crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/laya.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev/transport_tests.rs
// ├── crates/jcode-base/src/jev/voice_tests.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/memory_jev.rs
// └── crates/jcode-base/src/memory_jev_tests.rs
use super::*;

pub(super) fn resolve_voice_with(
    selector: &str,
    load: impl FnMut(&str, &str) -> Option<String>,
) -> Result<(JevProvider, String)> {
    match selector.trim().to_ascii_lowercase().as_str() {
        "auto" => resolve_providers(&[JevProvider::Jcode, JevProvider::TypeSafe], load),
        "typesafe" | "laya" | "jcode" | "subscription" | "jcode-subscription" => {
            resolve_with(selector, load)
        }
        _ => bail!(
            "Invalid voice Jev provider. Choose auto, typesafe, laya, or jcode; voice never uses OpenRouter or AIMLAPI"
        ),
    }
}

pub(super) fn resolve_with(
    selector: &str,
    mut load: impl FnMut(&str, &str) -> Option<String>,
) -> Result<(JevProvider, String)> {
    let providers: &[JevProvider] = match selector.trim().to_ascii_lowercase().as_str() {
        "auto" => &[
            // Included subscriber access wins over personal paid provider keys.
            // Entitlement is checked live before evaluation. Failure must not
            // silently spend a BYOK balance; users can select BYOK explicitly.
            // Typesafe serves Jev directly, so it beats resellers of the same model.
            JevProvider::Jcode,
            JevProvider::TypeSafe,
            JevProvider::OpenRouter,
            JevProvider::Aimlapi,
        ],
        "openrouter" => &[JevProvider::OpenRouter],
        "typesafe" => &[JevProvider::TypeSafe],
        "laya" => return resolve_laya_with(&mut load),
        "aimlapi" => &[JevProvider::Aimlapi],
        "jcode" | "subscription" | "jcode-subscription" => &[JevProvider::Jcode],
        _ => bail!(
            "Invalid Jev provider. Choose auto, laya, openrouter, typesafe, aimlapi, or jcode"
        ),
    };
    resolve_providers(providers, load)
}

pub(super) fn resolve_providers(
    providers: &[JevProvider],
    mut load: impl FnMut(&str, &str) -> Option<String>,
) -> Result<(JevProvider, String)> {
    for &provider in providers {
        let (env, file) = provider.credentials();
        if let Some(key) = load(env, file) {
            let key = jcode_provider_env::sanitize_secret_value(&key);
            if !key.is_empty() {
                // Reject malformed headers now rather than leaking a provider's
                // request-builder error through a later error chain.
                ensure!(
                    reqwest::header::HeaderValue::from_str(&format!("Bearer {key}")).is_ok(),
                    "The selected Jev provider credential is not a valid HTTP bearer value"
                );
                return Ok((provider, key.to_owned()));
            }
        }
    }
    if let [provider] = providers {
        let (env, file) = provider.credentials();
        bail!(
            "No credential for the selected Jev provider {}. Configure {env} ({file}). Explicit provider selection never falls back to another account.",
            provider.name()
        );
    }
    let credentials = providers
        .iter()
        .map(|provider| {
            let (env, file) = provider.credentials();
            format!("{env} ({file})")
        })
        .collect::<Vec<_>>()
        .join(" or ");
    bail!(
        "No credential for the selected Jev route. Configure {credentials}. Provider failures never fall back to another account."
    )
}

pub(super) fn trusted_gateway_base(base: &str) -> Result<String> {
    let url = Url::parse(base.trim()).map_err(|_| anyhow!("Invalid Jcode gateway base URL"))?;
    let loopback = url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    ensure!(
        url.host_str().is_some()
            && (url.scheme() == "https" || (url.scheme() == "http" && loopback))
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Jcode Jev gateway requires HTTPS (HTTP only for loopback), without URL credentials, query, or fragment"
    );
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

impl JevProvider {
    pub(super) fn endpoint(self, gateway_base: &str) -> Result<String> {
        Ok(match self {
            Self::OpenRouter => "https://openrouter.ai/api/alpha/decisions".into(),
            Self::TypeSafe => "https://api.typesafe.ai/v1/systemone".into(),
            Self::Laya => laya_endpoint(gateway_base)?,
            Self::Aimlapi => "https://api.aimlapi.com/v1/decisions".into(),
            Self::Jcode => format!("{}/decisions", trusted_gateway_base(gateway_base)?),
        })
    }
}

impl JevClient {
    /// A configured credential route exists. This is not a health or entitlement
    /// probe. In particular, Jcode entitlement is checked live by `evaluate`.
    pub fn available() -> bool {
        Self::resolve(JevPurpose::Memory).is_ok()
    }

    pub fn new() -> Result<Self> {
        Self::for_purpose(JevPurpose::Memory)
    }

    /// Browser routing is independent of memory configuration and defaults to
    /// subscription-first auto selection. Evaluation never changes accounts.
    pub fn for_browser() -> Result<Self> {
        Self::for_purpose(JevPurpose::Browser)
    }

    /// Voice uses included Jcode access (whose gateway uses Typesafe directly),
    /// then Typesafe BYOK when no Jcode credential exists. Other provider keys and
    /// memory/browser configuration are ignored. JCODE_VOICE_JEV_PROVIDER may
    /// explicitly select typesafe or jcode. Evaluation never changes accounts.
    pub fn for_voice() -> Result<Self> {
        Self::for_purpose(JevPurpose::Voice)
    }

    fn for_purpose(purpose: JevPurpose) -> Result<Self> {
        let (provider, api_key, endpoint, me_endpoint) = Self::resolve(purpose)?;
        let bypass_proxy = should_bypass_proxy(provider, &endpoint);
        let build = || {
            client_builder_for(bypass_proxy)
                .build()
                .map_err(|_| anyhow!("Could not initialize the Jev decision client"))
        };
        let client = build()?;
        let hedge_clients = if purpose == JevPurpose::Voice {
            VOICE_HEDGE_DELAYS
                .iter()
                .map(|_| build())
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        Ok(Self {
            client,
            hedge_clients,
            purpose,
            provider,
            model_id: resolve_jev_model(purpose, provider),
            api_key,
            endpoint,
            me_endpoint,
        })
    }

    fn resolve(purpose: JevPurpose) -> Result<(JevProvider, String, String, Option<String>)> {
        let selector = purpose.selector_with(
            |key| jcode_env::var(key),
            || crate::config::config().agents.memory_jev_provider.clone(),
        )?;
        // Unlike the API-key helper, this does not consult registered
        // cross-provider fallback resolvers or the shared compatible slot.
        let load = |env: &str, file: &str| {
            crate::provider_catalog::load_env_value_from_env_or_config(env, file)
        };
        let (provider, api_key) = if purpose == JevPurpose::Voice {
            resolve_voice_with(&selector, load)?
        } else {
            resolve_with(&selector, load)?
        };
        let base = match provider {
            JevProvider::Jcode => crate::subscription_api::configured_api_base(),
            JevProvider::Laya => configured_laya_base(),
            _ => String::new(),
        };
        let endpoint = provider.endpoint(&base)?;
        let me_endpoint = if provider == JevProvider::Jcode {
            Some(format!("{}/me", trusted_gateway_base(&base)?))
        } else {
            None
        };
        Ok((provider, api_key, endpoint, me_endpoint))
    }
}

#[cfg(test)]
pub(super) fn client_builder() -> reqwest::ClientBuilder {
    client_builder_for(false)
}

fn client_builder_for(bypass_proxy: bool) -> reqwest::ClientBuilder {
    let builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::none());
    if bypass_proxy {
        builder.no_proxy()
    } else {
        builder
    }
}
