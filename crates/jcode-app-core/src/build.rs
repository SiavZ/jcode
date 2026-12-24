// Purpose: Expose build and activation operations and filter self-development release candidates.
// Invariants: Exclude resumed debug sessions even after the test environment disappears.
// Outbound module/file tree:
// crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-build-support/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/server/debug_command_exec/diagnostics.rs
// ├── crates/jcode-app-core/src/server/debug_testers.rs
// ├── crates/jcode-app-core/src/server/newest_reload_candidate_integration_tests.rs
// ├── crates/jcode-app-core/src/server/reload_exec_target.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-app-core/src/tool/bash_environment.rs
// ├── crates/jcode-app-core/src/tool/bridge_reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_execution.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_lock.rs
// ├── crates/jcode-app-core/src/tool/selfdev/build_queue.rs
// ├── crates/jcode-app-core/src/tool/selfdev/logs.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_manifest_tests.rs
// ├── crates/jcode-app-core/src/tool/selfdev/reload_target.rs
// ├── crates/jcode-app-core/src/tool/selfdev/session_support.rs
// ├── crates/jcode-app-core/src/tool/selfdev/setup.rs
// ├── crates/jcode-app-core/src/tool/selfdev/status.rs
// ├── crates/jcode-app-core/src/tool/selfdev/tests.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-app-core/src/update/checks.rs
// ├── crates/jcode-app-core/src/update/install.rs
// ├── crates/jcode-app-core/src/update_dev_guard.rs
// ├── crates/jcode-app-core/src/update_tests.rs
// ├── crates/jcode-tui/src/tui/app/binary_watch.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds/migration.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/runtime_reload.rs
// ├── crates/jcode-tui/src/tui/app/tests/release_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/startup_update_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
// ├── crates/jcode-tui/src/tui/app/update_rehearsal.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// ├── src/cli/commands/report_info.rs
// ├── src/cli/commands/server_control.rs
// ├── src/cli/dispatch.rs
// ├── src/cli/dispatch/default_launch.rs
// ├── src/cli/dispatch/server_lifecycle/spawn.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/hot_exec/install_update.rs
// ├── src/cli/hot_exec/source_update.rs
// ├── src/cli/startup/update_check.rs
// └── src/cli/tui_launch/session_picker.rs
pub use jcode_build_support::{
    AuthGateFailed, BinaryChoice, BinaryVersionReport, BuildInfo, BuildManifest, CanaryStatus,
    CrashInfo, DEFAULT_KEEP_VERSIONS, DevBinarySourceMetadata, KEEP_VERSIONS_ENV, MigrationContext,
    PendingActivation, PreparedBuildChannel, PruneReport, PublishedBuild, SELFDEV_CARGO_PROFILE,
    SelfDevBuildCommand, SelfDevBuildTarget, SharedServerRepair, SourceState,
    advance_shared_server_if_tracking_stable, binary_name, binary_stem, build_log_path,
    build_progress_path, builds_dir, canary_binary_path, clear_build_progress,
    clear_migration_context, client_update_candidate, complete_pending_activation_for_session,
    current_binary_build_time_string, current_binary_built_at, current_binary_path,
    current_build_info, current_git_diff, current_git_hash, current_git_hash_full,
    current_source_state, current_version_file, ensure_source_state_matches, find_dev_binary,
    find_repo_in_ancestors, get_commit_message, get_repo_dir, install_binary_at_version,
    install_local_release, install_version, is_dynamic_loader_path, is_jcode_repo,
    is_working_tree_dirty, keep_versions_setting, launcher_binary_path, launcher_dir,
    load_migration_context, manifest_path, migration_context_path, preferred_reload_candidate,
    promote_version_to_shared_server, prune_old_versions, prune_old_versions_after_install,
    prune_old_versions_on_idle, publish_local_current_build,
    publish_local_current_build_for_source, publish_prepared_build, read_build_progress,
    read_current_version, read_shared_server_version, read_stable_version, release_binary_path,
    repair_stale_shared_server_channel, repo_build_version, repo_scope_key, resolve_binary_payload,
    rollback_pending_activation_for_session, run_auth_regression_gate_for_source,
    run_prune_builds_command, run_selfdev_build, save_migration_context, selfdev_binary_path,
    selfdev_build_command, selfdev_build_command_for_target, shared_server_binary_path,
    shared_server_tracks_stable, shared_server_update_candidate, shared_server_version_file,
    smoke_test_binary, smoke_test_server_binary, stable_binary_path, stable_version_file,
    update_canary_symlink, update_current_symlink, update_launcher_symlink_to_current,
    update_launcher_symlink_to_stable, update_shared_server_symlink, update_stable_symlink,
    version_binary_path, version_matches_installed_channel, worktree_scope_key,
    write_build_progress, write_current_dev_binary_source_metadata,
    write_dev_binary_source_metadata,
};
pub use jcode_build_support::{
    LinuxReleaseStatus, SelfDevRelease, dispatch_linux_prerelease, is_selfdev_test_session,
    linux_prerelease_candidate, linux_release_status_path, read_linux_release_status,
    read_linux_release_status_from,
};

pub fn selfdev_release_candidate<'a>(
    repo: &'a std::path::Path,
    source: &'a SourceState,
    session_id: &str,
) -> Option<SelfDevRelease<'a>> {
    // A resumed debug session can outlive the process that set JCODE_TEST_SESSION.
    SelfDevRelease::candidate(repo, source).filter(|_| {
        !crate::session::Session::load_startup_stub(session_id).is_ok_and(|s| s.is_debug)
    })
}
