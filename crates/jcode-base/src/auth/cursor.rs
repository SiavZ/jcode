// Purpose: Locate Cursor API keys and approved file or SQLite logins and read the selected local credentials.
// Invariants: Honor sandbox paths and consent and keep external database reads separate from saved API key writes.
// Outbound module/file tree:
// crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/cursor/direct.rs
// ├── crates/jcode-base/src/auth/cursor_tests.rs
// ├── crates/jcode-base/src/auth/status_cache/invalidation.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_env [runtime]
// ├── external: rusqlite [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-app-core/src/server/runtime_special_commands.rs
// ├── crates/jcode-base/src/auth/api_key_login.rs
// ├── crates/jcode-base/src/auth/credential_sources.rs
// ├── crates/jcode-base/src/auth/cursor/direct.rs
// ├── crates/jcode-base/src/auth/cursor_tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/detected_emails.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/external_auth/import.rs
// ├── crates/jcode-base/src/external_auth/rerun_safety_tests.rs
// ├── crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/usage/compatible_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/command.rs
// ├── crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// └── src/cli/provider_init/oauth_consent.rs
use anyhow::{Context, Result};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use std::path::PathBuf;

const CURSOR_API_BASE: &str = "https://api2.cursor.sh";
// Cursor's server rejects stale client versions for chat ("Update Required").
// This must track a real, currently-served Cursor IDE release (e.g. 3.8.x),
// not the Composer model number. Override at runtime with
// `JCODE_CURSOR_CLIENT_VERSION` if Cursor moves the floor again.
const CURSOR_DIRECT_CLIENT_VERSION_DEFAULT: &str = "3.8.24";
const CURSOR_OAUTH_CLIENT_ID: &str = "KbZUR41cY7W6zRSdpSUJ7I7mLYBKOCmB";
pub const CURSOR_AUTH_FILE_SOURCE_ID: &str = "cursor_auth_json";
pub const CURSOR_VSCDB_SOURCE_ID: &str = "cursor_vscdb";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalCursorAuthSource {
    CursorAuthFile,
    CursorVscdb,
}

