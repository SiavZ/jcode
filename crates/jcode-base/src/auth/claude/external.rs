// Purpose: Probe Claude Code and OpenCode sources, manage their approvals and read file, environment or Keychain credentials.
// Invariants: Separate presence checks from secret reads and keep path approvals separate from native source consent.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/commands.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_env [runtime]
// ├── external: macOS security [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion_tests.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_binding.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_publication_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/claude_tests.rs
// └── crates/jcode-base/src/auth/claude_tests/external.rs
use super::*;

pub fn preferred_external_auth_source() -> Option<ExternalClaudeAuthSource> {
    [
        ExternalClaudeAuthSource::ClaudeCode,
        ExternalClaudeAuthSource::OpenCode,
    ]
    .into_iter()
    .find(|source| match source {
        ExternalClaudeAuthSource::ClaudeCode => {
            source.path().map(|path| path.exists()).unwrap_or(false)
        }
        ExternalClaudeAuthSource::OpenCode => {
            source.path().map(|path| path.exists()).unwrap_or(false)
                && crate::auth::external::source_has_anthropic_oauth(
                    crate::auth::external::ExternalAuthSource::OpenCode,
                )
        }
    })
}

pub fn has_unconsented_external_auth() -> Option<ExternalClaudeAuthSource> {
    let source = preferred_external_auth_source()?;
    let allowed = source
        .path()
        .ok()
        .map(|path| match source {
            ExternalClaudeAuthSource::OpenCode => {
                crate::config::Config::external_auth_source_allowed_for_path(
                    source.source_id(),
                    &path,
                ) || crate::config::Config::external_auth_source_allowed_for_path(
                    crate::auth::external::OPENCODE_AUTH_JSON_SOURCE_ID,
                    &path,
                )
            }
            ExternalClaudeAuthSource::ClaudeCode => {
                crate::config::Config::external_auth_source_allowed_for_path(
                    source.source_id(),
                    &path,
                )
            }
        })
        .unwrap_or(false);
    if allowed { None } else { Some(source) }
}

