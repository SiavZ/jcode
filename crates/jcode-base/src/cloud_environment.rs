// Purpose: Validate metadata requests and maintain workspace requirements, environment values and migration guidance.
// Invariants: Limit resource paths, names and payloads before transfer. Serialize updates under private locks and reject expired or returned leases.
// Outbound module/file tree:
// crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-base/src/cloud_environment/private_files.rs
// ├── crates/jcode-base/src/cloud_environment/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: sha2 [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bash_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_session_tests.rs
// ├── crates/jcode-base/src/cloud_environment/tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment/tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_completion.rs
// └── src/cli/cloud_env.rs
//! Explicit, metadata-only environment requirements and opaque resource transfer.
//!
//! Request/response types intentionally cannot contain secret bytes. Only the private
//! SSH payload carries values. Project paths are relative and credentials are fixed.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub fn local_access_seconds() -> i64 {
    i64::from(crate::config::config().cloud.local_access_seconds)
}

mod private_files;
pub use private_files::{MAX_PAYLOAD_BYTES, checked_path, publish_private, read_private};
use private_files::{lock_private, replace_private};

pub const MAX_REQUEST_BYTES: usize = 8192;
const MAX_REQUIREMENTS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Resource {
    ProjectFile { path: String },
    EnvVar { name: String },
    Credential { name: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    Sync,
    Fetch {
        resource: Resource,
        #[serde(default)]
        reason: Option<String>,
    },
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub requirements: Vec<Resource>,
}

/// Deliberately omits names, paths, values and error strings supplied by callers.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub ok: bool,
    pub code: String,
    pub applied: usize,
    pub skipped: usize,
}

impl Status {
    pub fn new(code: &str, applied: usize, skipped: usize) -> Self {
        Self {
            ok: true,
            code: code.to_owned(),
            applied,
            skipped,
        }
    }
    pub fn rejected() -> Self {
        Self {
            ok: false,
            code: "unavailable".into(),
            applied: 0,
            skipped: 0,
        }
    }
}

pub fn validate_resource(resource: &Resource) -> Result<()> {
    match resource {
        Resource::ProjectFile { path } => {
            ensure!(
                !path.is_empty()
                    && path.len() <= 1024
                    && !path.contains('\\')
                    && !path.contains('\0'),
                "invalid project path"
            );
            ensure!(
                Path::new(path)
                    .components()
                    .all(|p| matches!(p, Component::Normal(_))),
                "invalid project path"
            );
            // Never let the callback mutate control metadata, Git hooks, or private state.
            ensure!(
                !Path::new(path)
                    .components()
                    .any(|p| matches!(p, Component::Normal(s) if s == ".git" || s == ".jcode" || s == ".ssh")),
                "reserved path"
            );
        }
        Resource::EnvVar { name } => {
            ensure!(
                !name.is_empty()
                    && name.len() <= 128
                    && name.bytes().enumerate().all(|(i, b)| b == b'_'
                        || b.is_ascii_alphabetic()
                        || (i > 0 && b.is_ascii_digit())),
                "invalid variable"
            );
            // Shell/runtime injection knobs are not environment dependencies.
            ensure!(
                !name.starts_with("JCODE_")
                    && !name.starts_with("SSH_")
                    && !name.starts_with("LD_")
                    && !name.starts_with("DYLD_")
                    && !matches!(
                        name.as_str(),
                        "PATH"
                            | "HOME"
                            | "SHELL"
                            | "ENV"
                            | "BASH_ENV"
                            | "SHELLOPTS"
                            | "BASHOPTS"
                            | "CDPATH"
                            | "GLOBIGNORE"
                            | "IFS"
                    ),
                "reserved variable"
            );
        }
        Resource::Credential { name } => {
            credential_paths(name)?;
        }
    }
    Ok(())
}

/// Opaque wire encoding, used only inside the private SSH payload.
pub fn encode_bytes(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn decode_bytes(data: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    ensure!(
        data.len() <= MAX_PAYLOAD_BYTES,
        "encoded resource too large"
    );
    Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
}

pub fn validate_project_bytes(bytes: &[u8]) -> Result<()> {
    // A project-relative name must not provide a back door for SSH key export.
    for kind in ["OPENSSH ", "RSA ", "EC ", "DSA ", "", "ENCRYPTED "] {
        let marker = format!("-----BEGIN {kind}PRIVATE KEY-----");
        let marker = marker.as_bytes();
        ensure!(
            !bytes.windows(marker.len()).any(|w| w == marker),
            "private key denied"
        );
    }
    Ok(())
}

pub fn credential_paths(name: &str) -> Result<&'static [&'static str]> {
    match name {
        "github" => Ok(&[".config/gh/hosts.yml"]),
        "aws" => Ok(&[".aws/credentials", ".aws/config"]),
        "npm" => Ok(&[".npmrc"]),
        _ => bail!("credential not allowed"),
    }
}

