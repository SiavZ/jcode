// Purpose: Resolve protected resource and issuer metadata with bounded HTTP reads and origin fallback.
// Invariants: Validate advertised metadata and resource coverage before use, refuse redirects and bypass proxies for loopback.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/resource.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/oauth_discovery.rs
// ├── crates/jcode-base/src/mcp/oauth.rs
// ├── crates/jcode-base/src/mcp/oauth/login.rs
// ├── crates/jcode-base/src/mcp/oauth/token.rs
// ├── crates/jcode-base/src/mcp/oauth_part_02_tests.rs
// ├── crates/jcode-base/src/mcp/oauth_part_03_tests.rs
// └── crates/jcode-base/src/mcp/oauth_part_04_tests.rs
use super::*;
// Discovery -----------------------------------------------------------------

#[derive(Deserialize)]
struct ProtectedResourceMetadata {
    authorization_servers: Vec<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
    pub(super) resource: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AuthServerMetadata {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub registration_endpoint: Option<String>,
    #[serde(default)]
    pub scopes_supported: Vec<String>,
    #[serde(default)]
    pub code_challenge_methods_supported: Option<Vec<String>>,
    #[serde(default)]
    pub authorization_response_iss_parameter_supported: bool,
    #[serde(default)]
    pub token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// Parse parameters only from a Bearer challenge, respecting quoted commas and
/// quoted-pair escaping, optional whitespace, and case-insensitive names. A
/// duplicate requested parameter is ambiguous and is deliberately rejected.
pub(crate) fn www_authenticate_param(header: &str, key: &str) -> Option<String> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (index, byte) in header.bytes().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == b'"' {
            quoted = !quoted;
        }
        if byte == b',' && !quoted {
            chunks.push(&header[start..index]);
            start = index + 1;
        }
    }
    if quoted || escaped {
        return None;
    }
    chunks.push(&header[start..]);
    let mut bearer = false;
    let mut found = None;
    for chunk in chunks {
        let mut item = chunk.trim();
        let first_end = item
            .find(|ch: char| ch.is_ascii_whitespace() || ch == '=')
            .unwrap_or(item.len());
        let first = &item[..first_end];
        let rest = item[first_end..].trim_start();
        if !rest.starts_with('=') {
            bearer = first.eq_ignore_ascii_case("Bearer");
            item = rest;
        }
        if !bearer {
            continue;
        }
        let Some((name, value)) = item.split_once('=') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case(key) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let value = value.trim();
        let decoded = if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
        {
            let mut decoded = String::new();
            let mut chars = inner.chars();
            while let Some(ch) = chars.next() {
                decoded.push(if ch == '\\' { chars.next()? } else { ch });
            }
            decoded
        } else {
            if value.is_empty()
                || value
                    .chars()
                    .any(|ch| ch.is_ascii_whitespace() || ch == '"')
            {
                return None;
            }
            value.to_string()
        };
        found = Some(decoded);
    }
    found
}

/// Protected-resource metadata tries path-specific discovery, then the origin.
pub(super) fn well_known(base: &url::Url, suffix: &str) -> Vec<String> {
    let origin = base.origin().ascii_serialization();
    let path = base.path().trim_end_matches('/');
    let mut urls = Vec::new();
    if !path.is_empty() {
        urls.push(format!("{origin}/.well-known/{suffix}{path}"));
    }
    urls.push(format!("{origin}/.well-known/{suffix}"));
    urls
}

pub(super) fn auth_metadata_urls(issuer: &url::Url) -> Vec<String> {
    let origin = issuer.origin().ascii_serialization();
    let path = issuer.path().trim_end_matches('/');
    let mut urls = vec![
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{origin}/.well-known/openid-configuration{path}"),
    ];
    if !path.is_empty() {
        urls.push(format!("{origin}{path}/.well-known/openid-configuration"));
    }
    urls
}

