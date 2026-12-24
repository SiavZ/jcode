// Purpose: Define the JSON records that describe a moved session, its repository and its accounts.
// Invariants: Field names and defaults are the wire contract between jcode versions.
// Outbound module/file tree:
// src/cli/cloud_move/manifest.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// └── external: serde [runtime]
use serde::{Deserialize, Serialize};

use crate::auth::transfer::TransferProvider;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MoveManifest {
    pub format_version: u32,
    pub session_id: String,
    pub epoch: u64,
    pub source_host: String,
    pub target_host: String,
    pub created_at: String,
    pub repo: Option<RepoManifest>,
    pub env: Vec<(String, String)>,
    pub toolchain_hints: Vec<String>,
    pub not_transferred: Vec<String>,
    pub mcp_servers: Vec<String>,
    /// Account identity only. Tokens never enter this manifest or its tarball.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_account: Option<CloudAccount>,
    /// All transferred identities, without credential values.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auth_accounts: Vec<CloudAccount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct CloudAccount {
    pub(super) provider: TransferProvider,
    pub(super) label: String,
}

impl CloudAccount {
    pub(super) fn route(&self) -> String {
        let method = match self.provider {
            TransferProvider::OpenAi => "openai-oauth",
            TransferProvider::Claude => "claude-oauth",
        };
        format!("{method}@{}", self.label)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RepoManifest {
    /// Absolute repo root. Restored at the same path so every path in the
    /// transcript stays valid.
    pub root: String,
    /// Session working directory (may be a subdirectory of `root`).
    pub working_dir: String,
    pub branch: Option<String>,
    pub head: String,
    /// Commit capturing HEAD + staged + unstaged + untracked (non-ignored) files.
    pub snapshot: String,
    pub dirty: bool,
    pub origin_url: Option<String>,
    pub git_user_name: Option<String>,
    pub git_user_email: Option<String>,
    pub ignored_files: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct MoveReport {
    pub session_id: String,
    /// Empty for legacy single-session transfers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_session_ids: Vec<String>,
    pub host: String,
    pub epoch: u64,
    pub repo_root: Option<String>,
    pub snapshot: Option<String>,
    pub dry_run: bool,
    pub attach_command: String,
    pub return_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_unavailable: Option<String>,
}
