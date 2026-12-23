// Purpose: Coordinate self-development builds, source checks, the auth gate and local installation.
// Invariants: Recheck source after compilation and gate local promotion before moving channels under the store lock.
// Outbound module/file tree:
// crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-build-support/src/channels.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/linux_prerelease.rs
// ├── crates/jcode-build-support/src/manifest.rs
// ├── crates/jcode-build-support/src/overlay_tests.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-build-support/src/platform_support.rs
// ├── crates/jcode-build-support/src/prune.rs
// ├── crates/jcode-build-support/src/publication.rs
// ├── crates/jcode-build-support/src/selfdev_release.rs
// ├── crates/jcode-build-support/src/server_smoke.rs
// ├── crates/jcode-build-support/src/source_state.rs
// ├── crates/jcode-build-support/src/storage_helpers.rs
// ├── crates/jcode-build-support/src/store_lock.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/validation.rs
// ├── crates/jcode-build-support/src/version_gc.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-selfdev-types/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── external: anyhow [runtime]
// ├── external: bash [runtime]
// ├── external: cargo [runtime]
// ├── external: std [runtime]
// ├── scripts/check_auth_regressions.sh
// └── scripts/dev_cargo.sh
// Inbound consuming file tree:
// crates/jcode-build-support/src/lib.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-build-support/src/overlay_tests.rs
// ├── crates/jcode-build-support/src/publication/tests.rs
// ├── crates/jcode-build-support/src/tests.rs
// ├── crates/jcode-build-support/src/tests/activation.rs
// └── crates/jcode-build-support/src/tests/reload.rs
#![deny(unsafe_code)]

mod channels;
mod launcher;
mod linux_prerelease;
mod manifest;
mod paths;
mod platform_support;
mod prune;
mod publication;
mod selfdev_release;
mod server_smoke;
mod source_state;
mod storage_helpers;
mod store_lock;
mod validation;
mod version_gc;

use channels::is_release_channel_marker;
pub use channels::{
    SharedServerRepair, advance_shared_server_if_tracking_stable, promote_version_to_shared_server,
    repair_stale_shared_server_channel, shared_server_tracks_stable, update_canary_symlink,
    update_current_symlink, update_shared_server_symlink, update_stable_symlink,
};
pub use launcher::{
    client_update_candidate, launcher_binary_path, launcher_dir, preferred_reload_candidate,
    shared_server_update_candidate, update_launcher_symlink_to_current,
    update_launcher_symlink_to_stable, version_matches_installed_channel,
};
pub use manifest::{
    BuildManifest, complete_pending_activation_for_session, rollback_pending_activation_for_session,
};
pub use publication::{
    PreparedBuildChannel, install_local_binary, install_prepared_payload, local_binary_version,
    publish_prepared_build,
};
pub use server_smoke::smoke_test_server_binary;
use validation::{
    read_binary_version_report, validate_binary_version_matches_source_report,
    validate_dev_binary_matches_source,
};
pub use validation::{
    smoke_test_binary, write_current_dev_binary_source_metadata, write_dev_binary_source_metadata,
};

pub use linux_prerelease::{
    LinuxReleaseStatus, dispatch_linux_prerelease, linux_release_status_path,
    read_linux_release_status, read_linux_release_status_from,
};
pub use paths::{
    SELFDEV_CARGO_PROFILE, binary_name, binary_stem, current_binary_build_time_string,
    current_binary_built_at, find_dev_binary, find_repo_in_ancestors, get_repo_dir,
    is_dynamic_loader_path, is_jcode_repo, release_binary_path, resolve_binary_payload,
    selfdev_binary_path, selfdev_build_command, selfdev_build_command_for_target,
};
pub use prune::{
    DEFAULT_KEEP_VERSIONS, KEEP_VERSIONS_ENV, PruneReport, keep_versions_setting,
    prune_old_versions, prune_old_versions_after_install, run_prune_builds_command,
};
pub use selfdev_release::{SelfDevRelease, is_selfdev_test_session, linux_prerelease_candidate};
pub use source_state::{
    current_build_info, current_git_diff, current_git_hash, current_git_hash_full,
    current_source_state, ensure_source_state_matches, get_commit_message, is_working_tree_dirty,
    repo_build_version, repo_scope_key, worktree_scope_key,
};
pub use storage_helpers::{
    build_log_path, build_progress_path, builds_dir, canary_binary_path, clear_build_progress,
    clear_migration_context, current_binary_path, current_version_file, load_migration_context,
    manifest_path, migration_context_path, read_build_progress, read_current_version,
    read_shared_server_version, read_stable_version, save_migration_context,
    shared_server_binary_path, shared_server_version_file, stable_binary_path, stable_version_file,
    version_binary_path, write_build_progress,
};
pub use version_gc::{
    DEFAULT_KEEP_RECENT_VERSIONS, VersionPruneReport,
    prune_old_versions as prune_old_versions_on_idle, prune_old_versions_in,
};

