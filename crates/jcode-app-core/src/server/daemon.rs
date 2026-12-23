// Purpose: Bind main and debug sockets, launch services and join accept tasks.
// Invariants: Respect socket ownership and shut down the companion loop when either listener exits.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/daemon.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-app-core/src/server/account_usage.rs
// ├── crates/jcode-app-core/src/server/initialization.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/runtime.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/inherited_children.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/scratch_maintenance.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/daemon.rs
// └── crates/jcode-app-core/src/server.rs
use super::*;

impl Server {
    /// Start the server (both main and debug sockets)
    pub async fn run(&self) -> Result<()> {
        // Pin the binary this server runs before a later install can repoint
        // the channel link it was started through (see running_server_binary).
        if let Some(binary) = super::util::running_server_binary() {
            crate::logging::info(&format!("Server binary: {}", binary.display()));
        }
        // Ensure socket directory exists (for named sockets like /run/user/1000/jcode/)
        if let Some(parent) = self.socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        #[cfg(unix)]
        let _daemon_lock = acquire_daemon_lock_for(&self.socket_path)?;

        // Reap zombies and stop orphaned MCP servers left by a previous image
        // of this PID (exec reload). Must run before this image spawns children.
        crate::inherited_children::start();

        if socket_has_live_listener(&self.socket_path).await {
            anyhow::bail!(
                "Refusing to replace active server socket at {}",
                self.socket_path.display()
            );
        }

        // Remove existing sockets (uses transport abstraction for cross-platform cleanup)
        crate::transport::remove_socket(&self.socket_path);
        crate::transport::remove_socket(&self.debug_socket_path);

        let main_listener = Listener::bind(&self.socket_path)?;
        let debug_listener = Listener::bind(&self.debug_socket_path)?;

        #[cfg(unix)]
        {
            // Server reload uses exec. Force the published listener fds to close
            // across exec so the replacement daemon can safely rebind them.
            mark_close_on_exec(&main_listener)?;
            mark_close_on_exec(&debug_listener)?;
        }

        // Preserve an in-flight reload marker for exec-based reloads owned by this
        // process, but clear stale markers from unrelated/stale processes.
        clear_reload_marker_if_stale_for_pid(
            std::process::id(),
            reload_marker_policy(&self.socket_path),
        );

        // Reclaim disk from stale agent scratch work (old cargo target dirs,
        // repo clones) and superseded binaries in builds/versions. This runs in
        // the long-lived daemon rather than at CLI startup, because short-lived
        // processes would claim the daily slot and exit mid-walk. Each pass is
        // rate limited machine-wide to once per day.
        let _ = std::thread::Builder::new()
            .name("jcode-disk-cleanup".to_string())
            .spawn(|| {
                loop {
                    crate::scratch_maintenance::prune_stale_scratch();
                    crate::build::prune_old_versions_on_idle();
                    std::thread::sleep(std::time::Duration::from_secs(6 * 60 * 60));
                }
            });
        match reload_recovery::collect_garbage() {
            Ok(stats) if stats.removed > 0 || stats.errors > 0 => {
                crate::logging::info(&format!(
                    "Reload recovery GC: removed={}, retained={}, errors={}",
                    stats.removed, stats.retained, stats.errors
                ));
            }
            Ok(_) => {}
            Err(error) => crate::logging::warn(&format!(
                "Reload recovery GC failed during startup: {error}"
            )),
        }

        // Sessions the previous process image owned are about to reconnect.
        // Parse the large ones in the background before their markers are
        // pruned, so resume skips the parse on the critical path.
        runtime_upgrade::prewarm_owned_sessions();
        let (pruned_active_pids, failed_active_pids) =
            crate::storage::prune_active_pids_owned_by(std::process::id());
        if pruned_active_pids + failed_active_pids > 0 {
            crate::logging::info(&format!(
                "Pruned {pruned_active_pids} stale active-pid marker(s); {failed_active_pids} could not be removed"
            ));
        }

        // Restrict socket files to owner-only so other local users cannot connect.
        let _ = crate::platform::set_permissions_owner_only(&self.socket_path);
        let _ = crate::platform::set_permissions_owner_only(&self.debug_socket_path);
        // chmod changes the socket's ctime, which is part of the startup hint
        // generation guard. Capture only after the listener is finalized.
        account_usage::initialize_startup_snapshot(&self.socket_path, &self.identity.id);

        // Set logging context for this server
        crate::logging::set_server(&self.identity.name);

        // Log server identity
        crate::logging::info(&format!(
            "Server {} starting ({})",
            self.identity.display_name(),
            self.identity.version
        ));
        crate::logging::info(&format!("Server listening on {:?}", self.socket_path));
        crate::logging::info(&format!("Debug socket on {:?}", self.debug_socket_path));

        let temporary_server_policy = lifecycle::temporary_server_policy_from_env();
        if let Some(policy) = temporary_server_policy.as_ref() {
            crate::logging::info(&format!(
                "Temporary server lifecycle enabled: owner_pid={:?}, idle_timeout_secs={}",
                policy.owner_pid, policy.idle_timeout_secs
            ));
            let _ = lifecycle::write_temporary_metadata(
                &self.socket_path,
                &self.debug_socket_path,
                policy,
            );
        }

        let server_start_time = Instant::now();

        self.spawn_background_tasks(server_start_time, temporary_server_policy);
        let (runtime, main_handle, debug_handle) = self
            .finish_startup_after_bind(main_listener, debug_listener, server_start_time)
            .await;

        // If either listener exits unexpectedly, stop accepting work and wait
        // for every owned connection task before returning. The normal daemon
        // path runs until process shutdown or exec-based reload.
        let mut main_handle = main_handle;
        let mut debug_handle = debug_handle;
        tokio::select! {
            result = &mut main_handle => {
                if let Err(error) = result {
                    crate::logging::error(&format!("Main accept loop failed: {error}"));
                }
                runtime.shutdown().await;
                let _ = debug_handle.await;
            }
            result = &mut debug_handle => {
                if let Err(error) = result {
                    crate::logging::error(&format!("Debug accept loop failed: {error}"));
                }
                runtime.shutdown().await;
                let _ = main_handle.await;
            }
        }
        Ok(())
    }
}