pub fn trust_external_auth_source(source: ExternalClaudeAuthSource) -> Result<()> {
    let path = source.path()?;
    crate::config::Config::allow_external_auth_source_for_path(source.source_id(), &path)?;
    if matches!(source, ExternalClaudeAuthSource::OpenCode) {
        crate::config::Config::allow_external_auth_source_for_path(
            crate::auth::external::OPENCODE_AUTH_JSON_SOURCE_ID,
            &path,
        )?;
    }
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

// Load credentials from the active jcode account (multi-account aware).

/// Read the `CLAUDE_CODE_OAUTH_TOKEN` env var if it holds a usable credential.
///
/// Claude Code (and the recovery workflow for SSH sessions) sets this to the
/// JSON blob `claude setup-token` produces. We also tolerate a bare access
/// token string for forward compatibility.
pub fn load_claude_code_credentials() -> Result<ClaudeCredentials> {
    let path = crate::storage::validate_external_auth_file(&claude_code_path()?)?;
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Could not read credentials from {:?}", path))?;

    parse_claude_code_credentials_blob(&content)
        .with_context(|| format!("Could not parse Claude credentials from {:?}", path))
}

pub(super) fn load_claude_code_env_credentials() -> Option<ClaudeCredentials> {
    let raw = jcode_env::var(CLAUDE_CODE_OAUTH_TOKEN_ENV).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(creds) = parse_claude_code_credentials_blob(trimmed) {
        return Some(creds);
    }

    // Bare token (no JSON wrapper): treat as an access token with unknown
    // expiry. expires_at = 0 marks it expired so a refresh is attempted, but a
    // bare token has no refresh token, so it is only useful while still valid.
    if !trimmed.contains('{') {
        return Some(ClaudeCredentials {
            access_token: trimmed.to_string(),
            refresh_token: String::new(),
            expires_at: 0,
            scopes: Vec::new(),
            subscription_type: None,
        });
    }

    None
}

/// macOS: read Claude Code's OAuth credentials from the login Keychain item
/// (`Claude Code-credentials`). Returns `None` on non-macOS platforms, when the
/// item is missing, or when the Keychain is locked/inaccessible (e.g. over SSH).
#[cfg(target_os = "macos")]
fn load_claude_code_keychain_credentials() -> Option<ClaudeCredentials> {
    let blob = read_claude_code_keychain_blob()?;
    match parse_claude_code_credentials_blob(&blob) {
        Ok(creds) => Some(creds),
        Err(err) => {
            crate::logging::warn(&format!(
                "Found Claude Code Keychain item but could not parse it: {err}"
            ));
            None
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn load_claude_code_keychain_credentials() -> Option<ClaudeCredentials> {
    None
}

/// Shell out to `security find-generic-password -w` to read the Claude Code
/// Keychain secret. Bounded by a short timeout so a locked Keychain prompt can
/// never hang startup/auth probes.
#[cfg(target_os = "macos")]
fn read_claude_code_keychain_blob() -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::Duration;

    let mut child = jcode_env::command("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            CLAUDE_CODE_KEYCHAIN_SERVICE,
            "-w",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let timeout = Duration::from_secs(5);
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let mut out = String::new();
                child.stdout.take()?.read_to_string(&mut out).ok()?;
                let trimmed = out.trim();
                if trimmed.is_empty() {
                    return None;
                }
                return Some(trimmed.to_string());
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    crate::logging::warn(
                        "Timed out reading Claude Code credentials from macOS Keychain (locked or prompting?)",
                    );
                    return None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

/// Whether Claude sign-in should default to the installed Claude Code CLI
/// (`claude auth login`) instead of Jcode's own OAuth browser flow.
///
/// On by default whenever the `claude` binary is installed, so Claude Code
/// accounts sign in the way Claude Code itself does. Opt out with
/// `JCODE_CLAUDE_LOGIN_METHOD=oauth`, or force it with `=cli`.
pub fn prefer_claude_code_cli_login() -> bool {
    match jcode_env::var("JCODE_CLAUDE_LOGIN_METHOD")
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Ok("oauth" | "jcode") => false,
        Ok("cli" | "claude-code" | "claude_code") => true,
        _ => crate::auth::command_exists("claude"),
    }
}

/// Whether Claude Code's native credentials (Keychain or env token) appear to
/// be present, regardless of trust. Used to surface an import candidate even
/// when the JSON credentials file does not exist (the common macOS case).
///
/// Detection is intentionally cheap and must not prompt: it checks for the
/// env var and for the Keychain item's existence (attributes only), never
/// reading the secret value. The secret is only read during an approved
/// import or at runtime load.
pub fn native_credentials_present() -> bool {
    if jcode_env::var(CLAUDE_CODE_OAUTH_TOKEN_ENV)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
    {
        return true;
    }
    if crate::storage::running_with_sandboxed_home() {
        return false;
    }
    claude_code_keychain_item_exists()
}

/// macOS: cheaply check whether the Claude Code Keychain item exists without
/// reading (and therefore without unlocking/prompting for) its secret value.
#[cfg(target_os = "macos")]
fn claude_code_keychain_item_exists() -> bool {
    use std::process::Stdio;
    jcode_env::command("/usr/bin/security")
        .args(["find-generic-password", "-s", CLAUDE_CODE_KEYCHAIN_SERVICE])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(not(target_os = "macos"))]
fn claude_code_keychain_item_exists() -> bool {
    false
}

/// Load Claude Code's native (Keychain or env) credentials, preferring the env
/// token (which Claude Code itself prioritizes), then the Keychain.
pub fn load_native_credentials() -> Result<ClaudeCredentials> {
    if let Some(creds) = load_claude_code_env_credentials() {
        return Ok(creds);
    }
    if let Some(creds) = load_claude_code_keychain_credentials() {
        return Ok(creds);
    }
    anyhow::bail!(
        "No Claude Code native credentials found ({CLAUDE_CODE_OAUTH_TOKEN_ENV} env or macOS Keychain)"
    )
}

/// Whether the user has approved importing Claude Code's native credentials.
pub fn native_source_allowed() -> bool {
    crate::config::Config::external_auth_source_allowed(CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID)
}

/// Whether unapproved Claude Code native credentials (macOS Keychain or
/// `CLAUDE_CODE_OAUTH_TOKEN`) are present and ready for import.
pub fn has_unconsented_native_auth() -> bool {
    native_credentials_present() && !native_source_allowed()
}

/// Human-facing name for the Claude Code native credential source, reflecting
/// where the credentials actually live on this platform.
pub fn native_source_display_name() -> &'static str {
    if jcode_env::var(CLAUDE_CODE_OAUTH_TOKEN_ENV)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
    {
        return "Claude Code (CLAUDE_CODE_OAUTH_TOKEN)";
    }
    if cfg!(target_os = "macos") {
        "Claude Code (macOS Keychain)"
    } else {
        "Claude Code (native credentials)"
    }
}

/// A display-only "path" hint for the native source, used by review UIs that
/// expect a location string. The Keychain/env credentials have no real file
/// path, so this returns a descriptive pseudo-location.
pub fn native_source_path_hint() -> PathBuf {
    if jcode_env::var(CLAUDE_CODE_OAUTH_TOKEN_ENV)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
    {
        return PathBuf::from(format!("env:{CLAUDE_CODE_OAUTH_TOKEN_ENV}"));
    }
    if cfg!(target_os = "macos") {
        PathBuf::from(format!("keychain:{CLAUDE_CODE_KEYCHAIN_SERVICE}"))
    } else {
        PathBuf::from("claude-code-native")
    }
}

/// Remember approval to import Claude Code's native credentials.
pub fn trust_native_source() -> Result<()> {
    crate::config::Config::allow_external_auth_source(CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID)?;
    crate::auth::AuthStatus::invalidate_cache();
    Ok(())
}

pub fn load_opencode_credentials() -> Result<ClaudeCredentials> {
    let path = crate::storage::validate_external_auth_file(&opencode_path()?)?;
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("Could not read OpenCode credentials from {:?}", path))?;

    let anthropic = serde_json::from_str::<OpenCodeAuth>(&content)
        .ok()
        .and_then(|auth| auth.anthropic)
        .map(|anthropic| ClaudeCredentials {
            access_token: anthropic.access,
            refresh_token: anthropic.refresh,
            expires_at: anthropic.expires,
            scopes: Vec::new(),
            subscription_type: Some("max".to_string()),
        })
        .context("No anthropic OAuth credentials in OpenCode auth file")?;

    let now_ms = chrono::Utc::now().timestamp_millis();
    if anthropic.expires_at <= now_ms {
        crate::logging::info("OpenCode Anthropic token expired; will attempt refresh.");
    }
    crate::logging::info("Using OpenCode Anthropic credentials");

    Ok(anthropic)
}