pub use store_lock::{BuildStoreLock, acquire_build_store_lock};

use anyhow::{Context, Result};
use jcode_storage as storage;
use std::path::{Path, PathBuf};

pub use jcode_selfdev_types::{
    BinaryChoice, BinaryVersionReport, BuildInfo, CanaryStatus, CrashInfo, DevBinarySourceMetadata,
    MigrationContext, PendingActivation, PublishedBuild, SelfDevBuildCommand, SelfDevBuildTarget,
    SourceState,
};

/// Install a binary at a specific immutable version path.
///
/// Callers that subsequently publish references MUST hold an outer
/// [`acquire_build_store_lock`] guard across this call and all publication.
/// The local guard only serializes the copy, not a future caller's transaction.
pub fn install_binary_at_version(source: &std::path::Path, version: &str) -> Result<PathBuf> {
    publication::validate_version(version)?;
    if !source.is_file() {
        anyhow::bail!("Binary not found at {:?}", source);
    }
    let _store_lock = acquire_build_store_lock()?;
    let versions = builds_dir()?.join("versions");
    storage::ensure_dir(&versions)?;
    publication::install_files(
        &versions,
        version,
        vec![(binary_name().into(), source.to_owned())],
    )
}

pub fn publish_local_current_build_for_source(
    repo_dir: &Path,
    source: &SourceState,
) -> Result<PublishedBuild> {
    let binary = find_dev_binary(repo_dir)
        .ok_or_else(|| anyhow::anyhow!("Binary not found in target/selfdev or target/release"))?;
    if !binary.exists() {
        anyhow::bail!("Binary not found at {:?}", binary);
    }

    validate_dev_binary_matches_source(repo_dir, &binary, source)?;
    run_auth_regression_gate_for_source(repo_dir, source)?;
    let _store_lock = acquire_build_store_lock()?;
    let previous_current_version = read_current_version()?;
    let (version, versioned_path) = install_local_binary(&binary, &source.version_label)?;
    let installed_report = read_binary_version_report(&versioned_path)?;
    if installed_report
        .version
        .as_deref()
        .unwrap_or_default()
        .is_empty()
    {
        anyhow::bail!(
            "Binary smoke test for {} returned JSON without a version field",
            versioned_path.display()
        );
    }
    validate_binary_version_matches_source_report(&installed_report, &versioned_path, source)?;
    let current_link = update_current_symlink(&version)?;
    let launcher_link = update_launcher_symlink_to_current()?;
    prune::prune_after_install_keeping(previous_current_version.as_deref());

    Ok(PublishedBuild {
        version,
        source_fingerprint: source.fingerprint.clone(),
        versioned_path,
        current_link,
        launcher_link,
        previous_current_version,
    })
}

/// Install the local release binary into immutable versions and make it the active `current`
/// build + launcher, while keeping `stable` untouched.
pub fn publish_local_current_build(repo_dir: &std::path::Path) -> Result<PathBuf> {
    let source = current_source_state(repo_dir)?;
    Ok(publish_local_current_build_for_source(repo_dir, &source)?.versioned_path)
}

pub const SKIP_AUTH_GATE_ENV: &str = "JCODE_SKIP_AUTH_GATE";

/// The auth/session gate refused a build. Callers that treat other install errors as warnings
/// must stop on this one instead of reloading the unpublished build.
#[derive(Debug)]
pub struct AuthGateFailed(pub String);

impl std::fmt::Display for AuthGateFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AuthGateFailed {}

