// Purpose: Describe the environment, configuration, local store or approved external source behind each provider status.
// Invariants: Use nonempty assignments and provider trust checks. Return labels and source descriptions without secret values.
// Outbound module/file tree:
// crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/azure.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/mod.rs
// └── crates/jcode-base/src/auth/status_assessment.rs
//! Describe the credential authority used by each provider status row.
use super::*;
use std::path::Path;

fn env_var_nonempty(key: &str) -> bool {
    jcode_env::var(key)
        .ok()
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn config_file_has_key(file_name: &str, env_key: &str) -> bool {
    let Ok(config_dir) = crate::storage::app_config_dir() else {
        return false;
    };
    let path = config_dir.join(file_name);
    config_file_contains_assignment(&path, env_key)
}

fn config_file_contains_assignment(path: &Path, env_key: &str) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    let prefix = format!("{env_key}=");
    content.lines().any(|line| {
        line.strip_prefix(&prefix)
            .map(|value| !value.trim().trim_matches('"').trim_matches('\'').is_empty())
            .unwrap_or(false)
    })
}

pub(super) fn summarize_sources(
    sources: Vec<Option<(AuthCredentialSource, String)>>,
) -> (AuthCredentialSource, String) {
    let mut collected = Vec::new();
    for source in sources.into_iter().flatten() {
        if !collected.iter().any(|(_, detail)| detail == &source.1) {
            collected.push(source);
        }
    }
    match collected.len() {
        0 => (AuthCredentialSource::None, "not configured".to_string()),
        1 => {
            let mut iter = collected.into_iter();
            if let Some(only) = iter.next() {
                only
            } else {
                unreachable!("collected.len() == 1 but no source was present")
            }
        }
        _ => (
            AuthCredentialSource::Mixed,
            collected
                .into_iter()
                .map(|(_, detail)| detail)
                .collect::<Vec<_>>()
                .join(" + "),
        ),
    }
}

pub(super) fn env_source(env_key: &str) -> Option<(AuthCredentialSource, String)> {
    env_var_nonempty(env_key).then(|| {
        (
            AuthCredentialSource::EnvironmentVariable,
            format!("{env_key} environment variable"),
        )
    })
}

pub(super) fn config_source(
    env_key: &str,
    file_name: &str,
    path_label: impl Into<String>,
) -> Option<(AuthCredentialSource, String)> {
    config_file_has_key(file_name, env_key).then(|| {
        (
            AuthCredentialSource::AppConfigFile,
            format!("{} ({env_key})", path_label.into()),
        )
    })
}

pub(super) fn external_api_key_source(env_key: &str) -> Option<(AuthCredentialSource, String)> {
    crate::auth::external::load_api_key_for_env(env_key).map(|_| {
        (
            AuthCredentialSource::TrustedExternalFile,
            format!("trusted external auth import ({env_key})"),
        )
    })
}

pub(super) fn azure_entra_source() -> Option<(AuthCredentialSource, String)> {
    crate::auth::azure::uses_entra_id().then(|| {
        (
            AuthCredentialSource::AzureDefaultCredential,
            "Azure DefaultAzureCredential".to_string(),
        )
    })
}

pub(super) fn anthropic_oauth_source(
    status: &AuthStatus,
) -> Option<(AuthCredentialSource, String)> {
    if !status.anthropic.has_oauth {
        return None;
    }
    let accounts = match crate::auth::claude::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not inspect claude credential source: {error:#}"
            ));
            return None;
        }
    };
    if !accounts.is_empty() {
        return Some((
            AuthCredentialSource::JcodeManagedFile,
            "~/.jcode/auth.json".to_string(),
        ));
    }
    if let Some(source) = crate::auth::claude::preferred_external_auth_source()
        && let Ok(path) = source.path()
        && crate::config::Config::external_auth_source_allowed_for_path(source.source_id(), &path)
    {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            format!("trusted external file ({})", path.display()),
        ));
    }
    if crate::auth::external::load_anthropic_oauth_tokens().is_some() {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            "trusted external auth import".to_string(),
        ));
    }
    None
}

pub(super) fn openai_oauth_source(status: &AuthStatus) -> Option<(AuthCredentialSource, String)> {
    if !status.openai_has_oauth {
        return None;
    }
    let accounts = match crate::auth::codex::list_accounts() {
        Ok(accounts) => accounts,
        Err(error) => {
            crate::logging::warn(&format!(
                "Could not inspect codex credential source: {error:#}"
            ));
            return None;
        }
    };
    if !accounts.is_empty() {
        return Some((
            AuthCredentialSource::JcodeManagedFile,
            "~/.jcode/openai-auth.json".to_string(),
        ));
    }
    if crate::auth::codex::legacy_auth_allowed() && crate::auth::codex::legacy_auth_source_exists()
    {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            "trusted legacy Codex auth file".to_string(),
        ));
    }
    if crate::auth::external::load_openai_oauth_tokens().is_some() {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            "trusted external auth import".to_string(),
        ));
    }
    None
}

