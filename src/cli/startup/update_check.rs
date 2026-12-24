// Purpose: Decide when a launch checks for updates and install or announce the result.
// Invariants: Server, SSH, API bridge, quiet and resume launches never check.
// Outbound module/file tree:
// src/cli/startup/update_check.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// ├── src/cli/args.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/startup/tests.rs
// └── src/cli/terminal.rs
use std::process::Command as ProcessCommand;

use crate::cli::args::{Args, Command};
use crate::cli::{hot_exec, terminal};
use crate::{build, logging, update};

pub(super) fn spawn_background_update_check(args: &Args) {
    let check_updates = should_spawn_background_update_check(args);
    let auto_update = should_auto_install_update(args);

    if !check_updates {
        return;
    }

    if update::is_release_build() {
        std::thread::spawn(move || {
            use crate::bus::{Bus, BusEvent, ClientMaintenanceAction, SessionUpdateStatus};
            match update::check_and_maybe_update(auto_update) {
                update::UpdateCheckResult::UpdateAvailable {
                    current, latest, ..
                } => {
                    logging::info(&format!("Update available: {} -> {}", current, latest));
                }
                update::UpdateCheckResult::UpdateInstalled { version, path } => {
                    // When an interactive TUI session is running, hand the switch
                    // to the app's graceful reload path (saves the input line,
                    // waits for the current turn, resumes the session) instead of
                    // exec-ing over the live UI, which visibly resets the screen.
                    if let Some(session_id) = terminal::get_current_session() {
                        logging::info(&format!(
                            "Updated to {}. Requesting graceful session reload...",
                            version
                        ));
                        Bus::global().publish(BusEvent::SessionUpdateStatus(
                            SessionUpdateStatus::ReadyToReload {
                                session_id,
                                action: ClientMaintenanceAction::Update,
                                version,
                            },
                        ));
                        return;
                    }
                    logging::info(&format!("Updated to {}. Restarting...", version));
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let args: Vec<String> = std::env::args().skip(1).collect();
                    let exec_path = build::client_update_candidate(false)
                        .map(|(p, _)| p)
                        .unwrap_or(path);
                    let err = crate::platform::replace_process(
                        // Before the user's arguments: after a `--` it would
                        // be read as one of them.
                        ProcessCommand::new(&exec_path)
                            .arg("--no-update")
                            .args(&args),
                    );
                    eprintln!("Failed to exec new binary: {}", err);
                }
                update::UpdateCheckResult::Error(e) => {
                    logging::info(&format!("Update check failed: {}", e));
                }
                update::UpdateCheckResult::NoUpdate => {}
            }
        });
    } else {
        std::thread::spawn(move || {
            use crate::bus::{Bus, BusEvent, UpdateStatus};

            let start = std::time::Instant::now();
            Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Checking));
            let status = source_update_check_status(hot_exec::check_for_updates());
            if matches!(status, UpdateStatus::Available { .. }) {
                // A checkout with local commits can never fast-forward, so the
                // pull below would always fail and surface a noisy "Update
                // diverged. Press Ctrl+Y..." card in every new session.
                // Developers with local work expect divergence; log it once
                // and stay quiet in the UI (no Available/Error cards).
                if hot_exec::local_commits_ahead_of_upstream() == Some(true) {
                    logging::info(
                        "Auto-update skipped: local commits are ahead of upstream (diverged). \
                         Merge or rebase manually when ready.",
                    );
                    Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::UpToDate));
                } else {
                    Bus::global().publish(BusEvent::UpdateStatus(status));
                    if auto_update {
                        logging::info("Update available - auto-updating...");
                        Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Installing {
                            version: "latest source".to_string(),
                        }));
                        if let Err(e) = hot_exec::run_auto_update() {
                            Bus::global().publish(BusEvent::UpdateStatus(UpdateStatus::Error(
                                e.to_string(),
                            )));
                            logging::error(&format!(
                                "Auto-update failed: {}. Continuing with current version.",
                                e
                            ));
                        }
                    } else {
                        logging::info(
                            "Update available! Run `jcode update` or `/reload` to update.",
                        );
                    }
                }
            } else {
                match &status {
                    UpdateStatus::Error(message) => logging::info(message),
                    UpdateStatus::Skipped { reason } => {
                        logging::info(&format!("Source update check skipped: {reason}"));
                    }
                    _ => {}
                }
                Bus::global().publish(BusEvent::UpdateStatus(status));
            }
            logging::info(&format!(
                "[TIMING] background_update_check: auto_update={}, total={}ms",
                auto_update,
                start.elapsed().as_millis()
            ));
        });
    }
}

