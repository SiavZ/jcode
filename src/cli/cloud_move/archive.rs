// Purpose: Pack and unpack staging folders with tar and read their JSON files.
// Invariants: A tar command that fails is an error with its stderr text.
// Outbound module/file tree:
// src/cli/cloud_move/archive.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub(super) fn copy_if_exists(from: &Path, to: &Path) -> Result<()> {
    if from.is_file() {
        std::fs::copy(from, to)?;
    }
    Ok(())
}

pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("parse {}", path.display()))
}

pub(super) fn tar_dir(dir: &Path, out: &Path, names: &[&str]) -> Result<()> {
    let present: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| dir.join(n).exists())
        .collect();
    let mut command = jcode_env::command("tar");
    // Gzip: transcripts and memory JSON shrink ~50x, and upload bandwidth, not
    // latency, dominated the move. GNU tar on the receiver auto-detects it.
    command
        .arg("-czf")
        .arg(out)
        .arg("-C")
        .arg(dir)
        .args(&present);
    run_ok(command, "tar")
}

pub(super) fn untar(tarball: &Path, dir: &Path) -> Result<()> {
    let mut command = jcode_env::command("tar");
    command
        .arg("--no-same-owner")
        .arg("-xf")
        .arg(tarball)
        .arg("-C")
        .arg(dir);
    run_ok(command, "untar")
}

pub(super) fn run_ok(mut command: Command, what: &str) -> Result<()> {
    let output = command
        .output()
        .with_context(|| format!("failed to run {what}"))?;
    if !output.status.success() {
        bail!(
            "{what} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}
