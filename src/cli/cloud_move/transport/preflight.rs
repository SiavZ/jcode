// Purpose: Check or prepare the host before anything is uploaded.
// Invariants: A host that lacks a required command fails before credentials are sent.
// Outbound module/file tree:
// src/cli/cloud_move/transport/preflight.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/cloud_managed.rs
// ├── src/cli/cloud_move.rs
// ├── src/cli/cloud_move/transport.rs
// └── src/cli/cloud_move/transport/retry.rs
use anyhow::{Context, Result, bail};
use std::process::Stdio;

use super::super::{
    REQUIRED_REMOTE_COMMANDS, preflight_is_fresh, preflight_marker, record_preflight,
    timed_move_stage,
};
use super::retry::{SSH_ATTEMPTS, SSH_CONNECTION_FAILURE, output_with_ssh_retry};
use super::{Target, shell_quote, step};

impl Target {
    /// Fail fast, with an actionable message, when the cloud host's jcode is
    /// too old to speak the move protocol.
    pub(in crate::cli::cloud_move) fn preflight(&self, host: &str) -> Result<()> {
        // Lock across the cache check and preparation, including other CLI
        // processes. Waiters reuse only a fully successful preflight.
        let _guard = if self.transport.is_none() {
            Some(timed_move_stage("preflight singleflight wait", || {
                let home = crate::storage::jcode_dir()?;
                std::fs::create_dir_all(&home).context("create cloud preflight directory")?;
                let path = home.join("cloud-preflight.lock");
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(path)?;
                file.lock().context("lock cloud preflight")?;
                Ok::<_, anyhow::Error>(file)
            })?)
        } else {
            None
        };
        let key = self.preflight_key(host)?;
        if self.transport.is_none()
            && jcode_env::var("JCODE_CLOUD_FORCE_UPGRADE").as_deref() != Ok("1")
            && preflight_is_fresh(&key)
        {
            crate::logging::info("cloud move: host preflight skipped, prepared moments ago");
            return Ok(());
        }
        let result = self.preflight_uncached(host);
        if result.is_ok() && self.transport.is_none() {
            record_preflight(&key);
        } else if result.is_err() && self.transport.is_none() {
            // An old marker must not survive a failed verification.
            if let Some(path) = preflight_marker()
                && let Err(error) = std::fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                crate::logging::warn(&format!("Could not clear cloud preflight marker: {error}"));
            }
        }
        result
    }

    pub(super) fn preflight_key(&self, host: &str) -> Result<String> {
        // Capability changes invalidate markers written by older clients.
        let namespace =
            if super::super::super::cloud_managed::is_managed(host) && self.transport.is_none() {
                super::super::super::cloud_managed::preparation_namespace()?
            } else {
                String::new()
            };
        let exe = std::env::current_exe().context("locate preflight client")?;
        // A running daemon's executable can have been replaced by an update.
        // Its compiled identity still scopes evidence even when that old path
        // no longer has metadata.
        let metadata = match exe.metadata() {
            Ok(meta) => {
                let modified = match meta.modified() {
                    Ok(time) => Some(time),
                    Err(error) => {
                        crate::logging::debug(&format!(
                            "Cloud preflight client mtime unavailable: {error}"
                        ));
                        None
                    }
                };
                Some((meta.len(), modified))
            }
            Err(error) => {
                crate::logging::debug(&format!(
                    "Cloud preflight client metadata unavailable: {error}"
                ));
                None
            }
        };
        Ok(format!(
            "{host}\n{}\n{}\n{namespace}\n{:?}\n{:?}\n{}\n{:?}\n{}\n{}\n{}",
            self.remote_binary(),
            REQUIRED_REMOTE_COMMANDS.join(","),
            jcode_env::var_os("JCODE_CLOUD_RELEASE"),
            jcode_env::var_os("JCODE_CLOUD_FORCE_UPGRADE"),
            exe.display(),
            metadata,
            jcode_build_meta::VERSION,
            jcode_build_meta::GIT_HASH,
            jcode_build_meta::semver(),
        ))
    }

    fn preflight_uncached(&self, host: &str) -> Result<()> {
        timed_move_stage("host preflight", || {
            if super::super::super::cloud_managed::is_managed(host) && self.transport.is_none() {
                // The SSH ProxyCommand connects and reports wake progress.
                // Calling connect here too would authorize the same key twice
                // whenever the multiplexed master has expired.
                step("prepare", "connecting to your Jcode Cloud machine");
                let home = jcode_env::home_dir()
                    .context("locate local home directory for cloud preparation")?
                    .to_string_lossy()
                    .into_owned();
                timed_move_stage("host prepare script", || {
                    let prepared = self.run_shell(
                        host,
                        &super::super::super::cloud_managed::prepare_script(&home)?,
                    );
                    if let Err(error) = prepared {
                        // A development protocol may not exist in any published
                        // release yet. Use the running native executable, never
                        // a stale PATH launcher, and verify it before switching.
                        if cfg!(all(target_os = "linux", target_arch = "x86_64"))
                            && !jcode_build_meta::is_release_build()
                            && jcode_env::var_os("JCODE_CLOUD_RELEASE").is_none()
                            && self.remote_binary.is_none()
                            && jcode_env::var_os("JCODE_CLOUD_REMOTE_BINARY").is_none()
                        {
                            step(
                                "prepare",
                                "published cloud CLI is unavailable or incompatible; syncing this development binary",
                            );
                            self.prepare_development_binary(host, &home)
                                .with_context(|| format!("prepare development cloud CLI (published preparation failed: {error:#})"))?;
                        } else {
                            return Err(error).context("prepare the Jcode Cloud machine");
                        }
                    }
                    Ok(())
                })?;
                // The managed preparation already verified this exact wrapper
                // and every mandatory protocol. Custom binary selections still
                // need their own capability probes below.
                if self.remote_binary() == "jcode" {
                    return Ok(());
                }
            }
            // Preserve custom transports that only support one remote invocation.
            if self.transport.is_none() {
                let binary = shell_quote(&self.remote_binary());
                let mut script =
                    String::from("PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH\n");
                // Distinguish a missing or broken binary (exit 127/126, or a
                // dangling wrapper target) from an old one lacking a command.
                script.push_str(&format!(
                    "version=$({binary} --no-update --no-selfdev --version 2>&1) || {{ printf 'cloud jcode is not runnable: %s\\n' \"$version\" >&2; exit 3; }}\n"
                ));
                for command in REQUIRED_REMOTE_COMMANDS {
                    script.push_str(&format!(
                    "out=$({binary} --no-update --no-selfdev cloud {command} --help 2>&1 >/dev/null) || {{ printf '%s\\ncloud protocol probe failed: {command} (remote %s)\\n' \"$out\" \"$version\" >&2; exit 4; }}\n"
                ));
                }
                let output = timed_move_stage("host capability verification", || {
                    output_with_ssh_retry(
                        || {
                            let mut command = Self::ssh_command(host)?;
                            command
                                .arg(&script)
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::piped());
                            Ok(command)
                        },
                        host,
                    )
                })?;
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return match output.status.code() {
                    Some(0) => Ok(()),
                    Some(3) => bail!(
                        "jcode on `{host}` could not start. Reinstall it there (or pass --remote-binary / set JCODE_CLOUD_REMOTE_BINARY): {stderr}"
                    ),
                    Some(4) => bail!(
                        "jcode on `{host}` is too old for cloud handoff. Update jcode on the cloud host (or pass --remote-binary / set JCODE_CLOUD_REMOTE_BINARY to a newer build): {stderr}"
                    ),
                    Some(SSH_CONNECTION_FAILURE) => bail!(
                        "could not connect to cloud host `{host}` after {SSH_ATTEMPTS} attempts: {stderr}"
                    ),
                    _ => bail!(
                        "could not run jcode on `{host}` ({}): {stderr}",
                        output.status
                    ),
                };
            }
            for command in REQUIRED_REMOTE_COMMANDS {
                if let Err(error) = self.run_remote(host, &["cloud", command, "--help"], None) {
                    let text = format!("{error:#}");
                    if text.contains("unrecognized") {
                        bail!(
                            "jcode on `{host}` does not support the complete cloud handoff protocol (`{command}`). Update jcode on the cloud host (or pass --remote-binary / set JCODE_CLOUD_REMOTE_BINARY to a newer build)"
                        );
                    }
                    return Err(error.context(format!("could not run jcode on `{host}`")));
                }
            }
            Ok(())
        })
    }
}
