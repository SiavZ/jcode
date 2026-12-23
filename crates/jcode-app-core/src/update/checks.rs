// Purpose: Choose a channel, estimate work and publish update status to sessions.
// Invariants: Check-only discovery must leave checkouts and installed channels untouched.
// Outbound module/file tree:
// crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/update_metadata.rs
// ├── crates/jcode-app-core/src/update_preview.rs
// ├── crates/jcode-app-core/src/update_rate_limit.rs
// ├── crates/jcode-app-core/src/update_termux.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-update-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: cargo [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/update.rs
// └── crates/jcode-app-core/src/update_tests.rs
use super::*;

fn prepare_main_update_blocking() -> Result<PreparedUpdate> {
    let current_hash = jcode_build_meta::git_hash();
    if current_hash.is_empty() || current_hash == "unknown" {
        crate::logging::info("Main channel: no git hash in binary, skipping update check");
        return Ok(PreparedUpdate::None {
            current: jcode_build_meta::version().to_string(),
        });
    }

    let latest_sha = latest_main_sha_blocking()?;
    prepare_source_commit(current_hash, latest_sha)
}

pub(super) fn prepare_source_commit(
    current_hash: &str,
    latest_sha: String,
) -> Result<PreparedUpdate> {
    let current_short = current_hash.get(..7).unwrap_or(current_hash);
    if latest_sha.starts_with(current_hash) {
        crate::logging::info(&format!("Main channel: up to date ({})", current_short));
        return Ok(PreparedUpdate::None {
            current: format!("main-{}", current_short),
        });
    }

    crate::logging::info(&format!(
        "Main channel: new commit {} -> {}",
        current_short, latest_sha
    ));

    if main_source_build_allowed() {
        let repo_dir = source_build_repo_dir()?;
        let repo_exists = repo_dir.join(".git").exists();
        let has_previous_build = build::release_binary_path(&repo_dir).exists();
        let metadata = UpdateMetadata::load().unwrap_or_default();
        let duration = estimate_source_update_duration(
            repo_exists,
            has_previous_build,
            metadata.last_source_update_secs,
        );
        let action = if repo_exists {
            if has_previous_build {
                "git fetch + cargo build with a warm build cache"
            } else {
                "git fetch + cargo build"
            }
        } else {
            "initial clone + cargo build"
        };
        let summary = format!(
            "Source update {} → main-{} requires {} ({}). Running in the background and will reload when it is ready.",
            current_short,
            latest_sha,
            action,
            format_duration_estimate(duration)
        );
        return Ok(PreparedUpdate::MainSource {
            latest_sha,
            estimate: update_estimate(summary, duration),
        });
    }

    crate::logging::info("Main channel: cargo not found, falling back to latest release");
    prepare_stable_update_blocking(false)
}

pub fn prepare_update_blocking() -> Result<PreparedUpdate> {
    prepare_update_with_channel_blocking(None)
}

pub fn prepare_update_with_channel_blocking(
    explicit_channel: Option<crate::config::UpdateChannel>,
) -> Result<PreparedUpdate> {
    let channel =
        explicit_channel.unwrap_or_else(|| crate::config::config().features.update_channel);
    match channel {
        crate::config::UpdateChannel::Main => prepare_main_update_blocking(),
        crate::config::UpdateChannel::Stable => {
            prepare_stable_update_blocking(explicit_channel.is_some())
        }
        crate::config::UpdateChannel::Preview => {
            prepare_preview_update_blocking(explicit_channel.is_some())
        }
    }
}

/// Log the full error and return a single short line for the UI.
///
/// Update failures come from many layers and are often multi-line, so the
/// verbose text belongs in the log while the card/notice stay one line.
fn short_update_error(context: &str, error: &anyhow::Error) -> String {
    crate::logging::warn(&format!("update: {}: {:#}", context, error));
    summarize_update_error(&format!("{:#}", error))
}

pub fn spawn_background_session_update(session_id: String) {
    spawn_background_session_update_with_channel(session_id, None);
}

