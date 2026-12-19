// Purpose: Describe external token records and resolve the known credential stores under the user home.
// Invariants: Prefer the existing legacy OpenClaw store, then the main agent and sorted alternatives, with a stable fallback path for consent.
// Outbound module/file tree:
// crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/external/sources.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_external_selection_tests.rs
// ├── crates/jcode-base/src/auth/claude_intermediate_grant_tests.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_refresh_transaction_part_1_tests.rs
// ├── crates/jcode-base/src/auth/claude_shared_grant_tests/admission.rs
// ├── crates/jcode-base/src/auth/claude_standalone_usage_tests.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/copilot/credentials.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/external/formats.rs
// ├── crates/jcode-base/src/auth/external/profile_tests.rs
// ├── crates/jcode-base/src/auth/external/trust.rs
// └── crates/jcode-base/src/auth/external_tests.rs
use anyhow::Result;
use std::path::PathBuf;

pub const OPENCODE_AUTH_JSON_SOURCE_ID: &str = "opencode_auth_json";
pub const PI_AUTH_JSON_SOURCE_ID: &str = "pi_auth_json";
pub const OPENCLAW_AUTH_JSON_SOURCE_ID: &str = "openclaw_auth_json";
pub const HERMES_AUTH_JSON_SOURCE_ID: &str = "hermes_auth_json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalAuthSource {
    OpenCode,
    Pi,
    OpenClaw,
    Hermes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalOAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
}

impl ExternalAuthSource {
    pub fn source_id(self) -> &'static str {
        match self {
            Self::OpenCode => OPENCODE_AUTH_JSON_SOURCE_ID,
            Self::Pi => PI_AUTH_JSON_SOURCE_ID,
            Self::OpenClaw => OPENCLAW_AUTH_JSON_SOURCE_ID,
            Self::Hermes => HERMES_AUTH_JSON_SOURCE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::OpenCode => "OpenCode auth.json",
            Self::Pi => "pi auth.json",
            Self::OpenClaw => "OpenClaw auth.json",
            Self::Hermes => "Hermes auth.json",
        }
    }

    pub fn path(self) -> Result<PathBuf> {
        match self {
            Self::OpenCode => crate::storage::user_home_path(".local/share/opencode/auth.json"),
            Self::Pi => crate::storage::user_home_path(".pi/agent/auth.json"),
            Self::OpenClaw => openclaw_auth_path(),
            Self::Hermes => crate::storage::user_home_path(".hermes/auth.json"),
        }
    }
}

/// Resolve OpenClaw's credential file. OpenClaw has moved its auth store over
/// time, so probe the known locations and return the first that exists:
///
///   1. `~/.openclaw/agent/auth.json` - the original pi-fork layout.
///   2. `~/.openclaw/agents/<agentId>/agent/auth-profiles.json` - the current
///      per-agent profile store (`main` is checked first, then any agent).
///   3. `~/.openclaw/agents/<agentId>/agent/auth.json` - per-agent legacy file.
///   4. `~/.openclaw/credentials/oauth.json` - legacy import-only OAuth file.
///
/// Falls back to the pi-fork path when nothing exists (so consent bookkeeping
/// always has a stable path to record).
fn openclaw_auth_path() -> Result<PathBuf> {
    let legacy = crate::storage::user_home_path(".openclaw/agent/auth.json")?;
    if legacy.is_file() {
        return Ok(legacy);
    }

    let agents_root = crate::storage::user_home_path(".openclaw/agents")?;
    let agent_dirs = || -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        // Check the default agent first so multi-agent installs resolve
        // deterministically to the main store.
        dirs.push(agents_root.join("main"));
        if let Ok(entries) = std::fs::read_dir(&agents_root) {
            let mut rest: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "main"))
                .collect();
            rest.sort();
            dirs.extend(rest);
        }
        dirs
    };
    for dir in agent_dirs() {
        let profiles = dir.join("agent/auth-profiles.json");
        if profiles.is_file() {
            return Ok(profiles);
        }
        let auth = dir.join("agent/auth.json");
        if auth.is_file() {
            return Ok(auth);
        }
    }

    let credentials = crate::storage::user_home_path(".openclaw/credentials/oauth.json")?;
    if credentials.is_file() {
        return Ok(credentials);
    }

    Ok(legacy)
}
