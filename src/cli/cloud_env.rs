// Purpose: Send, receive and check the private environment a project needs in the cloud.
// Invariants: Values never appear in output. A payload is validated in full before anything is written.
// Outbound module/file tree:
// src/cli/cloud_env.rs
// ├── crates/jcode-base/src/cloud_environment.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/args.rs
// ├── src/cli/cloud_env/private_transport.rs
// ├── src/cli/cloud_env/tests.rs
// └── src/cli/cloud_move.rs
//! Private environment transfer. This module is a child of cloud_move so the
//! existing authenticated SSH target implementation remains the single transport.
use super::*;
use crate::cloud_environment::{self as env, Request, Resource, Status};
use serde::{Deserialize, Serialize};
use std::io::Read;
#[path = "cloud_env/private_transport.rs"]
mod private_transport;
#[cfg(test)]
#[path = "cloud_env/tests.rs"]
mod tests;

use private_transport::exchange_bounded;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    version: u32,
    source: Source,
    root: String,
    requirements: Vec<Resource>,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Source {
    LocalPush {},
    Handoff { session: String, epoch: u64 },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    resource: Resource,
    /// Credential slot only. Never a caller-selected home path.
    slot: usize,
    data: String,
}

fn repository_root(path: &Path) -> Result<PathBuf> {
    let root = path.canonicalize()?;
    anyhow::ensure!(
        root.is_dir() && root.parent().is_some(),
        "invalid repository"
    );
    if let Some(home) = jcode_env::home_dir() {
        anyhow::ensure!(root != home, "home is not a project");
    }
    anyhow::ensure!(
        root != storage::jcode_dir()?,
        "private state is not a project"
    );
    // No shell, hooks, or user-controlled commands are executed to resolve paths.
    anyhow::ensure!(root.join(".git").try_exists()?, "repository root required");
    env::checked_path(&root, Path::new(".jcode/cloud-environment.json"))?;
    Ok(root)
}

fn current_root() -> Result<PathBuf> {
    let mut current = std::env::current_dir()?.canonicalize()?;
    loop {
        if current.join(".git").try_exists()? {
            return repository_root(&current);
        }
        anyhow::ensure!(current.pop(), "repository root required");
    }
}

fn append_entry(
    entries: &mut Vec<Entry>,
    resource: &Resource,
    slot: usize,
    bytes: &[u8],
) -> Result<()> {
    let data = env::encode_bytes(bytes);
    let previous: usize = entries.iter().map(|entry| entry.data.len()).sum();
    anyhow::ensure!(
        previous.saturating_add(data.len()) <= env::MAX_PAYLOAD_BYTES,
        "payload too large"
    );
    entries.push(Entry {
        resource: resource.clone(),
        slot,
        data,
    });
    Ok(())
}

fn collect(root: &Path, request: &Request, source: Source) -> Result<Payload> {
    let requirements = match request {
        Request::Status => Vec::new(),
        Request::Sync => env::load_manifest(root)?.requirements,
        Request::Fetch { resource, .. } => vec![resource.clone()],
    };
    let mut entries = Vec::new();
    for resource in &requirements {
        env::validate_resource(resource)?;
        let values = match resource {
            Resource::ProjectFile { path } => {
                let bytes = env::read_private(root, Path::new(path))?;
                env::validate_project_bytes(&bytes)?;
                vec![bytes]
            }
            Resource::EnvVar { name } => {
                let value = match jcode_env::var(name) {
                    Ok(value) => value,
                    Err(std::env::VarError::NotPresent) => env::load_environment(root)?
                        .get(name)
                        .cloned()
                        .context("variable unavailable")?,
                    Err(std::env::VarError::NotUnicode(_)) => bail!("variable encoding invalid"),
                };
                env::validate_environment_value(&value)?;
                vec![value.into_bytes()]
            }
            Resource::Credential { name } => {
                let home = jcode_env::home_dir().context("home unavailable")?;
                let mut found = Vec::new();
                for (slot, path) in env::credential_paths(name)?.iter().enumerate() {
                    let full = env::checked_path(&home, Path::new(path))?;
                    if full
                        .try_exists()
                        .context("cannot inspect credential availability")?
                    {
                        let data = env::read_private(&home, Path::new(path))?;
                        append_entry(&mut entries, resource, slot, &data)?;
                        found.push(());
                    }
                }
                anyhow::ensure!(!found.is_empty(), "credential unavailable");
                continue;
            }
        };
        for (slot, bytes) in values.into_iter().enumerate() {
            append_entry(&mut entries, resource, slot, &bytes)?;
        }
    }
    let payload = Payload {
        version: 1,
        source,
        root: root.to_str().context("root encoding")?.into(),
        requirements,
        entries,
    };
    anyhow::ensure!(
        serde_json::to_vec(&payload)?.len() <= env::MAX_PAYLOAD_BYTES,
        "payload too large"
    );
    Ok(payload)
}