fn source_update_check_status(result: anyhow::Result<Option<bool>>) -> crate::bus::UpdateStatus {
    use crate::bus::UpdateStatus;

    match result {
        Ok(Some(true)) => UpdateStatus::Available {
            current: jcode_build_meta::version().to_string(),
            latest: "latest source".to_string(),
        },
        Ok(Some(false)) => UpdateStatus::UpToDate,
        Ok(None) => UpdateStatus::Skipped {
            reason: "source checkout not found or has no upstream configured; \
                     set JCODE_REPO_DIR to a checkout with a tracking branch to enable source updates"
                .to_string(),
        },
        Err(error) => UpdateStatus::Error(format!("Source update check failed: {error:#}")),
    }
}

fn should_spawn_background_update_check(args: &Args) -> bool {
    should_spawn_background_update_check_with_config(
        args,
        crate::config::config().features.check_updates,
    )
}

fn should_spawn_background_update_check_with_config(args: &Args, check_updates: bool) -> bool {
    // An update can exec the client, breaking the bridge's live SDK streams.
    #[cfg(unix)]
    if matches!(args.command, Some(Command::ApiBridge { .. })) {
        return false;
    }
    check_updates
        && args.ssh.is_none()
        && !args.quiet
        && !args.no_update
        && !matches!(
            args.command,
            Some(Command::Update { .. })
                | Some(Command::PruneBuilds { .. })
                | Some(Command::PublishBuild(_))
                | Some(Command::Serve { .. })
                | Some(Command::Server { .. })
                | Some(Command::Acp)
        )
        && args.resume.is_none()
}

