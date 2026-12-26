// Purpose: Forward explicit local session stops to the gateway executor.
// Invariants: Register before submission and keep cancellation independent of the response stream.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: reqwest [runtime]
// ├── external: serde_json [test]
// ├── external: std [runtime]
// ├── external: tempfile [test]
// ├── external: tokio [runtime]
// └── external: tokio_util [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// └── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
//! Explicit Stop forwarding, independent of the relay request's lifetime.
use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio_util::sync::CancellationToken;

pub(super) struct Registration {
    _guard: crate::turn_cancel_registry::remote::RemoteCancelGuard,
    stop: CancellationToken,
}

impl Registration {
    pub(super) fn cancelled(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub(super) async fn stopped(&self) {
        self.stop.cancelled().await;
    }
}

pub(super) fn register(
    client: &reqwest::Client,
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    turn_id: &str,
) -> Registration {
    let url = format!(
        "{}/v1/sessions/{session_id}/turns/{turn_id}/cancel",
        gateway_url.trim_end_matches('/')
    );
    let client = client.clone();
    let grant = grant.to_string();
    let fired = AtomicBool::new(false);
    let stop = CancellationToken::new();
    let signal = stop.clone();
    let guard = crate::turn_cancel_registry::remote::register(
        session_id,
        Arc::new(move || {
            if fired.swap(true, Ordering::AcqRel) {
                return;
            }
            signal.cancel();
            let client = client.clone();
            let grant = grant.clone();
            let url = url.clone();
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    // The local streaming task may be aborted immediately after
                    // Stop. This independently owned bounded request must survive.
                    match client
                        .post(url)
                        .header(GRANT_HEADER, grant)
                        .timeout(Duration::from_secs(5))
                        .send()
                        .await
                    {
                        Ok(response) if response.status().is_success() => {}
                        Ok(response) => crate::logging::warn(&format!(
                            "Remote turn cancellation rejected: {}",
                            response.status()
                        )),
                        Err(error) => crate::logging::warn(&format!(
                            "Remote turn cancellation failed: {error}"
                        )),
                    }
                });
            }
        }),
    );
    Registration {
        _guard: guard,
        stop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jcode_serverless::auth_proxy::TenantGrantSigner;
    use jcode_serverless::gateway::{
        GatewayHandlers, ServerlessGateway, TurnContext, TurnExecutor,
    };
    use jcode_serverless::{SecretString, TenantId};

    struct Dropped(Arc<tokio::sync::Notify>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.notify_one();
        }
    }

    #[tokio::test]
    async fn stop_before_callback_registration_never_submits_remote_turn() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let signal = crate::agent::InterruptSignal::new();
        let _guard =
            crate::turn_cancel_registry::register_active_turn("pre-stopped", signal.clone());
        signal.fire();
        let error = tokio::time::timeout(
            Duration::from_secs(60),
            send_turn(
                &url,
                "pre-stopped",
                "grant",
                "anthropic",
                "must not execute",
            ),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cancelled before remote submission")
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(50), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn explicit_session_stop_cancels_gateway_executor_and_checkpoint() {
        let root = tempfile::tempdir().unwrap();
        let signer = TenantGrantSigner::new(SecretString::new("cancel-regression"));
        let tenant = TenantId::remote("cancel-tenant").unwrap();
        let grant = signer.issue(&tenant, "anthropic", 600);
        let started = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(tokio::sync::Notify::new());
        let signal_start = Arc::clone(&started);
        let signal_drop = Arc::clone(&dropped);
        let executor: TurnExecutor = Arc::new(move |_, _, _| {
            let started = Arc::clone(&signal_start);
            let dropped = Arc::clone(&signal_drop);
            Box::pin(async move {
                let _drop = Dropped(dropped);
                started.notify_one();
                std::future::pending().await
            })
        });
        let gateway = ServerlessGateway::start_with_handlers(
            "127.0.0.1:0".parse().unwrap(),
            root.path().to_path_buf(),
            "http://127.0.0.1:1".into(),
            signer,
            GatewayHandlers {
                turn_executor: Some(executor),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let url = format!("http://{}", gateway.addr());
        let request_grant = grant.expose().to_string();
        let turn = tokio::spawn(async move {
            send_turn_with_context(
                &url,
                "cancel-session",
                &request_grant,
                "anthropic",
                "run",
                Some(TurnContext {
                    jarvis: None,
                    worker_owns_loop: false,
                    worker_handles_tools: false,
                    inference_binding: None,
                    feedback_enabled: false,
                    supports_inline_html: false,
                    submitting_client_env: None,
                    route: None,
                    allow_account_failover: false,
                    allow_model_fallback: None,
                    retry_recoverable_rate_limits: false,
                    reasoning_effort: None,
                    history: Vec::new(),
                    system: None,
                    current_message: None,
                }),
            )
            .await
        });
        // Failure limits only. Building the HTTP client reads the trust settings
        // of every root certificate, which takes seconds on a busy Mac.
        tokio::time::timeout(Duration::from_secs(60), started.notified())
            .await
            .unwrap();
        let control = crate::server::SessionControlHandle::cancel_only(
            "cancel-session",
            Default::default(),
            crate::agent::InterruptSignal::new(),
        );
        control.request_cancel();
        // The forwarding request survives even if the local turn task is
        // immediately aborted, just like server cancel's cooperative timeout.
        turn.abort();
        let _ = turn.await;
        tokio::time::timeout(Duration::from_secs(60), dropped.notified())
            .await
            .unwrap();
        let store = jcode_serverless::TenantStore::for_tenant(root.path(), tenant).unwrap();
        let checkpoint: serde_json::Value = serde_json::from_slice(
            &store
                .read_scoped("sessions/cancel-session.checkpoint.json")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            checkpoint["unfinished"], false,
            "stopped turns must not resume on runtime restart"
        );
        assert!(checkpoint.get("pending_dispatch").is_none());
        assert!(checkpoint.get("in_flight").is_none());
    }
}
