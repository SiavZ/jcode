//! Purpose: Bind the gateway listener, initialize metrics and resume interrupted turns.
//! Invariants: Recovery defaults to enabled. Recovered turns use tenant-scoped storage and fresh internal grants.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/hardware.rs
//! ├── crates/jcode-serverless/src/gateway/idle.rs
//! ├── crates/jcode-serverless/src/gateway/inventory.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/oplog.rs
//! ├── crates/jcode-serverless/src/gateway/request.rs
//! ├── crates/jcode-serverless/src/gateway/session_usage.rs
//! ├── crates/jcode-serverless/src/gateway/turns.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! crates/jcode-serverless/src/gateway/startup.rs
//! ├── crates/jcode-serverless/src/bin/jcode-serverless-gateway.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/tests.rs
//! ├── crates/jcode-serverless/src/gateway/tests/admin.rs
//! ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
//! ├── crates/jcode-serverless/src/gateway/turns_tests.rs
//! └── crates/jcode-serverless/src/gateway/turns_tests/recovery.rs
use super::*;

fn operator_setting(name: &str) -> Result<Option<String>> {
    match jcode_env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!("{name} must be Unicode"),
    }
}

fn recovery_enabled(value: Option<&str>) -> bool {
    !value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off"
        )
    })
}

#[test]
fn rolling_recovery_requires_explicit_operator_opt_out() {
    for value in [None, Some(""), Some("1"), Some("true"), Some("typo")] {
        assert!(recovery_enabled(value));
    }
    for value in [Some("0"), Some("false"), Some(" off "), Some("FALSE")] {
        assert!(!recovery_enabled(value));
    }
}

impl ServerlessGateway {
    pub async fn start(
        bind_addr: SocketAddr,
        storage_root: PathBuf,
        proxy_endpoint: String,
        signer: TenantGrantSigner,
    ) -> Result<Self> {
        Self::start_with_handlers(
            bind_addr,
            storage_root,
            proxy_endpoint,
            signer,
            GatewayHandlers::default(),
        )
        .await
    }

    pub async fn start_with_handlers(
        bind_addr: SocketAddr,
        storage_root: PathBuf,
        proxy_endpoint: String,
        signer: TenantGrantSigner,
        mut handlers: GatewayHandlers,
    ) -> Result<Self> {
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        // A rolling replacement can share tenant storage while the previous
        // generation still owns live turns. Recovery must then be explicitly
        // disabled to avoid replaying those turns and their tool side effects.
        // Only the operator's process environment controls this startup policy.
        let recover = operator_setting("JCODE_SERVERLESS_RECOVER_INFLIGHT")?;
        let recovered = if recovery_enabled(recover.as_deref()) {
            scan_inflight_checkpoints(&storage_root)
        } else {
            Vec::new()
        };
        let mut initial_metrics = GatewayMetrics::new(proxy_endpoint.clone(), storage_root.clone());
        let idle = idle::Policy::parse(operator_setting("JCODE_SERVERLESS_IDLE_CLOSE_SECS")?)?;
        if !cfg!(test) {
            initial_metrics.session_usage.start_release_refresh();
        }
        handlers.turn_executor = handlers
            .turn_executor
            .take()
            .map(|executor| initial_metrics.hardware.wrap(executor));
        initial_metrics.idle = idle.clone();
        let metrics = Arc::new(StdMutex::new(initial_metrics));

        // Only unclaimed queue records can be recovered. An interrupted agent
        // may already have sent a tool request before reporting any progress.
        if !recovered.is_empty()
            && let Some(executor) = handlers.turn_executor.clone()
        {
            let storage_root_bg = storage_root.clone();
            let proxy_endpoint_bg = proxy_endpoint.clone();
            let signer_bg = signer.clone();
            let recovery_metrics = metrics.clone();
            let admission = handlers.turn_admission.clone();
            tokio::spawn(async move {
                for cp in recovered {
                    let tid = match TenantId::remote(&cp.tenant_id) {
                        Ok(tid) => tid,
                        Err(error) => {
                            crate::gateway::oplog::log(format!(
                                "gateway checkpoint tenant invalid: {error:#}"
                            ));
                            continue;
                        }
                    };
                    let ctx = match TenantContext::hosted(
                        tid,
                        &storage_root_bg,
                        proxy_endpoint_bg.clone(),
                        &signer_bg,
                        &cp.provider,
                        INTERNAL_TURN_GRANT_TTL_SECS,
                    ) {
                        Ok(ctx) => ctx,
                        Err(error) => {
                            crate::gateway::oplog::log(format!(
                                "gateway checkpoint store unavailable: {error:#}"
                            ));
                            continue;
                        }
                    };
                    let _turn = idle.track(ctx.tenant_id().as_key(), &cp.session_id, true);
                    match turns::resume_checkpoint(
                        ctx,
                        cp,
                        &executor,
                        admission.as_ref(),
                        &recovery_metrics,
                    )
                    .await
                    {
                        Ok(turn) => recovery_metrics
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .session_usage
                            .record(turn),
                        Err(error) => crate::gateway::oplog::log(format!(
                            "gateway checkpoint recovery failed: {error:#}"
                        )),
                    }
                }
            });
        }
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let storage_root = storage_root.clone();
                let proxy_endpoint = proxy_endpoint.clone();
                let signer = signer.clone();
                let handlers = handlers.clone();
                let metrics = Arc::clone(&metrics);
                tokio::spawn(async move {
                    if let Err(error) = request::handle_request(
                        stream,
                        storage_root,
                        proxy_endpoint,
                        signer,
                        handlers,
                        metrics,
                    )
                    .await
                    {
                        crate::gateway::oplog::log(format!("gateway request failed: {error:#}"));
                    }
                });
            }
        });
        Ok(Self { addr, task })
    }
}
