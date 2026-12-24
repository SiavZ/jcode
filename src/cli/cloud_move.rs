// Purpose: Carry a live session to another machine and back, and hold the constants and helpers its steps share.
// Invariants: One machine owns a conversation at a time. The source is fenced before the destination is activated.
// Outbound module/file tree:
// src/cli/cloud_move.rs
// ├── crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_diagnostics.rs
// ├── src/cli/cloud_env.rs
// ├── src/cli/cloud_group.rs
// ├── src/cli/cloud_lineage.rs
// ├── src/cli/cloud_move/archive.rs
// ├── src/cli/cloud_move/checkout_restore.rs
// ├── src/cli/cloud_move/cli.rs
// ├── src/cli/cloud_move/credentials.rs
// ├── src/cli/cloud_move/departure.rs
// ├── src/cli/cloud_move/export.rs
// ├── src/cli/cloud_move/handoff.rs
// ├── src/cli/cloud_move/host_markers.rs
// ├── src/cli/cloud_move/location.rs
// ├── src/cli/cloud_move/machine_facts.rs
// ├── src/cli/cloud_move/manifest.rs
// ├── src/cli/cloud_move/receive.rs
// ├── src/cli/cloud_move/repo_restore.rs
// ├── src/cli/cloud_move/repo_snapshot.rs
// ├── src/cli/cloud_move/return_merge.rs
// ├── src/cli/cloud_move/return_session.rs
// ├── src/cli/cloud_move/return_state.rs
// ├── src/cli/cloud_move/session_install.rs
// ├── src/cli/cloud_move/timing.rs
// ├── src/cli/cloud_move/todo_state.rs
// ├── src/cli/cloud_move/transport.rs
// ├── src/cli/cloud_move_arrival.rs
// ├── src/cli/cloud_move_latency_tests.rs
// ├── src/cli/cloud_move_repo_tests.rs
// ├── src/cli/cloud_replace.rs
// └── src/cli/cloud_session_ops.rs
//! `jcode cloud move` / `jcode cloud return`: carry a live session to another
//! machine and back.
//!
//! # Model
//!
//! - **Conversation: one owner.** A transcript cannot be merged, so exactly one
//!   machine runs turns at a time. Ownership is a per-machine lease
//!   (`jcode_storage::session_lease`) with a shared, monotonic migration epoch.
//!   The old owner's in-memory agent refuses to start turns or persist once the
//!   lease says the session moved.
//! - **Code: git.** The move ships the exact local state (HEAD, branch,
//!   uncommitted and untracked work) as a git bundle plus a *snapshot commit*.
//!   The cloud continues from that snapshot at the same absolute path. Return
//!   brings the cloud snapshot back as refs and 3-way merges it into whatever
//!   the local checkout looks like now, so local edits made meanwhile survive.
//!   Conflicts are ordinary git conflicts.
//! - **Staged, local-coordinated handoff.** prepare → transfer → verify →
//!   commit. Fence the source before activation. A lost reply can mean the
//!   destination is already active, so only retry the same epoch.
//!
//! The remote half is the hidden `jcode cloud receive|activate|export`
//! commands, invoked over `ssh <host>` (or `--transport` for tests).
//! Jcode-owned OAuth accounts and the provider API keys saved in Jcode travel
//! separately over SSH, never in the repository/session tarball. Small ignored
//! `.env` files of the repository do travel in that tarball. Moving is consent to
//! copy all of these to the chosen host. Logins of other tools stay local unless
//! explicitly requested through the restricted cloud environment transfer.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::auth::transfer::{self, CloudCredentialTransfer, TransferProvider};
use crate::{session, storage};

mod archive;
use archive::{copy_if_exists, read_json, run_ok, tar_dir, untar};

#[path = "cloud_move_arrival.rs"]
mod arrival;
use arrival::*;

mod checkout_restore;
use checkout_restore::{restore_received_repo, restore_repo};

mod cli;
#[cfg(all(test, unix))]
use cli::prepare_host;
pub(crate) use cli::run_cli;

