// Purpose: Track retry budgets and wait for connectivity changes or cancellation.
// Invariants: Require a verified transition for restoration and reset the online budget after recovery.
// Outbound module/file tree:
// crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/network_retry/changes.rs
// ├── crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-app-core/src/network_retry/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: connectivity probes [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/compaction/recovery.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/receive.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_blocking.rs
// ├── crates/jcode-app-core/src/agent/turn_network_recovery_mpsc.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/receive.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/network_disconnect_recovery/replay_guard.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/network_retry/tests.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/serverless_client_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/native_transport.rs
// ├── crates/jcode-app-core/src/serverless_runtime/worker_inference.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/worker_part_01.rs
// ├── crates/jcode-tui/src/tui/app/commands_auto_poke_errors.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/retry.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/usage_snapshot_corrections/attempt_retries.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// ├── crates/jcode-tui/src/tui/app/turn/execute.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// └── crates/jcode-tui/src/tui/app/turn_recovery_tests.rs
use std::future::Future;
use std::time::Duration;
use tokio::time::sleep;

mod changes;
pub use changes::NetworkChanges;

/// ConnectionPhase prefix emitted by the server/agent when paused waiting for
/// network connectivity to return. Clients parse this via
/// `parse_waiting_for_network_connection_phase` to render the waiting status and
/// exempt the turn from client-side stall cancellation.
pub const WAITING_FOR_NETWORK_PHASE_PREFIX: &str = "waiting for network";