impl ExternalCursorAuthSource {
    pub fn source_id(self) -> &'static str {
        match self {
            Self::CursorAuthFile => CURSOR_AUTH_FILE_SOURCE_ID,
            Self::CursorVscdb => CURSOR_VSCDB_SOURCE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::CursorAuthFile => "Cursor auth.json",
            Self::CursorVscdb => "Cursor IDE state.vscdb",
        }
    }

    pub fn path(self) -> Result<PathBuf> {
        match self {
            Self::CursorAuthFile => cursor_auth_file_path(),
            Self::CursorVscdb => find_cursor_vscdb(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorDirectTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub source: &'static str,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct CursorAuthFileData {
    access_token: Option<String>,
    refresh_token: Option<String>,
}

/// Check if Cursor API key is available (env var or saved file).
pub fn has_cursor_api_key() -> bool {
    load_api_key().is_ok()
}

/// Whether direct Cursor native auth is available without relying on cursor-agent runtime.
pub fn has_cursor_native_auth() -> bool {
    load_access_token_from_env_or_file().is_ok() || has_cursor_vscdb_token() || has_cursor_api_key()
}

/// Check whether a trusted Cursor auth.json contains a usable direct access token.
pub fn has_cursor_auth_file_token() -> bool {
    let Ok(file_path) = cursor_auth_file_path() else {
        return false;
    };
    if !file_path.exists()
        || !crate::config::Config::external_auth_source_allowed_for_path(
            CURSOR_AUTH_FILE_SOURCE_ID,
            &file_path,
        )
    {
        return false;
    }

    load_access_token_from_env_or_file()
        .map(|tokens| tokens.source == "cursor_auth_file")
        .unwrap_or(false)
}

pub fn preferred_external_auth_source() -> Option<ExternalCursorAuthSource> {
    if cursor_auth_file_path()
        .map(|path| path.exists())
        .unwrap_or(false)
    {
        return Some(ExternalCursorAuthSource::CursorAuthFile);
    }

    if cursor_vscdb_paths().into_iter().any(|path| path.exists()) {
        return Some(ExternalCursorAuthSource::CursorVscdb);
    }

    None
}

pub fn has_unconsented_external_auth() -> Option<ExternalCursorAuthSource> {
    let source = preferred_external_auth_source()?;
    let allowed = source
        .path()
        .ok()
        .map(|path| {
            crate::config::Config::external_auth_source_allowed_for_path(source.source_id(), &path)
        })
        .unwrap_or(false);
    if allowed { None } else { Some(source) }
}

pub fn trust_external_auth_source(source: ExternalCursorAuthSource) -> Result<()> {
    crate::config::Config::allow_external_auth_source_for_path(
        source.source_id(),
        &source.path()?,
    )?;
    super::AuthStatus::invalidate_cache();
    Ok(())
}

/// Resolve the advertised client version for native Cursor API requests.
pub fn cursor_direct_client_version() -> String {
    jcode_env::var("JCODE_CURSOR_CLIENT_VERSION")
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty())
        .unwrap_or_else(|| CURSOR_DIRECT_CLIENT_VERSION_DEFAULT.to_string())
}

/// Check if Cursor IDE's local vscdb has an access token.
pub fn has_cursor_vscdb_token() -> bool {
    find_cursor_vscdb()
        .ok()
        .map(|path| {
            crate::config::Config::external_auth_source_allowed_for_path(
                CURSOR_VSCDB_SOURCE_ID,
                &path,
            )
        })
        .unwrap_or(false)
        && read_vscdb_token().is_ok()
}

/// Read access token from Cursor IDE's SQLite storage (state.vscdb).
/// Uses the `sqlite3` CLI to avoid adding a native dependency.
pub fn read_vscdb_token() -> Result<String> {
    let db_path = find_cursor_vscdb()?;
    read_vscdb_key(&db_path, "cursorAuth/accessToken")
}

/// Read refresh token from Cursor IDE's SQLite storage (state.vscdb).
pub fn read_vscdb_refresh_token() -> Result<String> {
    let db_path = find_cursor_vscdb()?;
    read_vscdb_key(&db_path, "cursorAuth/refreshToken")
}

/// Read the machine ID from Cursor's vscdb (needed for API checksum header).
pub fn read_vscdb_machine_id() -> Result<String> {
    let db_path = find_cursor_vscdb()?;
    read_vscdb_key(&db_path, "storage.serviceMachineId")
}

/// The email Cursor IDE is signed in with, read from its local state. Only
/// the address is read, never a token.
pub fn vscdb_cached_email() -> Option<String> {
    let path = cursor_vscdb_paths()
        .into_iter()
        .find(|path| path.exists())?;
    read_vscdb_key(&path, "cursorAuth/cachedEmail").ok()
}

/// Find the Cursor vscdb file on this platform.
fn find_cursor_vscdb() -> Result<PathBuf> {
    let candidates = cursor_vscdb_paths();
    for path in &candidates {
        if path.exists() {
            return crate::storage::validate_external_auth_file(path);
        }
    }
    anyhow::bail!("Cursor state.vscdb not found (is Cursor IDE installed?)")
}

/// Platform-specific candidate paths for Cursor's state.vscdb.
fn cursor_vscdb_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "linux")]
    let relatives = [
        ".config/Cursor/User/globalStorage/state.vscdb",
        ".config/cursor/User/globalStorage/state.vscdb",
    ];
    #[cfg(target_os = "macos")]
    let relatives = [
        "Library/Application Support/Cursor/User/globalStorage/state.vscdb",
        "Library/Application Support/cursor/User/globalStorage/state.vscdb",
    ];
    #[cfg(target_os = "windows")]
    let relatives = [
        "AppData/Roaming/Cursor/User/globalStorage/state.vscdb",
        "AppData/Roaming/cursor/User/globalStorage/state.vscdb",
    ];
    // Other Unix platforms (e.g. FreeBSD) follow the XDG-style layout like Linux.
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    let relatives = [
        ".config/Cursor/User/globalStorage/state.vscdb",
        ".config/cursor/User/globalStorage/state.vscdb",
    ];

    relatives
        .into_iter()
        .filter_map(|relative| crate::storage::user_home_path(relative).ok())
        .collect()
}

/// Read a key from Cursor's SQLite state directly. Authentication must not
/// depend on an external `sqlite3` executable being installed.
fn read_vscdb_key(db_path: &PathBuf, key: &str) -> Result<String> {
    let connection = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX
            | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("Failed to open Cursor state at {}", db_path.display()))?;
    let value: String = connection
        .query_row("SELECT value FROM ItemTable WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()
        .with_context(|| format!("Failed to query Cursor state at {}", db_path.display()))?
        .unwrap_or_default();
    let value = value.trim().to_string();
    if value.is_empty() {
        anyhow::bail!("Key '{}' not found or empty in {}", key, db_path.display());
    }
    Ok(value)
}