mod credentials;
use credentials::{
    CloudAuthBaseline, baseline_path, credential_fingerprint, export_router_credentials,
    import_return_credentials, run_router_credentials,
};

mod departure;
use departure::run_move;

mod export;
#[cfg(test)]
use export::export_return_archive;
use export::run_export;

mod handoff;
pub(crate) use handoff::{exec_handoff, stash_handoff, take_stashed_handoff};

mod host_markers;
use host_markers::{
    mark_memory_sent, memory_already_sent, now_secs, preflight_is_fresh, preflight_marker,
    record_preflight,
};

mod location;
use location::{away_host, run_where};

mod machine_facts;
use machine_facts::{configured_mcp_servers, local_host_label, toolchain_hints};

mod manifest;
use manifest::{CloudAccount, MoveManifest, MoveReport, RepoManifest};

mod receive;
#[cfg(test)]
use receive::receive_session;
use receive::{ReceiveReport, check_destination, run_activate, run_receive};

mod repo_restore;
use repo_restore::restore_repo_contents;

mod repo_snapshot;
#[cfg(test)]
use repo_snapshot::snapshot_repo;
use repo_snapshot::{
    common_remote_commit, create_repo_bundle, git, git_env, identity_env, prepare_repo_snapshot,
    snapshot_worktree_tree,
};

mod return_merge;
use return_merge::merge_back;

mod return_session;
use return_session::{MergeOutcome, run_return};

mod return_state;
use return_state::{complete_return, return_state_path, write_return_state};

mod session_install;
use session_install::{inbox_dir, install_session, resolve_session_id};

mod timing;
use timing::timed_move_stage;

mod todo_state;
use todo_state::{install_todo_state, stage_todo_state, todo_file};

mod transport;
pub(crate) use transport::Target;
use transport::retry_ssh;

#[path = "cloud_group.rs"]
mod group;
pub(crate) use group::run_migrate;

#[cfg(test)]
#[path = "cloud_move_repo_tests.rs"]
mod repo_tests;

#[path = "cloud_replace.rs"]
mod replace;

#[path = "cloud_session_ops.rs"]
mod ops;

#[path = "cloud_diagnostics.rs"]
mod diagnostics;

#[path = "cloud_env.rs"]
pub(super) mod environment;

#[cfg(all(test, unix))]
#[path = "cloud_move_latency_tests.rs"]
mod latency_tests;

#[path = "cloud_lineage.rs"]
mod lineage;
use lineage::{
    cloud_accounts, oauth_selection, record_transferred_accounts, run_credentials,
    session_credentials,
};

const FORMAT_VERSION: u32 = 1;
const ACTIVATION_PENDING: &str = "activation-pending";

/// Hidden remote subcommands a cloud host must support before anything is
/// uploaded. Probing all of them up front means an older host fails clearly at
/// preflight instead of after a partial credential transfer.
const REQUIRED_REMOTE_COMMANDS: [&str; 6] = [
    "receive",
    "credentials",
    "router-credentials",
    "cancel-return",
    "replace-receive",
    "group-protocol",
];
const SNAPSHOT_REF_PREFIX: &str = "refs/jcode-cloud";
/// Environment variables worth carrying. Everything else (DISPLAY, WAYLAND_*,
/// SSH_AUTH_SOCK, DBUS_*, XDG_RUNTIME_DIR, secrets) is machine-local.
const ENV_ALLOWLIST: &[&str] = &[
    "LANG",
    "LC_ALL",
    "TZ",
    "EDITOR",
    "VISUAL",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "RUST_BACKTRACE",
    "CARGO_TERM_COLOR",
    "NODE_ENV",
];

const GROUP_RETURN_NOTICE: &str =
    "Group return is unavailable. Members cannot be returned individually.";

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn step(phase: &str, detail: &str) {
    if jcode_env::var_os("JCODE_CLOUD_QUIET").is_none() {
        eprintln!("[cloud {phase}] {detail}");
    }
}
