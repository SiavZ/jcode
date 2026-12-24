// Purpose: Create the client key and the private SSH config of the managed machine.
// Invariants: Nothing under the SSH folder of the user is touched. Shared connections are separate per account and endpoint.
// Outbound module/file tree:
// src/cli/cloud_managed/ssh_config.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: sha2 [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed.rs
// └── src/cli/cloud_managed/control_api.rs
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

use super::control_api::account;
use super::{HOST, create_private_dir, write_private};

pub(in crate::cli) fn dir() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("cloud"))
}

pub(super) fn key_path() -> Result<PathBuf> {
    Ok(dir()?.join("id_ed25519"))
}

pub(super) fn known_hosts_path() -> Result<PathBuf> {
    Ok(dir()?.join("known_hosts"))
}

pub(crate) fn ssh_config_path() -> Result<PathBuf> {
    Ok(dir()?.join("ssh_config"))
}

/// Prepare only local SSH files. Do not provision, wake, authorize, or connect.
pub(crate) fn prepare_ssh() -> Result<()> {
    ssh_args().map(|_| ())
}

/// Ensure the client key and private SSH config exist. Returns `-F <config>`
/// arguments for an `ssh` invocation targeting [`HOST`].
pub(crate) fn ssh_args() -> Result<Vec<String>> {
    let dir = dir()?;
    create_private_dir(&dir)?;
    let key = key_path()?;
    if !key.exists() {
        let output = jcode_env::command("ssh-keygen")
            .args([
                "-q",
                "-t",
                "ed25519",
                "-N",
                "",
                "-C",
                "jcode-cloud-client",
                "-f",
            ])
            .arg(&key)
            .stdin(std::process::Stdio::null())
            .output()
            .context("ssh-keygen is required for Jcode Cloud")?;
        if !output.status.success() {
            bail!(
                "could not create the Jcode Cloud client key: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
    }
    let exe = proxy_executable(std::env::current_exe().context("locate the jcode binary")?);
    let namespace = account()
        .ok()
        .and_then(|account| control_namespace(&account.key, &account.base));
    let config = managed_ssh_config(&dir, &key, &known_hosts_path()?, &exe, namespace.as_deref());
    let path = ssh_config_path()?;
    if std::fs::read_to_string(&path).ok().as_deref() != Some(config.as_str()) {
        write_private(&path, &config)?;
    }
    Ok(vec!["-F".into(), path.to_string_lossy().into_owned()])
}

/// Pick the binary SSH runs as `ProxyCommand`. A long-lived daemon whose
/// binary was replaced by an update reports `/path/jcode (deleted)` (or a path
/// that no longer exists). Writing that into the config would break every
/// later cloud connection, so fall back to the stable launcher.
pub(in crate::cli) fn proxy_executable(exe: PathBuf) -> PathBuf {
    let text = exe.to_string_lossy();
    let stale = text.ends_with(" (deleted)") || !exe.is_file();
    if !stale {
        return exe;
    }
    let trimmed = PathBuf::from(text.trim_end_matches(" (deleted)"));
    if trimmed.is_file() {
        return trimmed;
    }
    let launcher = jcode_env::home_dir().map(|h| h.join(".local/bin/jcode"));
    match launcher {
        Some(launcher) if launcher.is_file() => launcher,
        _ => trimmed,
    }
}

pub(crate) fn preparation_namespace() -> Result<String> {
    let account = account()?;
    control_namespace(&account.key, &account.base).context("missing cloud account namespace")
}

pub(super) fn control_namespace(key: &str, base: &str) -> Option<String> {
    use sha2::{Digest, Sha256};

    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(key.as_bytes());
    hash.update([0]);
    hash.update(base.trim_end_matches('/').as_bytes());
    Some(format!("{:x}", hash.finalize())[..16].to_string())
}

pub(super) fn managed_ssh_config(
    dir: &std::path::Path,
    key: &std::path::Path,
    known: &std::path::Path,
    exe: &std::path::Path,
    namespace: Option<&str>,
) -> String {
    // Keep the socket in the mode-0700 managed directory, never a shared temp
    // directory. %C keeps its name short and keys it to the SSH destination.
    // Escape literal percent signs in the directory before adding SSH's token.
    let multiplexing = if let Some(namespace) = namespace {
        let control = format!(
            "{}/{namespace}-%C",
            dir.to_string_lossy().replace('%', "%%")
        );
        format!(
            "  ControlMaster auto\n  ControlPath {}\n  ControlPersist 60\n",
            ssh_quote(&control)
        )
    } else {
        // Never reuse an earlier account's authenticated connection when signed out.
        "  ControlMaster no\n  ControlPath none\n  ControlPersist no\n".to_string()
    };
    format!(
        "# Managed by jcode. Rewritten on every use.\n\
         Host {HOST}\n\
         \x20 HostName {HOST}\n\
         \x20 User ec2-user\n\
         \x20 IdentityFile {key}\n\
         \x20 IdentitiesOnly yes\n\
         \x20 IdentityAgent none\n\
         \x20 UserKnownHostsFile {known}\n\
         \x20 GlobalKnownHostsFile /dev/null\n\
         \x20 StrictHostKeyChecking yes\n\
         \x20 HostKeyAlias {HOST}\n\
         \x20 ProxyCommand {exe} --no-update --no-selfdev cloud proxy\n\
         {multiplexing}\
         \x20 ServerAliveInterval 30\n\
         \x20 ServerAliveCountMax 3\n",
        key = ssh_quote(&key.to_string_lossy()),
        known = ssh_quote(&known.to_string_lossy()),
        exe = ssh_quote(&exe.to_string_lossy()),
    )
}

pub(in crate::cli) fn ssh_quote(value: &str) -> String {
    if value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-+@:".contains(&b))
    {
        value.to_string()
    } else {
        format!("\"{}\"", value.replace('"', "\\\""))
    }
}