pub fn parse_request(bytes: &[u8]) -> Result<Request> {
    ensure!(bytes.len() <= MAX_REQUEST_BYTES, "request too large");
    // Serde internally-tagged unit variants otherwise silently ignore extra
    // keys, even with deny_unknown_fields. Reject them before deserializing.
    let value: serde_json::Value = serde_json::from_slice(bytes)?;
    let object = value.as_object().context("request must be an object")?;
    let action = object
        .get("action")
        .and_then(|v| v.as_str())
        .context("missing action")?;
    let allowed: &[&str] = match action {
        "status" | "sync" => &["action"],
        "fetch" => &["action", "resource", "reason"],
        _ => bail!("unknown action"),
    };
    ensure!(
        object.keys().all(|key| allowed.contains(&key.as_str())),
        "unknown request field"
    );
    let request: Request = serde_json::from_value(value)?;
    if let Request::Fetch { resource, reason } = &request {
        validate_resource(resource)?;
        ensure!(
            reason.as_ref().is_none_or(|s| s.len() <= 1024),
            "reason too long"
        );
    }
    Ok(request)
}

fn manifest_path() -> &'static Path {
    Path::new(".jcode/cloud-environment.json")
}

pub fn load_manifest(root: &Path) -> Result<Manifest> {
    if !checked_path(root, manifest_path())?.exists() {
        return Ok(Manifest::default());
    }
    let manifest: Manifest = serde_json::from_slice(&read_private(root, manifest_path())?)?;
    ensure!(
        manifest.requirements.len() <= MAX_REQUIREMENTS,
        "too many requirements"
    );
    for resource in &manifest.requirements {
        validate_resource(resource)?;
    }
    Ok(manifest)
}

pub fn save_requirement(root: &Path, resource: &Resource) -> Result<()> {
    validate_resource(resource)?;
    let _lock = lock_private(root, Path::new(".jcode/cloud-environment.lock"))?;
    let mut manifest = load_manifest(root)?;
    if manifest.requirements.contains(resource) {
        return Ok(());
    }
    ensure!(
        manifest.requirements.len() < MAX_REQUIREMENTS,
        "too many requirements"
    );
    manifest.requirements.push(resource.clone());
    replace_private(
        root,
        manifest_path(),
        &serde_json::to_vec_pretty(&manifest)?,
    )
}

fn environment_relative(root: &Path) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let canonical = root.canonicalize()?;
    // Shell tools execute in nested working directories. Key all of them to
    // the nearest repository root (including Git worktrees with a .git file).
    let root = canonical
        .ancestors()
        .find(|path| path.join(".git").exists())
        .unwrap_or(&canonical);
    Ok(PathBuf::from("cloud-environment").join(format!(
        "{:x}.json",
        Sha256::digest(root.as_os_str().as_encoded_bytes())
    )))
}

/// Serialize hydration for a shared checkout, without granting any transfer
/// authority. Keep this guard across validation and publication. Lock acquisition
/// is bounded to five seconds; dropping it (including process exit) releases it.
/// This is separate from the map locks acquired during publication.
pub fn lock_workspace_hydration(root: &Path) -> Result<std::fs::File> {
    let home = crate::storage::jcode_dir()?;
    let relative = environment_relative(root)?.with_extension("hydrate.lock");
    lock_private(&home, &relative)
}

pub fn load_environment(root: &Path) -> Result<BTreeMap<String, String>> {
    let home = crate::storage::jcode_dir()?;
    let relative = environment_relative(root)?;
    if !checked_path(&home, &relative)?.exists() {
        return Ok(BTreeMap::new());
    }
    let vars: BTreeMap<String, String> = serde_json::from_slice(&read_private(&home, &relative)?)?;
    for (name, value) in &vars {
        validate_resource(&Resource::EnvVar { name: name.clone() })?;
        validate_environment_value(value)?;
    }
    Ok(vars)
}

pub fn validate_environment_value(value: &str) -> Result<()> {
    ensure!(
        !value.contains('\0') && value.len() <= MAX_PAYLOAD_BYTES / 2,
        "invalid environment value"
    );
    validate_project_bytes(value.as_bytes())
}

pub fn save_environment(root: &Path, name: &str, value: &str) -> Result<bool> {
    validate_resource(&Resource::EnvVar {
        name: name.to_owned(),
    })?;
    validate_environment_value(value)?;
    let home = crate::storage::jcode_dir()?;
    let relative = environment_relative(root)?;
    let _lock = lock_private(&home, &relative.with_extension("lock"))?;
    let mut vars = load_environment(root)?;
    if vars.contains_key(name) {
        return Ok(false);
    }
    vars.insert(name.to_owned(), value.to_owned());
    let bytes = serde_json::to_vec(&vars)?;
    ensure!(bytes.len() <= MAX_PAYLOAD_BYTES, "environment too large");
    replace_private(
        &crate::storage::jcode_dir()?,
        &environment_relative(root)?,
        &bytes,
    )?;
    Ok(true)
}

