// Purpose: Install a prepared update, repair a stale server channel and reload the server.
// Invariants: An explicit update follows the configured channel for release and dev builds.
// Outbound module/file tree:
// src/cli/hot_exec/install_update.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── src/cli/hot_exec.rs
// ├── src/cli/output.rs
// └── src/cli/selfdev.rs
use anyhow::Result;
use std::process::Command as ProcessCommand;

use super::reexec_command;
use crate::cli::output;
use crate::{build, update};

fn install_update(update: update::PreparedUpdate) -> Result<Option<std::path::PathBuf>> {
    let Some(version) = update.latest_version() else {
        if repair_stale_shared_server_after_update_check() {
            reload_server_after_update("repaired stale server target");
        }
        output::print_centered(&format!(
            "Already up to date ({})",
            jcode_build_meta::version()
        ));
        return Ok(None);
    };
    let action = if matches!(update, update::PreparedUpdate::MainSource { .. }) {
        "Building"
    } else {
        "Downloading"
    };
    output::print_centered(&format!(
        "{action} {} → {version}...",
        jcode_build_meta::version(),
    ));
    let path = update::install_prepared_update_blocking(&update, |progress| {
        output::print_centered(&format!(
            "{version} {}",
            update::format_download_progress_bar(progress)
        ));
    })?;
    output::print_centered(&format!("✅ Updated to {version}"));
    if reload_server_after_update("installed update") {
        output::print_centered("Live-reloaded running jcode server and connected sessions.");
    } else {
        output::print_centered("Next launch will use the new version.");
    }
    Ok(Some(path))
}

pub fn hot_update(session_id: &str) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let is_selfdev = crate::cli::selfdev::client_selfdev_requested();
    let mut exe = std::env::current_exe()?;
    output::print_centered("Checking for updates...");

    match update::prepare_update_blocking().and_then(install_update) {
        Ok(Some(path)) => {
            exe = build::client_update_candidate(is_selfdev)
                .map(|(p, _)| p)
                .unwrap_or(path);
            output::print_centered(&format!("Restarting with session {session_id}..."));
        }
        Ok(None) => {}
        Err(e) => {
            output::print_centered(&format!(
                "✗ Update failed: {}",
                update::summarize_update_error(&format!("{e:#}"))
            ));
        }
    }

    crate::env::set_var("JCODE_RESUMING", "1");
    let mut cmd = reexec_command(&exe);
    if is_selfdev {
        cmd.arg("self-dev");
    }
    cmd.arg("--resume")
        .arg(session_id)
        .args(crate::tui::jarvis::reexec_args())
        .arg("--no-update")
        .current_dir(&cwd);
    let err = crate::platform::replace_process(&mut cmd);
    Err(anyhow::anyhow!("Failed to exec {:?}: {}", exe, err))
}

/// Explicit updates follow the configured channel for release and dev builds alike.
/// Source rebuilds belong to self-dev and /rebuild, not the stable update path.
pub fn run_update(channel: Option<&str>, set_channel_only: bool) -> Result<()> {
    let explicit_channel = channel
        .map(|value| {
            crate::config::UpdateChannel::parse(value)
                .ok_or_else(|| anyhow::anyhow!("Unknown update channel: {value}"))
        })
        .transpose()?;
    if let Some(channel) = explicit_channel {
        crate::config::Config::set_update_channel(channel)?;
        if set_channel_only {
            return Ok(());
        }
        output::print_centered(&format!("Update channel: {channel}"));
    } else if set_channel_only {
        anyhow::bail!("--set-channel-only requires --channel, --prerelease, or --stable");
    }
    let check_label =
        match explicit_channel.unwrap_or_else(|| crate::config::config().features.update_channel) {
            crate::config::UpdateChannel::Preview => "Checking GitHub for latest prerelease...",
            crate::config::UpdateChannel::Main => "Checking GitHub for latest source commit...",
            _ => "Checking GitHub for latest release...",
        };
    output::print_centered(check_label);
    let update = update::prepare_update_with_channel_blocking(explicit_channel).map_err(|e| {
        anyhow::anyhow!(
            "Update check failed: {}",
            update::summarize_update_error(&format!("{e:#}"))
        )
    })?;
    install_update(update)?;
    Ok(())
}

fn repair_stale_shared_server_after_update_check() -> bool {
    match build::repair_stale_shared_server_channel() {
        Ok(build::SharedServerRepair::Repaired {
            previous,
            repaired_to,
        }) => {
            crate::logging::info(&format!(
                "update: repaired stale shared-server channel {:?} -> {}",
                previous, repaired_to
            ));
            output::print_centered(&format!(
                "Repaired stale server reload target: {}",
                repaired_to
            ));
            true
        }
        Ok(build::SharedServerRepair::AlreadyCurrent) => false,
        Err(error) => {
            crate::logging::warn(&format!(
                "update: failed to repair stale shared-server channel: {}",
                error
            ));
            false
        }
    }
}

fn reload_server_after_update(reason: &str) -> bool {
    let exe = build::client_update_candidate(false)
        .map(|(path, _)| path)
        .or_else(|| std::env::current_exe().ok());
    let Some(exe) = exe else {
        crate::logging::warn("update: could not find jcode binary to reload stale server");
        return false;
    };

    let output = ProcessCommand::new(&exe)
        .args(["--no-update", "server", "reload", "--force", "--json"])
        .output();
    match output {
        Ok(output) if output.status.success() => {
            let reloaded = serde_json::from_slice::<serde_json::Value>(&output.stdout)
                .ok()
                .and_then(|v| v.get("reloaded").and_then(|flag| flag.as_bool()))
                .unwrap_or(false);
            crate::logging::info(&format!(
                "update: requested server reload after {} via {:?} (reloaded={})",
                reason, exe, reloaded
            ));
            reloaded
        }
        Ok(output) => {
            crate::logging::warn(&format!(
                "update: server reload after {} failed with status {:?}: {}",
                reason,
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
            false
        }
        Err(error) => {
            crate::logging::warn(&format!(
                "update: failed to request server reload after {} via {:?}: {}",
                reason, exe, error
            ));
            false
        }
    }
}