/// Run `scripts/check_auth_regressions.sh` and refuse to publish when it fails.
/// Called before any channel symlink moves, so a failure leaves the running build untouched.
/// Blocking and slow (several `cargo test` runs): call it before taking the build store lock,
/// and from async code only via `spawn_blocking`.
pub fn run_auth_regression_gate(repo_dir: &Path) -> Result<()> {
    if jcode_env::var(SKIP_AUTH_GATE_ENV).as_deref() == Ok("1") {
        eprintln!(
            "WARNING: {SKIP_AUTH_GATE_ENV}=1 -- auth/session regression gate SKIPPED; publishing an unverified build"
        );
        return Ok(());
    }
    let script = repo_dir.join("scripts").join("check_auth_regressions.sh");
    if !script.is_file() {
        return Err(AuthGateFailed(format!(
            "Refusing to publish: this checkout ({}) has no scripts/check_auth_regressions.sh; rebase onto a branch that has it, or set {SKIP_AUTH_GATE_ENV}=1 to deploy anyway.",
            repo_dir.display()
        ))
        .into());
    }
    eprintln!(
        "Running auth/session regression gate ({})...",
        script.display()
    );
    let mut command = jcode_env::command("bash");
    command.arg(&script).current_dir(repo_dir);
    if let Some(path) = path_with_cargo_bin_dirs() {
        command.env("PATH", path);
    }
    let output = command.output().with_context(|| {
        AuthGateFailed(format!(
            "Failed to run auth regression gate {}",
            script.display()
        ))
    })?;
    if !output.status.success() {
        return Err(AuthGateFailed(format!(
            "Auth/session regression gate failed; the current build was left untouched.\n{}{}\nOverride only in an emergency with {SKIP_AUTH_GATE_ENV}=1.",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        ))
        .into());
    }
    Ok(())
}

/// [`run_auth_regression_gate`], remembered per source fingerprint in this process, so a
/// build request followed by a reload of the same source runs the gate once.
pub fn run_auth_regression_gate_for_source(repo_dir: &Path, source: &SourceState) -> Result<()> {
    static PASSED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let passed = |guard: &Option<String>| guard.as_deref() == Some(source.fingerprint.as_str());
    if passed(&PASSED.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(());
    }
    run_auth_regression_gate(repo_dir)?;
    if jcode_env::var(SKIP_AUTH_GATE_ENV).as_deref() != Ok("1") {
        *PASSED.lock().unwrap_or_else(|e| e.into_inner()) = Some(source.fingerprint.clone());
    }
    Ok(())
}

/// GUI hosts (T3 Code via launchd) can start the daemon with a PATH that lacks the rustup
/// shims. Appending keeps the caller's cargo first when it has one.
fn path_with_cargo_bin_dirs() -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = jcode_env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .collect();
    let cargo_home = jcode_env::var_os("CARGO_HOME").map(|home| PathBuf::from(home).join("bin"));
    let home_cargo = jcode_env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo/bin"));
    for dir in [cargo_home, home_cargo].into_iter().flatten() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    match std::env::join_paths(dirs) {
        Ok(path) => Some(path),
        Err(error) => {
            jcode_logging::warn(&format!(
                "Auth gate keeps the inherited PATH: cannot add the cargo bin dirs: {error}"
            ));
            None
        }
    }
}

/// Install release binary into immutable versions, promote it to stable, and also make it the
/// active current/launcher build.
pub fn install_local_release(repo_dir: &std::path::Path) -> Result<PathBuf> {
    let source = release_binary_path(repo_dir);
    if !source.exists() {
        anyhow::bail!("Binary not found at {:?}", source);
    }

    run_auth_regression_gate(repo_dir)?;
    let source_label = repo_build_version(repo_dir)?;
    let _store_lock = acquire_build_store_lock()?;

    let (version, versioned) = install_local_binary(&source, &source_label)?;
    update_stable_symlink(&version)?;
    update_current_symlink(&version)?;
    update_shared_server_symlink(&version)?;
    update_launcher_symlink_to_current()?;
    prune_old_versions_after_install();

    Ok(versioned)
}

/// Copy binary to versioned location
pub fn install_version(repo_dir: &std::path::Path, hash: &str) -> Result<PathBuf> {
    let source = release_binary_path(repo_dir);
    install_binary_at_version(&source, hash)
}

pub fn run_selfdev_build(repo_dir: &Path) -> Result<SelfDevBuildCommand> {
    let source = current_source_state(repo_dir)?;
    let build = selfdev_build_command(repo_dir);
    let status = jcode_env::command(&build.program)
        .args(&build.args)
        .current_dir(repo_dir)
        .status()?;

    if !status.success() {
        anyhow::bail!("Build failed: {}", build.display);
    }

    let source_after_build = ensure_source_state_matches(repo_dir, &source)?;
    write_current_dev_binary_source_metadata(repo_dir, &source_after_build)?;

    Ok(build)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod overlay_tests;
