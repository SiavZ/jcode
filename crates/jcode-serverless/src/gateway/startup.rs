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
//! ├── crates/jcode-serverless/src/gateway/tests/tenants.rs
//! └── crates/jcode-serverless/src/gateway/turns_tests.rs
use super::*;

/// Scan `storage_root` for any `sessions/*.checkpoint.json` files left `in_flight`
/// from an interrupted reload or crash.
#[cfg(unix)]
pub fn scan_inflight_checkpoints(storage_root: &std::path::Path) -> Vec<TurnCheckpoint> {
    inventory::stored_sessions(storage_root)
        .into_iter()
        .filter_map(|(tenant, id)| {
            let bytes = inventory::checkpoint_bytes(storage_root, &tenant, &id)?;
            let cp: TurnCheckpoint = serde_json::from_slice(&bytes).map_or_else(
                |error| {
                    oplog::log(format!(
                        "Saved transcript/checkpoint encoding invalid: {error}"
                    ));
                    None
                },
                Some,
            )?;
            (cp.tenant_id == tenant && cp.session_id == id && cp.in_flight).then_some(cp)
        })
        .collect()
}

#[cfg(not(unix))]
pub fn scan_inflight_checkpoints(storage_root: &std::path::Path) -> Vec<TurnCheckpoint> {
    let mut found = Vec::new();
    let tenants_dir = storage_root.join("tenants");
    let Ok(tenants) = std::fs::read_dir(&tenants_dir) else {
        return found;
    };
    for entry in tenants.flatten() {
        let sessions_dir = entry.path().join("sessions");
        let Ok(files) = std::fs::read_dir(&sessions_dir) else {
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            if !name.to_string_lossy().ends_with(".checkpoint.json") {
                continue;
            }
            if let Ok(raw) = std::fs::read(file.path())
                && let Ok(cp) = serde_json::from_slice::<TurnCheckpoint>(&raw)
                && cp.in_flight
            {
                found.push(cp);
            }
        }
    }
    found
}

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
        initial_metrics.resumed_on_boot = recovered.len();
        let metrics = Arc::new(StdMutex::new(initial_metrics));

        // Like local Jcode reload, automatically resume any in-flight turns left
        // behind by the previous binary generation.
        if !recovered.is_empty()
            && let Some(executor) = handlers.turn_executor.clone()
        {
            let storage_root_bg = storage_root.clone();
            let proxy_endpoint_bg = proxy_endpoint.clone();
            let signer_bg = signer.clone();
            let recovery_metrics = metrics.clone();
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
                    let grant = signer_bg.issue(&tid, &cp.provider, INTERNAL_TURN_GRANT_TTL_SECS);
                    let ctx = match TenantContext::remote(
                        tid,
                        &storage_root_bg,
                        proxy_endpoint_bg.clone(),
                        grant,
                    ) {
                        Ok(ctx) => ctx,
                        Err(error) => {
                            crate::gateway::oplog::log(format!(
                                "gateway checkpoint store unavailable: {error:#}"
                            ));
                            continue;
                        }
                    };
                    let _turn = idle.track(ctx.tenant_id.as_key(), &cp.session_id, true);
                    match turns::resume_checkpoint(ctx, cp, &executor).await {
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