fn transmit(target: &Target, host: &str, payload: &Payload) -> Result<Status> {
    let bytes = serde_json::to_vec(payload)?;
    anyhow::ensure!(bytes.len() <= env::MAX_PAYLOAD_BYTES, "payload too large");
    let command = target.remote_command(host, &["cloud", "env", "receive"])?;
    let response = exchange_bounded(command, bytes, std::time::Duration::from_secs(30))?;
    let status: Status = serde_json::from_slice(&response)?;
    anyhow::ensure!(
        matches!(status.code.as_str(), "received" | "unavailable"),
        "invalid status"
    );
    anyhow::ensure!(
        status.applied <= 256 && status.skipped <= 256,
        "invalid status"
    );
    Ok(status)
}

fn send(root: &Path, target: &Target, request: &Request, source: Source) -> Result<Status> {
    if matches!(request, Request::Status) {
        return Ok(Status::new(
            "available",
            0,
            env::load_manifest(root)?.requirements.len(),
        ));
    }
    let host = target.resolve_host()?;
    let payload = collect(root, request, source)?;
    // Metadata only. Reasons are intentionally not persisted because callers may
    // accidentally put secret values in free text.
    for resource in &payload.requirements {
        env::save_requirement(root, resource)?;
    }
    transmit(target, &host, &payload)
}

fn callback_target(host: String) -> Result<Target> {
    let remote_binary = match jcode_env::var("JCODE_SSH_BINARY") {
        Ok(binary) => Some(binary).filter(|binary| !binary.trim().is_empty()),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => bail!("remote binary encoding invalid"),
    };
    Ok(Target {
        host: Some(host),
        remote_binary,
        transport: None,
    })
}

fn fulfill(session: &str, request: Request) -> Result<Status> {
    anyhow::ensure!(
        jcode_env::var_os("JCODE_CLOUD_ENV_SESSION").as_deref()
            == Some(std::ffi::OsStr::new(session)),
        "no handoff grant"
    );
    let host = jcode_env::var("JCODE_SSH_REMOTE").context("no target grant")?;
    let lease = storage::read_session_lease(session).context("no lease")?;
    let root = repository_root(&env::validate_lease(
        &lease,
        session,
        &host,
        chrono::Utc::now(),
    )?)?;
    // Re-read at the last boundary before collecting local resources. Returned or
    // superseded sessions cannot reuse an old authorization snapshot.
    let current = storage::read_session_lease(session).context("no lease")?;
    anyhow::ensure!(current == lease, "lease changed");
    let target = callback_target(host)?;
    send(
        &root,
        &target,
        &request,
        Source::Handoff {
            session: session.into(),
            epoch: lease.epoch,
        },
    )
}

fn read_bounded(limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= limit, "input too large");
    Ok(bytes)
}

fn validate_payload(payload: &Payload) -> Result<(PathBuf, Vec<Vec<u8>>)> {
    anyhow::ensure!(
        payload.version == 1 && payload.requirements.len() <= 128 && payload.entries.len() <= 256,
        "invalid payload"
    );
    let root = repository_root(Path::new(&payload.root))?;
    anyhow::ensure!(root.to_str() == Some(&payload.root), "noncanonical root");
    if let Source::Handoff { session, epoch } = &payload.source {
        let lease = storage::read_session_lease(session).context("no receiving lease")?;
        anyhow::ensure!(
            lease.is_here()
                && lease.epoch == *epoch
                && *epoch > 0
                && lease.repo_root.as_deref() == Some(&payload.root),
            "wrong receiving lease"
        );
    }
    // Validate every entry, every decoded value and every destination before any
    // filesystem writes, including metadata writes.
    let mut decoded = Vec::new();
    let mut seen = Vec::new();
    for resource in &payload.requirements {
        env::validate_resource(resource)?;
    }
    for entry in &payload.entries {
        env::validate_resource(&entry.resource)?;
        anyhow::ensure!(
            payload.requirements.contains(&entry.resource),
            "undeclared resource"
        );
        anyhow::ensure!(
            !seen.contains(&(&entry.resource, entry.slot)),
            "duplicate resource"
        );
        seen.push((&entry.resource, entry.slot));
        let bytes = env::decode_bytes(&entry.data)?;
        match &entry.resource {
            Resource::ProjectFile { path } => {
                anyhow::ensure!(entry.slot == 0, "invalid slot");
                env::validate_project_bytes(&bytes)?;
                env::checked_path(&root, Path::new(path))?;
            }
            Resource::EnvVar { .. } => {
                anyhow::ensure!(
                    entry.slot == 0
                        && bytes.len() <= env::MAX_PAYLOAD_BYTES / 2
                        && !bytes.contains(&0),
                    "invalid environment"
                );
                env::validate_environment_value(std::str::from_utf8(&bytes)?)?;
            }
            Resource::Credential { name } => {
                let paths = env::credential_paths(name)?;
                let path = paths.get(entry.slot).context("invalid credential slot")?;
                env::checked_path(
                    &jcode_env::home_dir().context("home unavailable")?,
                    Path::new(path),
                )?;
            }
        }
        decoded.push(bytes);
    }
    anyhow::ensure!(
        payload
            .requirements
            .iter()
            .all(|r| payload.entries.iter().any(|e| &e.resource == r)),
        "missing resource"
    );
    // Preflight the manifest and private environment state as well.
    let mut existing = env::load_manifest(&root)?.requirements;
    for resource in &payload.requirements {
        if !existing.contains(resource) {
            existing.push(resource.clone());
        }
    }
    anyhow::ensure!(existing.len() <= 128, "too many saved requirements");
    if payload
        .entries
        .iter()
        .any(|e| matches!(e.resource, Resource::EnvVar { .. }))
    {
        env::load_environment(&root)?;
    }
    Ok((root, decoded))
}

