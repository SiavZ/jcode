// Purpose: Read Copilot CLI and legacy token files and query gh for a specific host.
// Invariants: Validate external paths and reject empty, unrecognized or incorrectly scoped token candidates.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/commands.rs
// ├── crates/jcode-base/src/auth/copilot_endpoints.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: gh [runtime]
// ├── external: jcode_env [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/copilot/token_files.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests.rs
// ├── crates/jcode-base/src/auth/copilot_auth_tests/files.rs
// └── crates/jcode-base/src/auth/copilot_enterprise_tests.rs
use super::*;

#[cfg(test)]
pub(super) fn load_token_from_config_json(path: &Path) -> Result<String> {
    load_token_from_config_json_with_host(path, &CopilotEndpoints::from_enterprise_url(None)?)
}

pub(super) fn load_token_from_config_json_with_host(
    path: &Path,
    endpoints: &CopilotEndpoints,
) -> Result<String> {
    let path = crate::storage::validate_external_auth_file(path)?;
    let data = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;
    let value: Value = serde_json::from_str(&data)
        .with_context(|| format!("Failed to parse {}", path.display()))?;
    let token = find_host_token(&value, &endpoints.host);
    token.ok_or_else(|| anyhow::anyhow!("No GitHub token found in {}", path.display()))
}

pub(super) fn find_host_token(value: &Value, host: &str) -> Option<String> {
    if let Some(token) = value.as_object().and_then(|entries| {
        entries.iter().find_map(|(raw, entry)| {
            CopilotEndpoints::from_enterprise_url(Some(raw))
                .is_ok_and(|endpoints| endpoints.host == host)
                .then(|| find_token_in_value(entry))
                .flatten()
        })
    }) {
        return Some(token);
    }
    if let Some(auth) = value.get("auth")
        && let Some(token) = find_host_token(auth, host)
    {
        return Some(token);
    }
    if let Some(users) = value.get("logged_in_users").and_then(Value::as_array)
        && let Some(token) = users.iter().find_map(|entry| {
            let entry_host = entry.get("github_host").and_then(Value::as_str);
            // Legacy official CLI entries omit github_host for public GitHub.
            let matches = match entry_host {
                Some(raw) => CopilotEndpoints::from_enterprise_url(Some(raw))
                    .is_ok_and(|endpoints| endpoints.host == host),
                None => host == PUBLIC_GITHUB_HOST,
            };
            matches.then(|| find_token_in_value(entry)).flatten()
        })
    {
        return Some(token);
    }
    let scoped_host = value.get("github_host").and_then(Value::as_str);
    if scoped_host.is_some_and(|raw| {
        CopilotEndpoints::from_enterprise_url(Some(raw))
            .is_ok_and(|endpoints| endpoints.host == host)
    }) || (scoped_host.is_none() && host == PUBLIC_GITHUB_HOST)
    {
        // Only direct legacy token fields are unscoped. Never recursively select
        // another hostname's token from a mixed-host config object.
        for key in ["oauth_token", "token", "github_token", "access_token"] {
            if let Some(token) = value
                .get(key)
                .and_then(Value::as_str)
                .and_then(normalize_candidate_token)
            {
                return Some(token);
            }
        }
    }
    None
}

fn find_token_in_value(value: &Value) -> Option<String> {
    match value {
        Value::String(token) => normalize_candidate_token(token),
        Value::Array(items) => items.iter().find_map(find_token_in_value),
        Value::Object(map) => {
            for key in ["oauth_token", "token", "github_token", "access_token"] {
                if let Some(token) = map.get(key).and_then(find_token_in_value) {
                    return Some(token);
                }
            }
            map.values().find_map(find_token_in_value)
        }
        _ => None,
    }
}

pub(super) fn normalize_candidate_token(token: &str) -> Option<String> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }

    if token.starts_with("gho_")
        || token.starts_with("ghu_")
        || token.starts_with("github_pat_")
        || token.starts_with("ghs_")
    {
        return Some(token.to_string());
    }

    None
}

pub(super) fn load_token_from_gh_cli(host: &str) -> Option<String> {
    if !crate::auth::command_exists("gh") {
        return None;
    }

    let output = jcode_env::command("gh")
        .args(["auth", "token", "--hostname", host])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let token = String::from_utf8(output.stdout).ok()?;
    normalize_candidate_token(&token)
}