fn should_auto_install_update(args: &Args) -> bool {
    args.auto_update
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::startup::tests::parse_args;

    #[test]
    fn build_store_maintenance_never_starts_background_update_check() {
        for argv in [
            vec!["jcode", "prune-builds"],
            vec!["jcode", "prune-builds", "--keep", "0"],
            vec!["jcode", "prune-builds", "--dry-run"],
            vec![
                "jcode",
                "publish-build",
                "--source",
                "prepared",
                "--version",
                "test",
                "--launcher",
                "launcher",
                "--channel",
                "stable",
            ],
        ] {
            let args = parse_args(&argv);
            assert!(!should_spawn_background_update_check_with_config(
                &args, true
            ));
        }
        let args = parse_args(&["jcode"]);
        assert!(should_spawn_background_update_check_with_config(
            &args, true
        ));
    }

    #[test]
    fn source_update_check_preserves_git_error() {
        let crate::bus::UpdateStatus::Error(message) =
            source_update_check_status(Err(anyhow::anyhow!("git fetch: offline")))
        else {
            panic!("an indeterminate source comparison must report an error");
        };
        assert_eq!(message, "Source update check failed: git fetch: offline");
    }

    #[test]
    fn source_update_check_false_reports_up_to_date() {
        assert!(matches!(
            source_update_check_status(Ok(Some(false))),
            crate::bus::UpdateStatus::UpToDate
        ));
    }

    #[test]
    fn source_update_check_true_reports_available() {
        let crate::bus::UpdateStatus::Available { current, latest } =
            source_update_check_status(Ok(Some(true)))
        else {
            panic!("a source update must remain available");
        };
        assert_eq!(current, jcode_build_meta::version());
        assert_eq!(latest, "latest source");
    }

    #[test]
    fn source_update_check_missing_checkout_is_skipped() {
        let result = hot_exec::check_for_updates_in(None, || {
            panic!("missing checkouts must not fetch or claim the fetch slot")
        });
        let crate::bus::UpdateStatus::Skipped { reason } = source_update_check_status(result)
        else {
            panic!("missing source checkouts must skip the background update check");
        };
        assert!(reason.contains("source checkout not found"));
        assert!(reason.contains("JCODE_REPO_DIR"));
    }

    #[test]
    fn source_update_check_real_git_upstream_states() {
        let repo = tempfile::tempdir().expect("temporary source checkout");
        let git = |args: &[&str]| {
            let output = ProcessCommand::new("git")
                .args([
                    "-c",
                    "user.name=Update Test",
                    "-c",
                    "user.email=update-test@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .current_dir(repo.path())
                .output()
                .expect("run git fixture command");
            assert!(
                output.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-b", "source"]);
        git(&["commit", "--allow-empty", "-m", "initial"]);

        // A local branch without tracking is skipped before claiming a fetch slot.
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || {
            panic!("untracked checkouts must not fetch or claim the fetch slot")
        });
        assert_eq!(*result.as_ref().unwrap(), None);
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::Skipped { .. }
        ));

        // Local branches supply tracking controls without fetching or networking.
        git(&["branch", "upstream"]);
        git(&["branch", "--set-upstream-to=upstream", "source"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || false);
        assert_eq!(*result.as_ref().unwrap(), Some(false));
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::UpToDate
        ));

        git(&["checkout", "upstream"]);
        git(&["commit", "--allow-empty", "-m", "upstream update"]);
        git(&["checkout", "source"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || false);
        assert_eq!(*result.as_ref().unwrap(), Some(true));
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::Available { .. }
        ));

        // Local commits alone are not updates.
        git(&["checkout", "upstream"]);
        git(&["branch", "--set-upstream-to=source", "upstream"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || false);
        assert_eq!(result.unwrap(), Some(false));

        git(&["checkout", "--detach"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || {
            panic!("detached checkouts must not fetch")
        });
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::Skipped { .. }
        ));

        // A configured but missing upstream must still report an error.
        git(&["checkout", "source"]);
        git(&["branch", "-D", "upstream"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || false);
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::Error(_)
        ));

        // Network/fetch failures on tracked branches must not become skips.
        git(&["remote", "add", "origin", "./missing-remote"]);
        git(&["update-ref", "refs/remotes/origin/source", "HEAD"]);
        git(&["config", "branch.source.remote", "origin"]);
        git(&["config", "branch.source.merge", "refs/heads/source"]);
        let result = hot_exec::check_for_updates_in(Some(repo.path()), || true);
        let crate::bus::UpdateStatus::Error(message) = source_update_check_status(result) else {
            panic!("failed fetch must report an error");
        };
        assert!(message.contains("git fetch -q:"));
    }

    #[test]
    fn source_update_check_fetches_when_the_stamp_cannot_be_written() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        // The home directory does not exist, so the stamp write fails.
        let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", temp.path().join("missing"));
        assert!(hot_exec::claim_update_fetch_slot());
    }

    #[test]
    fn source_update_check_throttles_after_a_written_stamp() {
        let _lock = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", temp.path());
        assert!(hot_exec::claim_update_fetch_slot());
        assert!(!hot_exec::claim_update_fetch_slot());
    }

    #[test]
    fn source_update_check_invalid_checkout_reports_error() {
        let directory = tempfile::tempdir().unwrap();
        let result = hot_exec::check_for_updates_in(Some(directory.path()), || {
            panic!("invalid checkouts must not fetch")
        });
        assert!(matches!(
            source_update_check_status(result),
            crate::bus::UpdateStatus::Error(_)
        ));
    }

    #[test]
    fn auto_install_allowed_without_live_terminal() {
        let args = parse_args(&["jcode", "login"]);
        assert!(should_auto_install_update(&args));
    }

    #[test]
    fn auto_install_allowed_with_live_terminal_attached() {
        let args = parse_args(&["jcode", "login"]);
        assert!(should_auto_install_update(&args));
    }

    #[test]
    fn auto_install_respects_explicit_disable_even_without_terminal() {
        let mut args = parse_args(&["jcode", "login"]);
        args.auto_update = false;
        assert!(!should_auto_install_update(&args));
    }

    #[test]
    fn update_command_still_skips_background_check_before_auto_install_logic() {
        let args = parse_args(&["jcode", "update"]);
        assert!(matches!(args.command, Some(Command::Update { .. })));
        assert!(!should_spawn_background_update_check(&args));
        assert!(should_auto_install_update(&args));
    }

    #[cfg(unix)]
    #[test]
    fn api_bridge_skips_background_update_checks() {
        for argv in [
            &["jcode", "api-bridge"][..],
            &["jcode", "api-bridge", "--stdio"],
            &["jcode", "api", "--api-socket", "/tmp/bridge.sock"],
        ] {
            let args = parse_args(argv);
            assert!(matches!(args.command, Some(Command::ApiBridge { .. })));
            assert!(
                !should_spawn_background_update_check_with_config(&args, true),
                "{argv:?}"
            );
        }
    }

    #[test]
    fn config_can_permanently_disable_background_update_checks() {
        let args = parse_args(&["jcode", "login"]);
        assert!(should_spawn_background_update_check_with_config(
            &args, true
        ));
        assert!(!should_spawn_background_update_check_with_config(
            &args, false
        ));
    }
}