fn receive(payload: Payload) -> Result<Status> {
    // Shared group members may push concurrently. Serialize the complete
    // preflight/publication sequence, then revalidate leases under the lock.
    // Per-resource publication remains no-clobber and retries remain safe.
    // Invalid input must not create even private lock metadata. Recheck under
    // the lock as another receiver may have changed state while we waited.
    let (candidate_root, _) = validate_payload(&payload)?;
    let _hydration = env::lock_workspace_hydration(&candidate_root)?;
    let (root, decoded) = validate_payload(&payload)?;
    let mut applied = 0;
    let mut skipped = 0;
    for (entry, bytes) in payload.entries.iter().zip(decoded) {
        let wrote = match &entry.resource {
            Resource::ProjectFile { path } => env::publish_private(&root, Path::new(path), &bytes)?,
            Resource::EnvVar { name } => {
                env::save_environment(&root, name, std::str::from_utf8(&bytes)?)?
            }
            Resource::Credential { name } => env::publish_private(
                &jcode_env::home_dir().context("home unavailable")?,
                Path::new(env::credential_paths(name)?[entry.slot]),
                &bytes,
            )?,
        };
        if wrote {
            applied += 1;
        } else {
            skipped += 1;
        }
    }
    for resource in &payload.requirements {
        env::save_requirement(&root, resource)?;
    }
    Ok(Status::new("received", applied, skipped))
}

pub(crate) fn run_cli(action: super::super::args::CloudEnvCommand) -> Result<()> {
    use super::super::args::CloudEnvCommand as C;
    let result = (|| -> Result<Status> {
        match action {
            C::Push { host, request } => {
                let request = env::parse_request(request.as_bytes())?;
                let root = current_root()?;
                send(
                    &root,
                    &Target {
                        host,
                        remote_binary: None,
                        transport: None,
                    },
                    &request,
                    Source::LocalPush {},
                )
            }
            C::Fulfill { session } => fulfill(
                &session,
                env::parse_request(&read_bounded(env::MAX_REQUEST_BYTES)?)?,
            ),
            C::Receive => receive(serde_json::from_slice(&read_bounded(
                env::MAX_PAYLOAD_BYTES,
            )?)?),
        }
    })();
    write_status(result, std::io::stdout().lock())
}

fn write_status(result: Result<Status>, mut output: impl std::io::Write) -> Result<()> {
    // Never format the underlying error: parsing and validation may contain secrets.
    // Preserve a bounded status on stdout while signaling failure to the caller.
    let (status, completed) = match result {
        Ok(status) => (status, true),
        Err(_) => (Status::rejected(), false),
    };
    serde_json::to_writer(&mut output, &status)?;
    writeln!(output)?;
    anyhow::ensure!(completed, "private environment request rejected");
    Ok(())
}

pub(super) fn sync_saved(root: &Path, target: &super::Target) -> Result<()> {
    let root = repository_root(root)?;
    if env::load_manifest(&root)?.requirements.is_empty() {
        return Ok(());
    }
    let status = send(&root, target, &Request::Sync, Source::LocalPush {})
        .map_err(|_| anyhow::anyhow!("saved environment sync unavailable"))?;
    anyhow::ensure!(status.ok, "saved environment sync unavailable");
    Ok(())
}
