// Purpose: Name the managed machine, describe its state and write its private files.
// Invariants: Private files are created for the owner only and replaced by rename.
// Outbound module/file tree:
// src/cli/cloud_managed.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed/connect.rs
// ├── src/cli/cloud_managed/control_api.rs
// ├── src/cli/cloud_managed/host_prepare.rs
// ├── src/cli/cloud_managed/proxy.rs
// ├── src/cli/cloud_managed/ssh_config.rs
// ├── src/cli/cloud_managed/tests.rs
// └── src/cli/cloud_managed_tests.rs
//! Managed Jcode Cloud machine: the VM that comes with a Jcode subscription.
//!
//! The account's machine lives in Jcode's AWS account and is created, woken,
//! and authorized by the Jcode API (`/v1/cloud/host/*`) using only the Jcode
//! account key. Its root disk is an encrypted EBS volume that survives sleep,
//! so repos, sessions, and tools persist between connections.
//!
//! SSH reaches it through a private config (`~/.jcode/cloud/ssh_config`) whose
//! `ProxyCommand` is `jcode cloud proxy`. Each SSH connection therefore asks the
//! API to wake the machine (if needed) and authorize this client's key for one
//! login, writes the host keys the control plane pinned at first boot, then
//! relays the TCP stream. Nothing touches the user's own `~/.ssh`.

use anyhow::{Context, Result};
use std::io::Write;
use std::time::Duration;

mod connect;
mod control_api;
mod host_prepare;
mod proxy;
mod ssh_config;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "cloud_managed_tests.rs"]
mod upgrade_tests;

pub(crate) use connect::connect;
pub(super) use control_api::request_json;
pub(crate) use control_api::{Reply, status, stop};
pub(crate) use host_prepare::{prepare_script, prepare_script_with_candidate};
pub(super) use proxy::relay_proxy;
pub(crate) use proxy::run_proxy;
pub(super) use ssh_config::{dir, proxy_executable, ssh_quote};
pub(crate) use ssh_config::{preparation_namespace, prepare_ssh, ssh_args, ssh_config_path};

/// Reserved host alias for the account's managed machine.
pub(crate) const HOST: &str = "jcode-cloud";
const DEFAULT_API_BASE: &str = "https://api.jcode.sh/v1";
const PROVISION_DEADLINE: Duration = Duration::from_secs(10 * 60);
const POLL_INTERVAL: Duration = Duration::from_secs(4);

pub(crate) fn is_managed(host: &str) -> bool {
    host == HOST
}

/// Whether this machine is signed in to a Jcode account, which entitles it to
/// try the managed machine.
pub(crate) fn account_available() -> bool {
    crate::subscription_catalog::configured_api_key().is_some_and(|k| !k.trim().is_empty())
}

/// Summary line for `jcode cloud machine`.
pub(crate) fn describe(reply: &Reply) -> String {
    let mut text = format!("Jcode Cloud machine `{HOST}`: {}", reply.state);
    if let Some(usage) = &reply.usage
        && usage.allowance_seconds > 0
    {
        text.push_str(&format!(
            " · {:.1}h of {:.0}h used this month",
            usage.used_seconds as f64 / 3600.0,
            usage.allowance_seconds as f64 / 3600.0
        ));
    }
    text
}

pub(super) fn create_private_dir(path: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(path).with_context(|| format!("create {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub(super) fn write_private(path: &std::path::Path, contents: &str) -> Result<()> {
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        file.write_all(contents.as_bytes())?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}