/// Maximum consecutive network-error retries allowed when our connectivity
/// probes indicate the machine is already online (e.g. brief Wi-Fi roam, stale
/// pooled socket, or a provider-specific outage). Offline waits do not consume
/// this budget and reset it once connectivity returns.
pub const MAX_ONLINE_NETWORK_RETRIES: u32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkWaitPlan {
    pub reason: String,
    pub listener_summary: String,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkRecoveryTracker {
    online_retries: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkRecoveryOutcome {
    /// Connectivity was lost, we waited until it came back online, and the
    /// caller should retry the request.
    RestoredAfterOffline,
    /// Connectivity appears online (e.g. brief Wi-Fi roam, stale pooled socket,
    /// or network already recovered while the request was failing). Caller
    /// should retry after the short backoff (`attempt` of `max`).
    RetryingWhileOnline { attempt: u32, max: u32 },
    /// Connectivity stayed online and we exhausted `MAX_ONLINE_NETWORK_RETRIES`
    /// consecutive retries against this endpoint. Give up and surface the error.
    OnlineRetryBudgetExhausted { max: u32 },
    /// Cancelled while waiting for connectivity or backoff.
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkWaitNotice {
    /// Connectivity probe reported offline; waiting until online.
    Offline { listener_summary: String },
    /// Connectivity probe reported online; retrying after a brief backoff.
    OnlineRetry {
        attempt: u32,
        max: u32,
        delay_secs: u64,
    },
}

pub fn waiting_for_network_connection_phase(listener_summary: &str) -> String {
    format!("{WAITING_FOR_NETWORK_PHASE_PREFIX}: {listener_summary}")
}

pub fn parse_waiting_for_network_connection_phase(phase: &str) -> Option<String> {
    if phase == WAITING_FOR_NETWORK_PHASE_PREFIX {
        return Some(wait_plan().listener_summary);
    }
    phase
        .strip_prefix(&format!("{WAITING_FOR_NETWORK_PHASE_PREFIX}: "))
        .map(|listener| listener.to_string())
}

mod classification;
pub use classification::*;

#[cfg(test)]
pub mod test_hooks {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    pub type ProbeFn = Arc<dyn Fn() -> bool + Send + Sync>;
    pub type WaitFn =
        Arc<dyn Fn(Duration) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

    #[derive(Clone)]
    pub struct TestNetworkHooks {
        pub probe: ProbeFn,
        pub wait: WaitFn,
        pub online_backoff: Duration,
    }

    impl TestNetworkHooks {
        pub fn from_probe_sequence(sequence: Vec<bool>) -> Self {
            let state = Arc::new(Mutex::new((sequence, 0usize)));
            let probe: ProbeFn = Arc::new(move || {
                let mut guard = state.lock().expect("test network probe mutex poisoned");
                let (seq, idx) = &mut *guard;
                let value = seq
                    .get(*idx)
                    .copied()
                    .unwrap_or_else(|| seq.last().copied().unwrap_or(true));
                if *idx + 1 < seq.len() {
                    *idx += 1;
                }
                value
            });
            let wait: WaitFn = Arc::new(|_| Box::pin(async { true }));
            Self {
                probe,
                wait,
                online_backoff: Duration::from_millis(1),
            }
        }
    }

    tokio::task_local! {
        pub(super) static ACTIVE_TEST_HOOKS: TestNetworkHooks;
    }

    pub async fn with_test_network_hooks<F, T>(hooks: TestNetworkHooks, fut: F) -> T
    where
        F: Future<Output = T>,
    {
        ACTIVE_TEST_HOOKS.scope(hooks, fut).await
    }

    pub(super) fn current_hooks() -> Option<TestNetworkHooks> {
        ACTIVE_TEST_HOOKS.try_with(Clone::clone).ok()
    }
}

pub fn wait_plan() -> NetworkWaitPlan {
    #[cfg(target_os = "linux")]
    {
        NetworkWaitPlan {
            reason: "stream interrupted by a likely network disconnect".to_string(),
            listener_summary:
                "listening for Linux netlink changes via `ip monitor`; also verifying with reconnect probes"
                    .to_string(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        NetworkWaitPlan {
            reason: "stream interrupted by a likely network disconnect".to_string(),
            listener_summary:
                "listening for macOS route/interface changes via `route -n monitor`; also verifying with reconnect probes"
                    .to_string(),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        NetworkWaitPlan {
            reason: "stream interrupted by a likely network disconnect".to_string(),
            listener_summary: "waiting with lightweight reconnect probes".to_string(),
        }
    }
}

impl NetworkRecoveryTracker {
    pub fn new() -> Self {
        Self { online_retries: 0 }
    }

    /// Call after an API request succeeds so future steps in the same turn get
    /// a fresh online retry budget.
    pub fn record_success(&mut self) {
        self.online_retries = 0;
    }

    /// Wait for network recovery after a network-classified error, supporting
    /// cancellation via `cancel_fut` and periodic keepalive notifications via
    /// `on_keepalive` (every `keepalive_interval`).
    ///
    /// - If connectivity probes report offline: emits `NetworkWaitNotice::Offline`
    ///   and waits until connectivity returns (without consuming the online retry
    ///   budget; resets the online retry budget when back online).
    /// - If connectivity probes report online: allows up to
    ///   `MAX_ONLINE_NETWORK_RETRIES` consecutive retries with short backoff
    ///   (`1s`, `2s`, `4s`) to ride out brief Wi-Fi roams or stale pooled sockets
    ///   before returning `OnlineRetryBudgetExhausted`.
    /// - When `offline_only` is true (e.g. an ambiguous empty EOF with no error
    ///   string), returns `OnlineRetryBudgetExhausted` immediately if we appear
    ///   online instead of retrying.
    pub async fn wait_for_recovery<CF, NF, KF>(
        &mut self,
        offline_only: bool,
        mut cancel_fut: CF,
        mut on_notice: NF,
        keepalive_interval: Duration,
        mut on_keepalive: KF,
    ) -> NetworkRecoveryOutcome
    where
        CF: Future<Output = ()> + Unpin,
        NF: FnMut(NetworkWaitNotice),
        KF: FnMut(),
    {
        #[cfg(test)]
        let test_hooks = match test_hooks::current_hooks() {
            Some(hooks) => hooks,
            None => {
                // In unit tests that do not install test network hooks, never
                // make live outbound probes or sleep on mock provider errors.
                return NetworkRecoveryOutcome::OnlineRetryBudgetExhausted {
                    max: MAX_ONLINE_NETWORK_RETRIES,
                };
            }
        };

        let initially_online = {
            #[cfg(test)]
            {
                (test_hooks.probe)()
            }
            #[cfg(not(test))]
            {
                tokio::select! {
                    biased;
                    _ = &mut cancel_fut => return NetworkRecoveryOutcome::Cancelled,
                    online = probe_connectivity() => online,
                }
            }
        };

        if !initially_online {
            let plan = wait_plan();
            on_notice(NetworkWaitNotice::Offline {
                listener_summary: plan.listener_summary,
            });

            let mut delay = Duration::from_secs(1);
            let mut keepalive = tokio::time::interval_at(
                tokio::time::Instant::now() + keepalive_interval,
                keepalive_interval,
            );
            keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            let mut changes = NetworkChanges::new();
            loop {
                let wait_fut = changes.wait(delay);
                tokio::pin!(wait_fut);
                let changed_early = loop {
                    tokio::select! {
                        biased;
                        _ = &mut cancel_fut => return NetworkRecoveryOutcome::Cancelled,
                        _ = keepalive.tick() => on_keepalive(),
                        changed = &mut wait_fut => break changed,
                    }
                };

                let online_now = {
                    #[cfg(test)]
                    {
                        (test_hooks.probe)()
                    }
                    #[cfg(not(test))]
                    {
                        tokio::select! {
                            biased;
                            _ = &mut cancel_fut => return NetworkRecoveryOutcome::Cancelled,
                            online = probe_connectivity() => online,
                        }
                    }
                };

                if online_now {
                    self.online_retries = 0;
                    return NetworkRecoveryOutcome::RestoredAfterOffline;
                }

                // If an OS interface/route event woke us early (e.g. Wi-Fi link
                // up before DHCP/DNS finished), reset backoff to 1s so we
                // notice connectivity as soon as DNS settles instead of waiting
                // 30s.
                if changed_early {
                    delay = Duration::from_secs(1);
                } else {
                    delay = (delay * 2).min(Duration::from_secs(30));
                }
            }
        }

        if offline_only {
            return NetworkRecoveryOutcome::OnlineRetryBudgetExhausted {
                max: MAX_ONLINE_NETWORK_RETRIES,
            };
        }

        if self.online_retries >= MAX_ONLINE_NETWORK_RETRIES {
            return NetworkRecoveryOutcome::OnlineRetryBudgetExhausted {
                max: MAX_ONLINE_NETWORK_RETRIES,
            };
        }

        self.online_retries += 1;
        let attempt = self.online_retries;
        let backoff_secs = 1u64 << (attempt - 1); // 1s, 2s, 4s
        on_notice(NetworkWaitNotice::OnlineRetry {
            attempt,
            max: MAX_ONLINE_NETWORK_RETRIES,
            delay_secs: backoff_secs,
        });

        #[cfg(test)]
        let sleep_dur = test_hooks.online_backoff;
        #[cfg(not(test))]
        let sleep_dur = Duration::from_secs(backoff_secs);

        let sleeper = sleep(sleep_dur);
        tokio::pin!(sleeper);
        let mut keepalive = tokio::time::interval_at(
            tokio::time::Instant::now() + keepalive_interval,
            keepalive_interval,
        );
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                biased;
                _ = &mut cancel_fut => return NetworkRecoveryOutcome::Cancelled,
                _ = keepalive.tick() => {
                    on_keepalive();
                }
                _ = &mut sleeper => {
                    return NetworkRecoveryOutcome::RetryingWhileOnline {
                        attempt,
                        max: MAX_ONLINE_NETWORK_RETRIES,
                    };
                }
            }
        }
    }
}

pub async fn wait_until_probably_online() {
    wait_until_online_with(false, probe_connectivity).await;
}

/// A reachable internet probe on the first attempt is not a restoration:
/// a provider-only failure must keep its original backoff.
pub async fn wait_for_connectivity_restoration() {
    wait_until_online_with(true, probe_connectivity).await;
}

async fn wait_until_online_with<P>(require_transition: bool, mut probe: impl FnMut() -> P)
where
    P: std::future::Future<Output = bool>,
{
    let mut changes = NetworkChanges::new();
    let mut delay = Duration::from_secs(1);
    if probe().await {
        if require_transition {
            std::future::pending::<()>().await;
        }
        return;
    }
    loop {
        let changed = changes.wait(delay).await;
        if probe().await {
            return;
        }
        delay = if changed {
            Duration::from_secs(1)
        } else {
            (delay * 2).min(Duration::from_secs(30))
        };
    }
}

pub async fn is_probably_online() -> bool {
    probe_connectivity().await
}

async fn probe_connectivity() -> bool {
    let client = jcode_provider_core::shared_http_client();
    let endpoints = [
        "https://www.gstatic.com/generate_204",
        "https://cp.cloudflare.com/generate_204",
    ];
    for endpoint in endpoints {
        let request = client.head(endpoint).timeout(Duration::from_secs(3));
        if matches!(
            request.send().await,
            Ok(resp) if resp.status().is_success() || resp.status().as_u16() == 204
        ) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests;