/// Load Cursor API key. Checks in order:
/// 1. `CURSOR_API_KEY` env var
/// 2. Saved key in `~/.config/jcode/cursor.env`
pub fn load_api_key() -> Result<String> {
    if let Ok(key) = jcode_env::var("CURSOR_API_KEY") {
        let trimmed = jcode_provider_env::sanitize_secret_value(&key);
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    let file_path = config_file_path()?;
    if file_path.exists() {
        crate::storage::harden_secret_file_permissions(&file_path);
        let content = std::fs::read_to_string(&file_path)
            .with_context(|| format!("Failed to read {}", file_path.display()))?;
        for line in content.lines() {
            let line = line.trim();
            if let Some(key) = line.strip_prefix("CURSOR_API_KEY=") {
                let key = jcode_provider_env::sanitize_secret_value(key);
                if !key.is_empty() {
                    return Ok(key.to_string());
                }
            }
        }
    }

    anyhow::bail!(
        "Cursor API key not found. Set CURSOR_API_KEY env var, \
         or run `/login cursor` to configure."
    )
}

/// Save a Cursor API key to `~/.config/jcode/cursor.env`.
pub fn save_api_key(key: &str) -> Result<()> {
    let file_path = config_file_path()?;
    crate::storage::upsert_env_file_value(&file_path, "CURSOR_API_KEY", Some(key))?;
    // File only (#1386): `load_api_key` falls back to this file, and a process
    // env copy would shadow later edits and leak into child processes.
    Ok(())
}

/// Remove the saved Cursor API key from `~/.config/jcode/cursor.env` and the
/// current process environment.
pub fn clear_api_key() -> Result<()> {
    let file_path = config_file_path()?;
    crate::storage::upsert_env_file_value(&file_path, "CURSOR_API_KEY", None)?;

    crate::env::remove_var("CURSOR_API_KEY");
    Ok(())
}

fn config_file_path() -> Result<PathBuf> {
    let config_dir = crate::storage::app_config_dir()?;
    Ok(config_dir.join("cursor.env"))
}

/// Resolve Cursor CLI/device-login auth file path.
pub fn cursor_auth_file_path() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        // Keep private SDK/test instances private on Windows too. Without this
        // branch, APPDATA points at the real user profile even when JCODE_HOME
        // is set, unlike every other external credential lookup.
        if jcode_env::var_os("JCODE_HOME").is_some() {
            return crate::storage::user_home_path("AppData/Roaming/Cursor/auth.json")
                .context("No home directory found for Cursor auth.json");
        }
        let appdata = jcode_env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| crate::storage::user_home_path("AppData/Roaming").ok())
            .ok_or_else(|| anyhow::anyhow!("No APPDATA directory found"))?;
        return Ok(appdata.join("Cursor").join("auth.json"));
    }

    #[cfg(target_os = "macos")]
    {
        crate::storage::user_home_path(".cursor/auth.json")
            .context("No home directory found for Cursor auth.json")
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        // Honor JCODE_HOME isolation (used by the onboarding sandbox and tests)
        // the same way every other external-CLI auth detector does. Without this,
        // Cursor would leak the real `~/.config/cursor/auth.json` into a sandbox
        // while Codex/Claude/Gemini/Copilot correctly look under
        // `$JCODE_HOME/external/...`, so a fresh-install sandbox would show only
        // Cursor as importable.
        if jcode_env::var_os("JCODE_HOME").is_some() {
            return crate::storage::user_home_path(".config/cursor/auth.json")
                .context("No home directory found for Cursor auth.json");
        }

        let config_dir =
            jcode_env::config_dir().ok_or_else(|| anyhow::anyhow!("No config directory found"))?;
        Ok(config_dir.join("cursor").join("auth.json"))
    }
}

/// Load direct Cursor tokens from env or Cursor's auth.json.
pub fn load_access_token_from_env_or_file() -> Result<CursorDirectTokens> {
    if let Ok(access_token) = jcode_env::var("CURSOR_ACCESS_TOKEN") {
        let access_token = access_token.trim().to_string();
        if !access_token.is_empty() {
            let refresh_token = jcode_env::var("CURSOR_REFRESH_TOKEN")
                .ok()
                .map(|raw| raw.trim().to_string())
                .filter(|raw| !raw.is_empty());
            return Ok(CursorDirectTokens {
                access_token,
                refresh_token,
                source: "env",
            });
        }
    }

    let file_path = cursor_auth_file_path()?;
    if file_path.exists()
        && crate::config::Config::external_auth_source_allowed_for_path(
            CURSOR_AUTH_FILE_SOURCE_ID,
            &file_path,
        )
    {
        let safe_path = crate::storage::validate_external_auth_file(&file_path)?;
        let raw = std::fs::read_to_string(&safe_path)
            .with_context(|| format!("Failed to read {}", file_path.display()))?;
        let parsed: CursorAuthFileData = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse {}", file_path.display()))?;
        if let Some(access_token) = parsed
            .access_token
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty())
        {
            return Ok(CursorDirectTokens {
                access_token,
                refresh_token: parsed
                    .refresh_token
                    .map(|token| token.trim().to_string())
                    .filter(|token| !token.is_empty()),
                source: "cursor_auth_file",
            });
        }
    }

    anyhow::bail!(
        "Cursor direct access token not found. Set CURSOR_ACCESS_TOKEN, log in with Cursor, or configure CURSOR_API_KEY."
    )
}

mod direct;
pub use direct::*;

#[cfg(test)]
#[path = "cursor_tests.rs"]
mod tests;
