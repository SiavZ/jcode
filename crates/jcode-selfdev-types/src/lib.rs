// Purpose: Describe source builds, activation, canary testing and reload recovery, and expose client mode and checkout helpers.
// Invariants: Build targets reject unknown names. Canary status accepts legacy capitalized names and older activation records can omit the shared server version.
// Outbound module/file tree:
// crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-selfdev-types/src/desktop.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/server/debug_testers.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/linux_prerelease.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/paths/tests.rs
// ├── crates/jcode-build-support/src/prune/tests.rs
// ├── crates/jcode-build-support/src/source_state.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/support.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/herdr.rs
// └── crates/jcode-tui/src/tui/herdr/tests.rs
#![deny(unsafe_code)]
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod desktop;
pub use desktop::desktop_repo_root;

/// Environment variable that marks a child process as running in self-dev client
/// mode. Defined here (a low-level crate) so cross-cutting consumers (telemetry,
/// process title, server tester spawning) can reference it without depending on
/// the `cli` subsystem.
pub const CLIENT_SELFDEV_ENV: &str = "JCODE_CLIENT_SELFDEV_MODE";

/// Returns true if the current process was launched in self-dev client mode
/// (i.e. `CLIENT_SELFDEV_ENV` is set). Defined in this low-level crate so any
/// consumer can check self-dev mode without depending on the `cli` subsystem.
pub fn client_selfdev_requested() -> bool {
    jcode_env::var(CLIENT_SELFDEV_ENV).is_ok()
}

/// Opens the tag that ends an interrupted-turn continuation. The text before it
/// is the same for every cut, so the tag tells one interrupted turn from another.
pub const INTERRUPTED_TURN_TAG: &str = " (Interrupted turn ";

/// Which interrupted turn a continuation belongs to. It stays the same when the
/// continuation is itself cut. `None` for text of a peer that sends no tag.
pub fn interrupted_turn_id(continuation: &str) -> Option<&str> {
    let (_, tag) = continuation.rsplit_once(INTERRUPTED_TURN_TAG)?;
    Some(tag.strip_suffix(')')?.split_once('.')?.0)
}

/// Whether two continuations can belong to the same interrupted turn.
pub fn same_interrupted_turn(one: &str, other: &str) -> bool {
    match (interrupted_turn_id(one), interrupted_turn_id(other)) {
        (Some(one), Some(other)) => one == other,
        _ => true,
    }
}

/// What a terminal puts in front of a continuation that failed, so the daemon
/// can tell a retry from a second copy of the same offer.
pub const EXECUTION_RETRY_PREFIX: &str = "<system-reminder>Retry the interrupted execution of the previous turn. Continue from the current conversation and completed tool results without repeating completed work.</system-reminder>\n\n";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadRecoveryDirective {
    pub reconnect_notice: Option<String>,
    pub continuation_message: String,
    /// The continuation already runs or ran. Nobody needs to start it: a
    /// client whose own prompt was cut may send it to learn how it ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accepted: bool,
    /// The daemon started the cut turn itself: it is no client's prompt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfDevBuildCommand {
    pub program: String,
    pub args: Vec<String>,
    pub display: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SelfDevBuildTarget {
    Auto,
    Tui,
    All,
}

impl SelfDevBuildTarget {
    pub fn parse(value: Option<&str>) -> Result<Self> {
        match value.unwrap_or("auto").trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "tui" | "jcode" => Ok(Self::Tui),
            "all" | "both" => Ok(Self::All),
            other => anyhow::bail!(
                "invalid selfdev build target `{}`; expected auto, tui, or all",
                other
            ),
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct BinaryVersionReport {
    pub version: Option<String>,
    pub git_hash: Option<String>,
}

/// Which binary to use.
#[derive(Debug, Clone)]
pub enum BinaryChoice {
    /// Use the stable version.
    Stable(String),
    /// Use the canary version for testing.
    Canary(String),
    /// Use current running binary because no versioned builds exist yet.
    Current,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceState {
    pub repo_scope: String,
    pub worktree_scope: String,
    pub short_hash: String,
    pub full_hash: String,
    pub dirty: bool,
    pub fingerprint: String,
    pub version_label: String,
    pub changed_paths: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublishedBuild {
    pub version: String,
    pub source_fingerprint: String,
    pub versioned_path: PathBuf,
    pub current_link: PathBuf,
    pub launcher_link: PathBuf,
    pub previous_current_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingActivation {
    pub session_id: String,
    pub new_version: String,
    pub previous_current_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_shared_server_version: Option<String>,
    pub source_fingerprint: Option<String>,
    pub requested_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DevBinarySourceMetadata {
    pub version_label: String,
    pub source_fingerprint: String,
    pub short_hash: String,
    pub full_hash: String,
    pub dirty: bool,
    pub changed_paths: usize,
}

impl From<&SourceState> for DevBinarySourceMetadata {
    fn from(source: &SourceState) -> Self {
        Self {
            version_label: source.version_label.clone(),
            source_fingerprint: source.fingerprint.clone(),
            short_hash: source.short_hash.clone(),
            full_hash: source.full_hash.clone(),
            dirty: source.dirty,
            changed_paths: source.changed_paths,
        }
    }
}

/// Status of a canary build being tested
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CanaryStatus {
    /// Build is currently being tested
    #[serde(alias = "Testing")]
    Testing,
    /// Build passed all tests and is ready for promotion
    #[serde(alias = "Passed")]
    Passed,
    /// Build failed testing
    #[serde(alias = "Failed")]
    Failed,
}

/// Information about a specific build version
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildInfo {
    /// Git commit hash (short)
    pub hash: String,
    /// Git commit hash (full)
    pub full_hash: String,
    /// Build timestamp
    pub built_at: DateTime<Utc>,
    /// Git commit message (first line)
    pub commit_message: Option<String>,
    /// Whether build is from dirty working tree
    pub dirty: bool,
    /// Stable fingerprint of the source state used to produce the build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_fingerprint: Option<String>,
    /// Immutable published version label, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_label: Option<String>,
}

/// Information about a crash during canary testing
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrashInfo {
    /// Build hash that crashed
    pub build_hash: String,
    /// Exit code
    pub exit_code: i32,
    /// Stderr output (truncated)
    pub stderr: String,
    /// Timestamp of crash
    pub crashed_at: DateTime<Utc>,
    /// Git diff that was being tested
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

/// Context saved before migrating to a canary build
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigrationContext {
    pub session_id: String,
    pub from_version: String,
    pub to_version: String,
    pub change_summary: Option<String>,
    pub diff: Option<String>,
    pub timestamp: DateTime<Utc>,
}