pub(super) fn gemini_source() -> Option<(AuthCredentialSource, String)> {
    if let Ok(path) = crate::auth::gemini::tokens_path()
        && path.exists()
    {
        return Some((
            AuthCredentialSource::JcodeManagedFile,
            format!("{}", path.display()),
        ));
    }
    if let Ok(path) = crate::auth::gemini::gemini_cli_oauth_path()
        && path.exists()
        && crate::config::Config::external_auth_source_allowed_for_path(
            crate::auth::gemini::GEMINI_CLI_AUTH_SOURCE_ID,
            &path,
        )
    {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            format!("trusted Gemini CLI file ({})", path.display()),
        ));
    }
    crate::auth::external::load_gemini_oauth_tokens().map(|_| {
        (
            AuthCredentialSource::TrustedExternalFile,
            "trusted external auth import".to_string(),
        )
    })
}

pub(super) fn antigravity_source() -> Option<(AuthCredentialSource, String)> {
    antigravity::official_cli_path().map(|path| {
        (
            AuthCredentialSource::LocalCliSession,
            format!(
                "Official Antigravity CLI: {} (login managed by agy)",
                path.display()
            ),
        )
    })
}

pub(super) fn google_source() -> Option<(AuthCredentialSource, String)> {
    crate::auth::google::credential_source()
}

pub(super) fn cursor_source() -> Option<(AuthCredentialSource, String)> {
    if env_var_nonempty("CURSOR_ACCESS_TOKEN") || env_var_nonempty("CURSOR_API_KEY") {
        return Some((
            AuthCredentialSource::EnvironmentVariable,
            "CURSOR_ACCESS_TOKEN / CURSOR_API_KEY environment variable".to_string(),
        ));
    }
    if let Ok(file_path) = crate::auth::cursor::cursor_auth_file_path()
        && file_path.exists()
        && crate::config::Config::external_auth_source_allowed_for_path(
            crate::auth::cursor::CURSOR_AUTH_FILE_SOURCE_ID,
            &file_path,
        )
    {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            format!("trusted Cursor auth file ({})", file_path.display()),
        ));
    }
    if let Some(source) = crate::auth::cursor::preferred_external_auth_source()
        && matches!(
            source,
            crate::auth::cursor::ExternalCursorAuthSource::CursorVscdb
        )
        && let Ok(path) = source.path()
    {
        return Some((
            AuthCredentialSource::TrustedExternalAppState,
            format!("trusted Cursor app state ({})", path.display()),
        ));
    }
    if config_source("CURSOR_API_KEY", "cursor.env", "~/.config/jcode/cursor.env").is_some() {
        return config_source("CURSOR_API_KEY", "cursor.env", "~/.config/jcode/cursor.env");
    }
    None
}

pub(super) fn copilot_source() -> Option<(AuthCredentialSource, String)> {
    if env_var_nonempty("COPILOT_GITHUB_TOKEN")
        || env_var_nonempty("GH_TOKEN")
        || env_var_nonempty("GITHUB_TOKEN")
    {
        return Some((
            AuthCredentialSource::EnvironmentVariable,
            "COPILOT_GITHUB_TOKEN / GH_TOKEN / GITHUB_TOKEN".to_string(),
        ));
    }

    for source in [
        crate::auth::copilot::ExternalCopilotAuthSource::ConfigJson,
        crate::auth::copilot::ExternalCopilotAuthSource::HostsJson,
        crate::auth::copilot::ExternalCopilotAuthSource::AppsJson,
    ] {
        let path = source.path();
        if path.exists()
            && crate::config::Config::external_auth_source_allowed_for_path(
                source.source_id(),
                &path,
            )
        {
            return Some((
                AuthCredentialSource::TrustedExternalFile,
                format!("trusted Copilot file ({})", path.display()),
            ));
        }
    }

    if crate::auth::external::load_copilot_oauth_token().is_some() {
        return Some((
            AuthCredentialSource::TrustedExternalFile,
            "trusted external auth import".to_string(),
        ));
    }

    match crate::auth::copilot::load_github_token() {
        Ok(_) => Some((
            AuthCredentialSource::LocalCliSession,
            "gh CLI token fallback".to_string(),
        )),
        Err(error) => {
            crate::logging::debug(&format!(
                "Copilot CLI credential source unavailable: {error:#}"
            ));
            None
        }
    }
}