pub fn validate_lease(
    lease: &crate::storage::SessionLease,
    session: &str,
    host: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<PathBuf> {
    validate_lease_with_timeout(lease, session, host, now, local_access_seconds())
}

fn validate_lease_with_timeout(
    lease: &crate::storage::SessionLease,
    session: &str,
    host: &str,
    now: chrono::DateTime<chrono::Utc>,
    timeout: i64,
) -> Result<PathBuf> {
    ensure!(
        lease.session_id == session
            && lease.epoch > 0
            && lease.away_host.as_deref() == Some(host)
            && !host.is_empty(),
        "invalid lease"
    );
    let updated = chrono::DateTime::parse_from_rfc3339(&lease.updated_at)?;
    let age = now.signed_duration_since(updated);
    ensure!(
        age >= chrono::Duration::zero() && age < chrono::Duration::seconds(timeout),
        "expired lease"
    );
    let root = PathBuf::from(lease.repo_root.as_ref().context("missing root")?);
    ensure!(
        root.is_absolute() && root.is_dir() && root.canonicalize()? == root,
        "invalid root"
    );
    Ok(root)
}

fn parity_guidance() -> &'static str {
    "Check the actual tools, runtimes, files, credentials and environment before work: this is not an identical machine. Record runtime and package dependencies in project setup documentation, and record only typed resource requirements in .jcode/cloud-environment.json. Never print, quote, summarize, or put secret values in messages or command arguments. Allowed transfers are explicit relative project files, named environment variables and fixed credentials (github, aws, npm), never SSH private keys, keychains or arbitrary home paths. The cloud_environment tool and a local callback are conditional capabilities, not guaranteed. When a callback is available, first call status and then sync saved requirements. Fetch only specific missing resources. If executing locally, run jcode cloud env push --host <cloud-host> --request '<request JSON>' yourself using local tools, with metadata-only request JSON; ask the user only when local execution is unavailable. If executing remotely without a callback, ask for that command to run on the local source machine."
}

pub fn migration_guidance(session_id: &str) -> String {
    format!(
        "You are continuing session {session_id} after a machine handoff. {} Local callback access expires after the configured cloud.local_access_seconds timeout (24 hours by default) and may already be unavailable.",
        parity_guidance()
    )
}

/// Group transfers share a canonical checkout and private environment map.
/// Guidance is not authorization: only the coordinator's explicitly scoped
/// temporary lease/callback may request local resources.
pub fn group_migration_guidance(session_id: &str, coordinator_session_id: &str) -> String {
    if session_id == coordinator_session_id {
        format!(
            "You are coordinator {session_id} continuing after a group machine handoff. Root and members share one repository and its hydrated environment. Coordinate runtime/package setup once for the workspace, checking actual state first; do not claim setup succeeded until verified. Only you own the temporary local bridge, if granted. Check callback status and sync saved requirements once for the group when needed, not once per member. Deduplicate members' metadata-only missing-resource requests and fetch only resources still missing. Relay nonsecret completion or failure to members. Callback access remains scoped to your session, destination, epoch and configured local-access timeout; group membership grants no additional authorization. If unavailable, arrange an explicit local push, never delegate unrestricted callback access to members. Never print or relay secret values. Record runtime/package dependencies in setup documentation and only typed resource identifiers in .jcode/cloud-environment.json. Allowed resources are explicit relative project files, named environment variables and fixed github/aws/npm credentials, never SSH private keys, keychains or arbitrary home paths."
        )
    } else {
        format!(
            "You are member {session_id} continuing after a group machine handoff. Coordinator {coordinator_session_id} owns workspace environment setup and any temporary local bridge. You share the same repository and hydrated private environment as the coordinator and other members. Check actual prerequisites for your task, but do not independently repeat workspace setup, sync saved requirements, invoke the local callback, or request a separate local push. Send specific missing-resource identifiers and a nonsecret reason to the coordinator, then wait for confirmation and recheck availability. Group membership does not grant callback authorization. Newly hydrated environment variables apply to subsequent tool processes, not already-running processes. Never put secret values in messages, command arguments, logs or setup documentation. Do not assume this machine is identical or that setup has completed."
        )
    }
}

pub fn replacement_guidance(host: Option<&str>) -> String {
    let target = host.filter(|s| !s.is_empty()).unwrap_or("<cloud-host>");
    format!(
        "You are still the LOCAL agent after a repository-only replacement, not a moved session or a remote agent. {} Use the actual target {target} in the local push command. Run the local push yourself when resources are missing; do not require the user to do work that your local tools can perform. Replacement does not establish a callback or change where you execute.",
        parity_guidance()
    )
}

#[cfg(test)]
mod tests;