/// Parse a Copilot config JSON file to extract the oauth_token.
/// Format: { "github.com": { "oauth_token": "gho_xxxx", "user": "..." } }
#[cfg(test)]
pub(super) fn load_token_from_json(path: &Path) -> Result<String> {
    load_token_from_json_with_host(path, PUBLIC_GITHUB_HOST)
}

pub(super) fn load_token_from_json_with_host(path: &Path, host: &str) -> Result<String> {
    load_token_from_json_for_host(path, host, false)
}

/// `saved_only` keeps entries written by `jcode login`, so a Jcode grant wins
/// over an older token another tool left for the same host.
pub(super) fn load_token_from_json_for_host(
    path: &Path,
    host: &str,
    saved_only: bool,
) -> Result<String> {
    let path = crate::storage::validate_external_auth_file(path)?;
    let data = std::fs::read_to_string(&path)
        .with_context(|| format!("Failed to read {}", path.display()))?;

    let config: HashMap<String, HashMap<String, serde_json::Value>> =
        serde_json::from_str(&data)
            .with_context(|| format!("Failed to parse {}", path.display()))?;

    let token = select_preferred_token(&config, host, saved_only)
        .ok_or_else(|| anyhow::anyhow!("No oauth_token found in {}", path.display()))?;

    Ok(token.clone())
}

pub(super) fn select_preferred_token<'a>(
    config: &'a HashMap<String, HashMap<String, serde_json::Value>>,
    selected_host: &str,
    saved_only: bool,
) -> Option<&'a String> {
    config
        .iter()
        .filter_map(|(host, value)| {
            if saved_only && value.get("jcode_saved").and_then(Value::as_bool) != Some(true) {
                return None;
            }
            let token = match value.get("oauth_token") {
                Some(serde_json::Value::String(token)) if !token.is_empty() => token,
                _ => return None,
            };

            let normalized_host = if selected_host == PUBLIC_GITHUB_HOST {
                normalize_github_host_key(host)?
            } else {
                let key = host.trim().strip_prefix("https://").unwrap_or(host.trim());
                let key = key.trim_end_matches('/');
                let key = key
                    .strip_suffix(&format!(":{GITHUB_COPILOT_CLIENT_ID}"))
                    .unwrap_or(key);
                if !key.eq_ignore_ascii_case(selected_host) {
                    return None;
                }
                selected_host.to_string()
            };
            let raw_host = host.trim().to_ascii_lowercase();
            Some((
                if selected_host == PUBLIC_GITHUB_HOST {
                    github_host_priority(&raw_host, &normalized_host)
                } else {
                    u8::from(host.trim() != selected_host)
                },
                normalized_host,
                raw_host,
                token,
            ))
        })
        .min_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then_with(|| left.1.cmp(&right.1))
                .then_with(|| left.2.cmp(&right.2))
        })
        .map(|(_, _, _, token)| token)
}

fn github_host_priority(raw_host: &str, normalized_host: &str) -> u8 {
    if raw_host == "github.com" {
        0
    } else if normalized_host == "github.com" {
        1
    } else if raw_host == "api.github.com" {
        2
    } else if normalized_host == "api.github.com" {
        3
    } else {
        4
    }
}

pub(super) fn normalize_github_host_key(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty() {
        return None;
    }

    let host = host
        .strip_prefix("https://")
        .or_else(|| host.strip_prefix("http://"))
        .unwrap_or(host)
        .trim_end_matches('/');
    let host = host.split('/').next().unwrap_or_default().trim();
    // GitHub's `apps.json` keys carry a client-id suffix
    // (`github.com:Iv1.b507a08c87ecfe98`), so the host must also be split on
    // ':' or valid credentials are silently discarded (issue #641).
    // `split` always yields at least one element, so this cannot lose the host.
    let host = host.split(':').next().unwrap_or(host).trim();
    let host = host.to_ascii_lowercase();

    if host == "github.com" || host == "api.github.com" || host.ends_with(".github.com") {
        Some(host)
    } else {
        None
    }
}
