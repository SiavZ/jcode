// Purpose: Export provider definitions, selection and pasted-key detection and validate environment names and API bases.
// Invariants: Restrict plaintext HTTP to local hostnames and IP literals and reject path separators in file names.
// Outbound module/file tree:
// crates/jcode-provider-metadata/src/lib.rs
// ├── crates/jcode-provider-metadata/src/api_key_detect.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/muse.rs
// ├── crates/jcode-provider-metadata/src/tests.rs
// ├── crates/jcode-provider-metadata/src/types.rs
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-metadata/src/lib.rs
// ├── crates/jcode-base/src/auth/lifecycle/identity.rs
// ├── crates/jcode-base/src/auth/router_transfer.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/provider_catalog/key_sources.rs
// ├── crates/jcode-base/src/provider_catalog/model_ranking.rs
// ├── crates/jcode-base/src/provider_catalog/profile_credentials.rs
// ├── crates/jcode-base/src/provider_catalog/profile_env.rs
// ├── crates/jcode-base/src/provider_catalog/static_models.rs
// ├── crates/jcode-base/src/provider_catalog_tests.rs
// ├── crates/jcode-base/src/usage/api_keys.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes/tests.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/tests.rs
// ├── crates/jcode-provider-metadata/src/tests/selection.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_detection.rs
// └── crates/jcode-sdk/src/auth/login.rs
#![deny(unsafe_code)]

mod types;
pub use types::*;

mod api_key_detect;
mod catalog;
mod muse;

pub use api_key_detect::{
    AMBIGUOUS_SK_CANDIDATES, ApiKeyDetection, chat_key_warning, detect_api_key_provider,
    format_api_key_candidates, is_api_key_login_provider, is_auto_api_key_login_alias,
    is_standalone_api_key, normalize_pasted_api_key, redact_key_tokens,
    resolve_api_key_provider_input,
};
pub use catalog::*;
pub use muse::{
    META_MUSE_LOGIN_PROVIDER, META_MUSE_PROFILE, MUSE_SUBSCRIPTION_LOGIN_PROVIDER,
    MUSE_SUBSCRIPTION_PROFILE,
};

pub fn is_safe_env_key_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

pub fn is_safe_env_file_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('/')
        && !name.contains('\\')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

pub fn normalize_api_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let parsed = url::Url::parse(trimmed).ok()?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return None;
    }

    if scheme == "http" {
        let host = parsed.host_str()?;
        if !allows_insecure_http_host(host) {
            return None;
        }
    }

    Some(trimmed.trim_end_matches('/').to_string())
}

fn allows_insecure_http_host(host: &str) -> bool {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    let host_lower = host.to_ascii_lowercase();
    if host_lower == "localhost" || host_lower.ends_with(".local") {
        return true;
    }

    // Any IPv4/IPv6 literal is accepted for plaintext http. A bare address
    // already names one machine, which is how self-hosted inference servers
    // are reached: on the LAN (`10.15.15.53`), in a container network, or on a
    // cloud host with a public address. Restricting the answer to RFC 1918
    // ranges only forced those servers behind an extra https proxy.
    ip_addr_from_host(&host_lower).is_some()
}

/// Parse a URL host as an IP literal, tolerating brackets and an IPv6 zone id
/// (`[fe80::1%25eth0]` becomes `fe80::1`, which `IpAddr` cannot parse itself).
pub fn ip_addr_from_host(host: &str) -> Option<std::net::IpAddr> {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    // `IpAddr` rejects zone ids, so compare on the address part only.
    #[expect(
        clippy::manual_ok_err,
        reason = "DNS hostnames are valid inputs but are explicitly not IP literals"
    )]
    match host.split('%').next()?.parse() {
        Ok(address) => Some(address),
        Err(_) => None, // DNS names and malformed literals are not IP addresses.
    }
}

#[cfg(test)]
mod tests;