pub(super) async fn get_json<T: for<'de> Deserialize<'de>>(
    value: &str,
    local: bool,
) -> Result<Option<T>> {
    let endpoint = checked_url(value, local)?;
    let response = http_for(&endpoint)?
        .get(endpoint)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("OAuth metadata request failed"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND
        || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED
    {
        return Ok(None);
    }
    if !response.status().is_success() {
        bail!(
            "OAuth metadata endpoint returned HTTP {}",
            response.status()
        );
    }
    serde_json::from_slice(&response_bytes(response).await?)
        .map(Some)
        .map_err(|_| anyhow::anyhow!("OAuth metadata endpoint returned invalid JSON"))
}

pub(super) fn validate_auth_metadata(
    meta: &AuthServerMetadata,
    issuer: &str,
    local: bool,
) -> Result<()> {
    if meta.issuer != issuer {
        bail!("OAuth metadata issuer does not match the discovered issuer");
    }
    checked_url(&meta.authorization_endpoint, local)?;
    checked_url(&meta.token_endpoint, local)?;
    if let Some(endpoint) = &meta.registration_endpoint {
        checked_url(endpoint, local)?;
    }
    // The 2025-06-18 baseline predates mandatory capability advertisement, so
    // absence is compatible. An explicit list excluding S256 is not.
    if meta
        .code_challenge_methods_supported
        .as_ref()
        .is_some_and(|methods| !methods.iter().any(|method| method == "S256"))
    {
        bail!("authorization server does not support PKCE S256");
    }
    Ok(())
}

pub(super) struct Discovery {
    pub(super) auth_server: AuthServerMetadata,
    pub(super) scope: Option<String>,
    pub(super) resource: String,
    pub(super) local: bool,
    /// No protected-resource metadata: the MCP origin is the issuer, and
    /// grants omit `resource` (MCP 2025-03-26 behavior).
    pub(super) legacy: bool,
}

/// Whether credentials issued for `granted` may be sent to `requested`. The
/// MCP spec allows protected-resource metadata to name a parent resource of
/// the endpoint (Slack names `https://mcp.slack.com` for `/mcp`). A prefix
/// must end on a path-segment boundary and stay on the same origin.
pub(super) fn resource_covers(granted: &str, requested: &str) -> bool {
    let granted = canonical_resource(granted);
    let requested = canonical_resource(requested);
    if granted.is_empty() || requested.is_empty() {
        return false;
    }
    if granted == requested {
        return true;
    }
    let (Ok(granted_url), Ok(requested_url)) =
        (url::Url::parse(&granted), url::Url::parse(&requested))
    else {
        return false;
    };
    granted_url.origin() == requested_url.origin()
        && requested
            .strip_prefix(&granted)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// MCP 2025-03-26 servers publish no protected-resource metadata. Their
/// authorization server is the MCP origin. Unlike that revision's default
/// endpoint guessing, require published metadata, so a server that does not
/// use OAuth at all fails with a clear error instead of a failed registration.
pub(super) async fn legacy_auth_server(
    parsed: &url::Url,
    local: bool,
) -> Result<AuthServerMetadata> {
    let issuer = parsed.origin().ascii_serialization();
    let endpoint = format!("{issuer}/.well-known/oauth-authorization-server");
    let meta = get_json::<AuthServerMetadata>(&endpoint, local)
        .await?
        .context("MCP server publishes neither OAuth protected-resource nor authorization-server metadata")?;
    // The issuer must be the MCP origin, with or without a trailing slash.
    if meta.issuer.trim_end_matches('/') != issuer {
        bail!("OAuth metadata issuer does not match the MCP server origin");
    }
    validate_auth_metadata(&meta, &meta.issuer, local)?;
    Ok(meta)
}

pub(super) async fn discover(mcp_url: &str) -> Result<Discovery> {
    let parsed = checked_url(mcp_url, true)?;
    let local = is_loopback(&parsed);
    let resource = canonical_resource(mcp_url);
    let probe = http_for(&parsed)?
        .post(parsed.clone())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(
            reqwest::header::ACCEPT,
            "application/json, text/event-stream",
        )
        .body(r#"{"jsonrpc":"2.0","id":0,"method":"ping"}"#)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("MCP OAuth discovery probe failed"))?;
    if probe.status().is_redirection() {
        bail!("MCP OAuth discovery refuses redirects");
    }
    let challenges = if probe.status() == reqwest::StatusCode::UNAUTHORIZED {
        probe
            .headers()
            .get_all(reqwest::header::WWW_AUTHENTICATE)
            .iter()
            .map(|header| header.to_str().map(str::to_owned))
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("OAuth challenge header is not valid text")?
    } else {
        Vec::new()
    };
    let mut scope = challenges
        .iter()
        .find_map(|header| www_authenticate_param(header, "scope"));
    let advertised = challenges
        .iter()
        .find_map(|header| www_authenticate_param(header, "resource_metadata"));
    let prm_urls = advertised
        .clone()
        .map(|url| vec![url])
        .unwrap_or_else(|| well_known(&parsed, "oauth-protected-resource"));
    let mut prm = None;
    for endpoint in prm_urls {
        if let Some(meta) = get_json::<ProtectedResourceMetadata>(&endpoint, local).await? {
            let resource_url = checked_url(&meta.resource, local)?;
            if resource_url.query().is_some() || !resource_covers(&meta.resource, &resource) {
                bail!("OAuth protected-resource metadata does not match the MCP resource");
            }
            if meta.authorization_servers.is_empty() {
                bail!("OAuth resource metadata has no authorization servers");
            }
            prm = Some(meta);
            break;
        }
    }
    let Some(prm) = prm else {
        // A server that advertised metadata must serve it. Only a server that
        // never mentioned protected-resource metadata gets the legacy path.
        if advertised.is_some() {
            bail!("MCP server does not publish OAuth protected-resource metadata");
        }
        return Ok(Discovery {
            auth_server: legacy_auth_server(&parsed, local).await?,
            scope,
            resource,
            local,
            legacy: true,
        });
    };
    if scope.is_none() && !prm.scopes_supported.is_empty() {
        scope = Some(prm.scopes_supported.join(" "));
    }
    let issuer = &prm.authorization_servers[0];
    let issuer_url = checked_url(issuer, local)?;
    if issuer_url.query().is_some() {
        bail!("OAuth issuer must not contain a query");
    }
    let mut auth_server = None;
    for endpoint in auth_metadata_urls(&issuer_url) {
        if let Some(meta) = get_json::<AuthServerMetadata>(&endpoint, local).await? {
            validate_auth_metadata(&meta, issuer, local)?;
            auth_server = Some(meta);
            break;
        }
    }
    Ok(Discovery {
        auth_server: auth_server.context("authorization server does not publish OAuth metadata")?,
        scope,
        resource: prm.resource,
        local,
        legacy: false,
    })
}

pub(super) async fn response_bytes(mut response: reqwest::Response) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|len| len > MAX_JSON_BYTES as u64)
    {
        bail!("OAuth response is too large");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("could not read OAuth response"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_JSON_BYTES {
            bail!("OAuth response is too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) fn http_for(endpoint: &url::Url) -> Result<reqwest::Client> {
    if is_loopback(endpoint) {
        return http();
    }
    static REMOTE_HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = REMOTE_HTTP.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(DISCOVERY_TIMEOUT)
        .build()
        .context("could not configure OAuth HTTP client")?;
    Ok(REMOTE_HTTP.get_or_init(|| client).clone())
}

pub(super) fn http() -> Result<reqwest::Client> {
    static HTTP: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = HTTP.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // Never proxy plaintext loopback credentials via environment proxies.
        .no_proxy()
        // Pin localhost rather than trusting a DNS lookup for this exception.
        .resolve("localhost", std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
        .timeout(DISCOVERY_TIMEOUT)
        .build()
        .context("could not configure loopback OAuth HTTP client")?;
    Ok(HTTP.get_or_init(|| client).clone())
}