pub fn spawn_background_session_update_with_channel(
    session_id: String,
    explicit_channel: Option<crate::config::UpdateChannel>,
) {
    std::thread::spawn(move || {
        use crate::bus::{Bus, BusEvent, ClientMaintenanceAction, SessionUpdateStatus};

        let action = ClientMaintenanceAction::Update;

        let publish = |status| Bus::global().publish(BusEvent::SessionUpdateStatus(status));

        match prepare_update_with_channel_blocking(explicit_channel) {
            Ok(update) => {
                let (version, estimate, verb) = match &update {
                    PreparedUpdate::Stable { release, estimate } => {
                        (release.tag_name.clone(), estimate, "Downloading")
                    }
                    PreparedUpdate::MainSource {
                        latest_sha,
                        estimate,
                    } => (format!("main-{latest_sha}"), estimate, "Building"),
                    PreparedUpdate::None { current } => {
                        publish(SessionUpdateStatus::NoUpdate {
                            session_id,
                            current: current.clone(),
                        });
                        return;
                    }
                };
                publish(SessionUpdateStatus::Status {
                    session_id: session_id.clone(),
                    action,
                    message: estimate.summary.clone(),
                });
                publish(SessionUpdateStatus::Status {
                    session_id: session_id.clone(),
                    action,
                    message: format!(
                        "{verb} {version} (estimated {})...",
                        format_duration_estimate(estimate.duration)
                    ),
                });
                match install_prepared_update_blocking(&update, |progress| {
                    publish(SessionUpdateStatus::Status {
                        session_id: session_id.clone(),
                        action,
                        message: format!("{version} {}", format_download_progress_bar(progress)),
                    });
                }) {
                    Ok(_) => publish(SessionUpdateStatus::ReadyToReload {
                        session_id,
                        action,
                        version,
                    }),
                    Err(error) => publish(SessionUpdateStatus::Error {
                        session_id,
                        action,
                        message: short_update_error("update failed", &error),
                    }),
                }
            }
            Err(error) => publish(SessionUpdateStatus::Error {
                session_id,
                action,
                message: short_update_error("update check failed", &error),
            }),
        }
    });
}

/// Main-channel source builds need cargo and a machine that can reasonably
/// compile jcode. Termux phones have cargo but a full build takes far too
/// long, so they use the prebuilt linux-aarch64 release instead.
fn main_source_build_allowed() -> bool {
    !running_on_termux() && has_cargo()
}

/// Check if cargo is available on the system
fn has_cargo() -> bool {
    jcode_env::command("cargo")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn check_and_maybe_update(auto_install: bool) -> UpdateCheckResult {
    use crate::bus::{Bus, BusEvent, UpdateStatus};

    if !should_auto_update() {
        return UpdateCheckResult::NoUpdate;
    }

    let metadata = UpdateMetadata::load().unwrap_or_default();
    if !metadata.should_check() {
        return UpdateCheckResult::NoUpdate;
    }

    Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Checking));

    finish_update_check(prepare_update_blocking(), auto_install)
}

pub(super) fn finish_update_check(
    result: Result<PreparedUpdate>,
    auto_install: bool,
) -> UpdateCheckResult {
    use crate::bus::{Bus, BusEvent, UpdateStatus};
    match result {
        Ok(update) => {
            let Some(latest) = update.latest_version() else {
                if auto_install {
                    repair_stale_shared_server_after_no_update();
                }
                Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::UpToDate));
                let mut metadata = UpdateMetadata::load().unwrap_or_default();
                metadata.last_check = SystemTime::now();
                let _ = metadata.save();
                return UpdateCheckResult::NoUpdate;
            };
            let current = jcode_build_meta::version().to_string();

            Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Available {
                current: current.clone(),
                latest: latest.clone(),
            }));

            if auto_install {
                let progress_version = latest.clone();
                match install_prepared_update_blocking(&update, |progress| {
                    Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Downloading {
                        version: progress_version.clone(),
                        downloaded: progress.downloaded,
                        total: progress.total,
                    }));
                }) {
                    Ok(path) => {
                        Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Installed {
                            version: latest.clone(),
                        }));
                        UpdateCheckResult::UpdateInstalled {
                            version: latest,
                            path,
                        }
                    }
                    Err(e) => {
                        let msg = format!("Failed to install: {}", e);
                        Bus::global()
                            .publish(BusEvent::UpdateStatus(UpdateStatus::Error(msg.clone())));
                        UpdateCheckResult::Error(msg)
                    }
                }
            } else {
                let mut metadata = UpdateMetadata::load().unwrap_or_default();
                metadata.last_check = SystemTime::now();
                let _ = metadata.save();
                UpdateCheckResult::UpdateAvailable { current, latest }
            }
        }
        Err(e) => {
            let msg = short_update_error("update check failed", &e);
            if is_rate_limit_error(&msg) {
                // Throttling is not an update failure and there is nothing the
                // user needs to do, so keep it out of the UI. The backoff was
                // already persisted, so we stop retrying too.
                crate::logging::info(&msg);
                Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::UpToDate));
                return UpdateCheckResult::NoUpdate;
            }
            Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Error(msg.clone())));
            UpdateCheckResult::Error(msg)
        }
    }
}

fn repair_stale_shared_server_after_no_update() {
    match build::repair_stale_shared_server_channel() {
        Ok(build::SharedServerRepair::Repaired {
            previous,
            repaired_to,
        }) => {
            crate::logging::info(&format!(
                "update: repaired stale shared-server channel {:?} -> {} after no-op update check",
                previous, repaired_to
            ));
        }
        Ok(build::SharedServerRepair::AlreadyCurrent) => {}
        Err(error) => {
            crate::logging::warn(&format!(
                "update: failed to repair stale shared-server channel after no-op update check: {}",
                error
            ));
        }
    }
}
