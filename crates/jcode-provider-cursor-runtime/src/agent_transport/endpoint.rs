// Purpose: Resolve the regional agent host and the advertised Cursor CLI build.
// Invariants: Prefer explicit overrides, normalize the host for TLS and retain defaults when local configuration is unavailable.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/endpoint.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/endpoint.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/exec.rs
// └── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
const AGENT_HOST: &str = "agentn.global.api5.cursor.sh";

/// Fallback client build advertised to Cursor's agent service when no local
/// `cursor-agent` installation is available. Prefer the installed build below:
/// Cursor gates AgentService features on this value and rejects stale clients.
const CLI_CLIENT_VERSION_DEFAULT: &str = "cli-2026.08.25-3e8eec8";

pub(super) fn stream_debug(message: impl std::fmt::Display) {
    if jcode_env::var_os("CURSOR_STREAM_DEBUG").is_some() {
        eprintln!("cursor-stream: {message}");
    }
}

fn valid_cli_build_id(value: &str) -> bool {
    let Some((date, commit)) = value.split_once('-') else {
        return false;
    };
    let mut date_parts = date.split('.');
    matches!(
        (date_parts.next(), date_parts.next(), date_parts.next(), date_parts.next()),
        (Some(year), Some(month), Some(day), None)
            if year.len() == 4
                && month.len() == 2
                && day.len() == 2
                && year.chars().all(|ch| ch.is_ascii_digit())
                && month.chars().all(|ch| ch.is_ascii_digit())
                && day.chars().all(|ch| ch.is_ascii_digit())
    ) && !commit.is_empty()
        && commit.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn installed_cli_build_id() -> Option<String> {
    let shim = match jcode_base::storage::user_home_path(".local/bin/cursor-agent") {
        Ok(path) => path,
        Err(err) => {
            stream_debug(format_args!("cannot locate cursor-agent: {err}"));
            return None;
        }
    };
    let resolved = match std::fs::canonicalize(shim) {
        Ok(path) => path,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            stream_debug(format_args!("cannot resolve cursor-agent: {err}"));
            return None;
        }
    };
    let mut components = resolved.components();
    while let Some(component) = components.next() {
        if component.as_os_str() == "versions" {
            let version = components.next()?.as_os_str().to_str()?.to_string();
            return valid_cli_build_id(&version).then_some(version);
        }
    }
    None
}

pub(crate) fn cli_client_version() -> String {
    match jcode_env::var("JCODE_CURSOR_CLI_VERSION") {
        Ok(version) if !version.trim().is_empty() => return version.trim().to_owned(),
        Err(std::env::VarError::NotUnicode(_)) => {
            stream_debug("ignoring non-Unicode JCODE_CURSOR_CLI_VERSION")
        }
        _ => {}
    }
    installed_cli_build_id()
        .map(|version| format!("cli-{version}"))
        .unwrap_or_else(|| CLI_CLIENT_VERSION_DEFAULT.to_string())
}

/// Extract a bare host from a value that may be a full URL, a host with a
/// scheme, or a host with trailing path/port noise.
///
/// The result is used directly as a DNS name (`TcpStream::connect`) and as the
/// TLS `ServerName`, so it has to be a bare host: a leftover `:443` suffix or a
/// trailing path makes both of those fail.
pub(super) fn normalize_agent_host(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let raw = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let host = raw.split('/').next()?.trim();
    // Drop any explicit port. Connections are always made on 443, so a port in
    // the cached or overridden value is noise that would otherwise land inside
    // the DNS name and the TLS SNI value.
    let host = host.split(':').next().unwrap_or(host).trim();
    if host.is_empty() {
        None
    } else {
        Some(host.to_ascii_lowercase())
    }
}

/// Regional agent host cached by the official `cursor-agent` CLI.
///
/// `cursor-agent` bootstraps `GetServerConfig` and caches the endpoint its team
/// is actually routed to. Teams pinned to a region reject the `global` host with
/// "This region is not yet available for your team" (issue #637), so reuse the
/// CLI's cached value when it is present.
fn agent_host_from_cursor_cli_config() -> Option<String> {
    let path = match jcode_base::storage::user_home_path(".cursor/cli-config.json") {
        Ok(path) => path,
        Err(err) => {
            jcode_base::logging::warn(&format!(
                "Cursor: cannot locate ~/.cursor/cli-config.json ({err}); \
                 falling back to the global agent host"
            ));
            return None;
        }
    };
    // A missing file is the normal case for users who never ran `cursor-agent`,
    // so that is not worth warning about. Anything else (unreadable, malformed,
    // unexpected shape) is worth surfacing: silently discarding it is what made
    // issue #637 hard to diagnose in the first place.
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            jcode_base::logging::warn(&format!(
                "Cursor: cannot read {} ({err}); falling back to the global agent host",
                path.display()
            ));
            return None;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(err) => {
            jcode_base::logging::warn(&format!(
                "Cursor: {} is not valid JSON ({err}); falling back to the global agent host",
                path.display()
            ));
            return None;
        }
    };
    let Some(url_config) = value
        .get("serverConfigCache")
        .and_then(|cache| cache.get("agentUrlConfig"))
    else {
        jcode_base::logging::warn(&format!(
            "Cursor: {} has no serverConfigCache.agentUrlConfig; \
             falling back to the global agent host. Running `cursor-agent status` \
             usually repopulates it.",
            path.display()
        ));
        return None;
    };
    let candidate = url_config
        .get("agentnUrl")
        .and_then(|v| v.as_str())
        .or_else(|| url_config.get("agentUrl").and_then(|v| v.as_str()));
    let Some(host) = candidate.and_then(normalize_agent_host) else {
        jcode_base::logging::warn(&format!(
            "Cursor: {} has no usable agentnUrl/agentUrl host (found {candidate:?}); \
             falling back to the global agent host",
            path.display()
        ));
        return None;
    };
    jcode_base::logging::info(&format!(
        "Cursor: using regional agent host {host} from {}",
        path.display()
    ));
    Some(host)
}

/// Resolve the Cursor agent host, in precedence order:
/// 1. `JCODE_CURSOR_AGENT_HOST` / `CURSOR_AGENT_HOST` (explicit override)
/// 2. `~/.cursor/cli-config.json` regional endpoint cached by `cursor-agent`
/// 3. the `global` host, as a last-resort fallback
pub(crate) fn agent_host() -> String {
    for var in ["JCODE_CURSOR_AGENT_HOST", "CURSOR_AGENT_HOST"] {
        if let Ok(raw) = jcode_env::var(var) {
            // Normalize overrides too. These get copied straight out of
            // `cli-config.json` or a browser, so `https://host/path` and
            // `host:443` are both likely spellings and both have to work.
            if let Some(host) = normalize_agent_host(&raw) {
                return host;
            }
        }
    }
    agent_host_from_cursor_cli_config().unwrap_or_else(|| AGENT_HOST.to_string())
}
