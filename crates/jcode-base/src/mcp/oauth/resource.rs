// Purpose: Canonicalize resource keys and validate MCP and authorization endpoint URLs.
// Invariants: Remove userinfo, query and fragment from keys and allow HTTP only for explicitly permitted loopback endpoints.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth/resource.rs
// ├── external: anyhow [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth/resource.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth_login_race_tests.rs
// └── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
use anyhow::{Result, bail};

/// Canonical storage/resource key, without query, fragment or userinfo.
/// Invalid URLs have no key. Public credential APIs additionally validate URLs.
pub fn canonical_resource(url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(url.trim()) else {
        return String::new();
    };
    parsed.set_query(None);
    parsed.set_fragment(None);
    if parsed.set_username("").is_err() || parsed.set_password(None).is_err() {
        // Opaque URLs cannot be safely canonicalized as an HTTP resource.
        return String::new();
    }
    parsed.to_string().trim_end_matches('/').to_string()
}

pub(super) fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

pub(super) fn checked_url(value: &str, allow_loopback: bool) -> Result<url::Url> {
    // Never include the supplied URL in errors: its query may be a credential.
    let parsed = url::Url::parse(value).map_err(|_| anyhow::anyhow!("invalid OAuth URL"))?;
    if parsed.host().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        bail!("OAuth URLs must be absolute and must not contain userinfo or fragments");
    }
    if is_loopback(&parsed) && !allow_loopback {
        bail!("remote OAuth metadata must not target loopback endpoints");
    }
    if parsed.scheme() != "https"
        && !(allow_loopback && parsed.scheme() == "http" && is_loopback(&parsed))
    {
        bail!("OAuth requires HTTPS, except for explicitly configured loopback resources");
    }
    Ok(parsed)
}

/// Validate an MCP OAuth resource before login or credential access. HTTP is
/// accepted only for literal loopback addresses or `localhost`, not LAN hosts.
pub fn validate_mcp_url(url: &str) -> Result<()> {
    checked_url(url, true).map(|_| ())
}

pub(super) fn allow_loopback(url: &str) -> Result<bool> {
    Ok(is_loopback(&checked_url(url, true)?))
}
