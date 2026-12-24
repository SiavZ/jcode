// Purpose: Launch reload, credential, worker, ambient, memory and idle monitors.
// Invariants: Subscribe to the bus before producers start and keep temporary shutdown policy separate.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/bus_monitor.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/credential_watch.rs
// ├── crates/jcode-app-core/src/server/idle_hibernation.rs
// ├── crates/jcode-app-core/src/server/instance.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/lifecycle.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/memory_monitor.rs
// ├── crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server/power_activity.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/session_lifecycle.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_watchdog.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/server/worker_reaper.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/embedding.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/memory_agent.rs
// ├── crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/registry.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/daemon.rs
use super::*;

/// Idle timeout for the shared server when no clients are connected (5 minutes)
const IDLE_TIMEOUT_SECS: u64 = 300;

/// How often to check whether the embedding model can be unloaded. Keep this
/// comfortably below the default idle threshold so reclamation is prompt and
/// predictable rather than delayed by another full sampling interval.
const EMBEDDING_IDLE_CHECK_SECS: u64 = 10;

impl Server {
    pub(super) fn spawn_background_tasks(
        &self,
        server_start_time: Instant,
        temporary_server_policy: Option<lifecycle::TemporaryServerPolicy>,
    ) {
        // Register before any producer is spawned, not on the monitor's first
        // poll. Startup reconciliation and resumed awaits may publish at once.
        let monitor_receiver = Bus::global().subscribe_runtime();
        // Jev memory recall does not need a local embedding model. Optional
        // embedding consumers (such as semantic compaction) load it on demand.

        // Warm the lightweight session-search index after daemon startup. This
        // keeps the first agent `session_search` call from paying the cold
        // indexing cost while leaving exhaustive searches available on demand.
        if temporary_server_policy.is_none() {
            crate::tool::spawn_recent_index_warmup();
        }

        // Announce account swaps made outside this server (CLI switch, another
        // process, manual auth-file edit) so held turns resend promptly.
        credential_watch::spawn();

        // Reconcile background-task status files orphaned by a previous
        // process image (crash or exec-based reload). Non-detached tasks die
        // with their owning process but their status files still say Running,
        // which leaves phantom entries in `bg list` and blocks `bg wait`
        // until timeout. Detached tasks are untouched (they survive reloads
        // and reconcile via their real pid).
        tokio::spawn(async move {
            let reconciled = crate::background::global()
                .reconcile_orphaned_tasks_once()
                .await;
            if reconciled > 0 {
                crate::logging::info(&format!(
                    "Marked {} orphaned background task(s) from a previous server process as failed",
                    reconciled
                ));
            }
        });

        // Spawn reload monitor (event-driven via in-process channel).
        // In the unified server design, self-dev sessions share the main server,
        // so the shared server must always listen for reload signals.
        let signal_sessions = Arc::clone(&self.sessions);
        let signal_swarm_members = Arc::clone(&self.swarm_state.members);
        let signal_shutdown_signals = Arc::clone(&self.shutdown_signals);
        let signal_swarm_event_tx = self.swarm_event_tx.clone();
        tokio::spawn(async move {
            await_reload_signal(
                signal_sessions,
                signal_swarm_members,
                signal_shutdown_signals,
                signal_swarm_event_tx,
            )
            .await;
        });

        // On SIGTERM: log, unregister, let in-flight session saves finish, exit.
        #[cfg(unix)]
        {
            let sigterm_server_id = self.identity.id.clone();
            let sigterm_members = Arc::clone(&self.swarm_state.members);
            tokio::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                if let Ok(mut sigterm) = signal(SignalKind::terminate()) {
                    sigterm.recv().await;
                    let _ = crate::registry::unregister_server(&sigterm_server_id).await;
                    let relays_turns = reload::hosted_daemon();
                    lifecycle::exit_on_sigterm(sigterm_members, relays_turns).await;
                }
            });
        }

        // Spawn the bus monitor for swarm coordination
        let monitor_file_touch = self.file_touch.clone();
        let monitor_swarm_members = Arc::clone(&self.swarm_state.members);
        let monitor_swarms_by_id = Arc::clone(&self.swarm_state.swarms_by_id);
        let monitor_swarm_plans = Arc::clone(&self.swarm_state.plans);
        let monitor_swarm_coordinators = Arc::clone(&self.swarm_state.coordinators);
        let monitor_shared_context = Arc::clone(&self.shared_context);
        let monitor_sessions = Arc::clone(&self.sessions);
        let monitor_soft_interrupt_queues = Arc::clone(&self.soft_interrupt_queues);
        let monitor_event_history = Arc::clone(&self.event_history);
        let monitor_event_counter = Arc::clone(&self.event_counter);
        let monitor_swarm_event_tx = self.swarm_event_tx.clone();
        tokio::spawn(async move {
            Self::monitor_bus(
                monitor_receiver,
                monitor_file_touch,
                monitor_swarm_members,
                monitor_swarms_by_id,
                monitor_swarm_plans,
                monitor_swarm_coordinators,
                monitor_shared_context,
                monitor_sessions,
                monitor_soft_interrupt_queues,
                monitor_event_history,
                monitor_event_counter,
                monitor_swarm_event_tx,
            )
            .await;
        });

        // Resume any background `swarm await_members` watchers that were active
        // before this (re)start. Their results are delivered via notify/wake, so
        // they can pick up transparently without the agent rerunning the wait.
        {
            let resume_swarm_members = Arc::clone(&self.swarm_state.members);
            let resume_swarms_by_id = Arc::clone(&self.swarm_state.swarms_by_id);
            let resume_swarm_event_tx = self.swarm_event_tx.clone();
            let resume_await_runtime = self.await_members_runtime.clone();
            tokio::spawn(async move {
                comm_await::resume_background_awaits(
                    &resume_swarm_members,
                    &resume_swarms_by_id,
                    &resume_swarm_event_tx,
                    &resume_await_runtime,
                )
                .await;
            });
        }

        let stale_swarm_members = Arc::clone(&self.swarm_state.members);
        let stale_swarms_by_id = Arc::clone(&self.swarm_state.swarms_by_id);
        let stale_swarm_plans = Arc::clone(&self.swarm_state.plans);
        let stale_swarm_coordinators = Arc::clone(&self.swarm_state.coordinators);
        tokio::spawn(async move {
            let mut interval =
                tokio::time::interval(crate::server::swarm::swarm_task_sweep_interval());
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                refresh_swarm_task_staleness(
                    &stale_swarm_members,
                    &stale_swarms_by_id,
                    &stale_swarm_plans,
                    &stale_swarm_coordinators,
                )
                .await;
            }
        });

        tokio::spawn(swarm::monitor_wait_status(
            Arc::clone(&self.swarm_state.members),
            Arc::clone(&self.swarm_state.swarms_by_id),
        ));

        // Stalled-worker watchdog (#1703): flag running workers that went
        // silent with no tool in flight and notify their owner once.
        if let Some(stall_after) = swarm_watchdog::stall_after() {
            let wd_swarm_members = Arc::clone(&self.swarm_state.members);
            let wd_swarm_coordinators = Arc::clone(&self.swarm_state.coordinators);
            let wd_sessions = Arc::clone(&self.sessions);
            let wd_soft_interrupt_queues = Arc::clone(&self.soft_interrupt_queues);
            tokio::spawn(async move {
                let mut interval =
                    tokio::time::interval(swarm_watchdog::sweep_interval(stall_after));
                interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                loop {
                    interval.tick().await;
                    swarm_watchdog::sweep_stalled_workers(
                        &wd_swarm_members,
                        &wd_swarm_coordinators,
                        &wd_sessions,
                        &wd_soft_interrupt_queues,
                    )
                    .await;
                }
            });
        }

        let gc_sessions = Arc::clone(&self.sessions);
        let gc_swarm_state = self.swarm_state.clone();
        let gc_channel_subscriptions = Arc::clone(&self.channel_subscriptions);
        let gc_channel_subscriptions_by_session =
            Arc::clone(&self.channel_subscriptions_by_session);
        let gc_soft_interrupt_queues = Arc::clone(&self.soft_interrupt_queues);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(swarm::swarm_terminal_member_gc_interval());
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                prune_expired_terminal_swarm_members(
                    &gc_sessions,
                    &gc_swarm_state,
                    &gc_channel_subscriptions,
                    &gc_channel_subscriptions_by_session,
                )
                .await;
                // Backstop for coordinator cleanup: close finished spawned
                // workers that have been idle past the reap window so they do
                // not accumulate one leaked client process each.
                reap_idle_spawned_workers(
                    &gc_sessions,
                    &gc_swarm_state,
                    &gc_channel_subscriptions,
                    &gc_channel_subscriptions_by_session,
                    &gc_soft_interrupt_queues,
                )
                .await;
            }
        });

        // Keep the machine awake while any session is actively streaming/processing.
        // This watches the same "running" member signal Waybar surfaces as
        // "N streaming" and toggles a best-effort OS power inhibitor accordingly.
        Self::spawn_power_inhibitor(Arc::clone(&self.swarm_state.members));

        // Unlike the no-client shutdown timer this also reclaims derived
        // transcript allocations while a connected TUI is idle. It never
        // suspends the scheduler or replaces the live Agent/session.
        idle_hibernation::spawn(
            Arc::clone(&self.sessions),
            Arc::clone(&self.swarm_state.members),
        );

        // Upload transcripts for the iOS app when the user enabled mobile sync.
        crate::mobile_sync::spawn_background_sync();
        // On Jcode Cloud machines, run sessions the phone starts or continues.
        crate::mobile_runner::spawn_cloud_runner();
        // On the user's own computer, take messages the phone sends to
        // sessions running here (only while mobile sync is enabled).
        mobile_local::spawn(mobile_local::DaemonSessions {
            provider: Arc::clone(&self.provider),
            mcp_pool: Arc::clone(&self.mcp_pool),
            sessions: Arc::clone(&self.sessions),
            soft_interrupt_queues: Arc::clone(&self.soft_interrupt_queues),
            swarm: live_turn::LiveTurnSwarmContext::new(
                &self.swarm_state.members,
                &self.swarm_state.swarms_by_id,
                &self.event_history,
                &self.event_counter,
                &self.swarm_event_tx,
            ),
        });
        Self::spawn_cloud_activity_keepalive(Arc::clone(&self.swarm_state.members));

        // Initialize the memory agent early so it's ready for all sessions
        if crate::config::config().features.memory {
            tokio::spawn(async {
                let _ = crate::memory_agent::init().await;
            });
        }

        // Spawn the background ambient/schedule loop.
        if let Some(ref runner) = self.ambient_runner {
            let ambient_handle = runner.clone();
            let ambient_provider = Arc::clone(&self.provider);
            crate::logging::info("Starting ambient/schedule background loop");
            tokio::spawn(async move {
                ambient_handle.run_loop(ambient_provider).await;
            });
        }

        // Spawn the Jade cloud relay listener independently of ambient mode. The
        // worker is strictly opt-in and requires an explicit API base, token,
        // session id, and reply-enabled flag before it makes any outbound calls.
        jade_relay::spawn_if_configured(
            &crate::config::config().safety,
            Arc::clone(&self.sessions),
            Arc::clone(&self.soft_interrupt_queues),
            Arc::clone(&self.shutdown_signals),
            Arc::clone(&self.swarm_state.members),
        );

        // Spawn embedding idle monitor so the model can be unloaded when this
        // server has been quiet for a while.
        let embedding_idle_secs = embedding_idle_unload_secs();
        tokio::spawn(async move {
            let idle_for = std::time::Duration::from_secs(embedding_idle_secs);
            let mut interval =
                tokio::time::interval(std::time::Duration::from_secs(EMBEDDING_IDLE_CHECK_SECS));
            loop {
                interval.tick().await;
                let unloaded = crate::embedding::maybe_unload_if_idle(idle_for);
                if unloaded {
                    let stats = crate::embedding::stats();
                    crate::logging::info(&format!(
                        "Embedding idle monitor: model unloaded (loads={}, unloads={}, calls={}, avg_ms={})",
                        stats.load_count,
                        stats.unload_count,
                        stats.embed_calls,
                        stats
                            .avg_embed_ms
                            .map(|v| format!("{:.1}", v))
                            .unwrap_or_else(|| "n/a".to_string())
                    ));
                }
            }
        });

        // Spawn the retained-heap watchdog: glibc/jemalloc keep freed pages
        // inside arenas, and the event-driven trim hooks (turn completion,
        // history load) rarely fire on a server hosting mostly-idle sessions.
        // Periodically check the allocator's freed-but-retained byte count and
        // trim when it crosses the threshold, returning the pages to the OS.
        let temporary = temporary_server_policy.is_some();
        if let Some(policy) = heap_retention_policy(temporary) {
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(policy.check_interval);
                if temporary {
                    // The immediate first tick sees startup overhead, not freed
                    // heap. Don't spend the debounce before cold sync finishes.
                    interval.reset();
                    // Don't burst through missed checks on a busy, smaller pool.
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                }
                loop {
                    interval.tick().await;
                    crate::process_memory::release_retained_heap_if_excessive(
                        "server_retention_watchdog",
                        policy.threshold_bytes,
                        policy.debounce,
                    );
                }
            });
        }

        self.spawn_memory_monitor(server_start_time);

        if let Some(policy) = temporary_server_policy {
            lifecycle::spawn_temporary_lifecycle_monitor(
                Arc::clone(&self.client_count),
                Arc::clone(&self.sessions),
                self.swarm_state.clone(),
                self.socket_path.clone(),
                self.debug_socket_path.clone(),
                self.identity.id.clone(),
                policy,
            );
        } else if debug_control_allowed() {
            crate::logging::info("Debug control enabled; idle timeout monitor disabled.");
        } else {
            let idle_client_count = Arc::clone(&self.client_count);
            let idle_sessions = Arc::clone(&self.sessions);
            let idle_swarm_state = self.swarm_state.clone();
            let idle_server_id = self.identity.id.clone();
            tokio::spawn(async move {
                let mut idle_since: Option<std::time::Instant> = None;
                let mut check_interval = tokio::time::interval(std::time::Duration::from_secs(10));

                loop {
                    check_interval.tick().await;

                    let count = *idle_client_count.read().await;
                    let has_live_headless_worker =
                        has_live_headless_worker(&idle_sessions, &idle_swarm_state).await;

                    if idle_monitor_should_start(count, has_live_headless_worker) {
                        // No clients connected
                        if idle_since.is_none() {
                            idle_since = Some(std::time::Instant::now());
                            crate::logging::info(&format!(
                                "No clients connected. Server will exit after {} minutes of idle.",
                                IDLE_TIMEOUT_SECS / 60
                            ));
                        }

                        if let Some(since) = idle_since {
                            let idle_duration = since.elapsed().as_secs();
                            if idle_duration >= IDLE_TIMEOUT_SECS {
                                crate::logging::info(&format!(
                                    "Server idle for {} minutes with no clients. Shutting down.",
                                    idle_duration / 60
                                ));
                                let _ = crate::registry::unregister_server(&idle_server_id).await;
                                std::process::exit(EXIT_IDLE_TIMEOUT);
                            }
                        }
                    } else {
                        // Clients connected - reset idle timer
                        if idle_since.is_some() {
                            crate::logging::info("Client connected. Idle timer cancelled.");
                        }
                        idle_since = None;
                    }
                }
            });
        }
    }

    /// Whether at least one session is currently in the "running" state, i.e.
    /// actively streaming/processing a turn. This is the same signal that drives
    /// the Waybar "N streaming" indicator.
    pub(super) async fn any_session_streaming(
        swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) -> bool {
        let members = swarm_members.read().await;
        members.values().any(|member| member.status == "running")
    }
}
