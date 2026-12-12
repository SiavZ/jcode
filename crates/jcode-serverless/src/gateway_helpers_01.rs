// Purpose: Keep gateway helpers in bounded source units.


/// Saved transcripts are only written when a turn completes. Merge the turn
/// checkpoint so sessions whose first (or latest) turn is still running, or
/// died mid-turn, still show their conversation including the pending prompt.
fn admin_transcript_view(
    transcript: Option<Vec<u8>>,
    checkpoint: Option<Vec<u8>>,
    progress: Option<LiveTurnProgress>,
) -> Option<Vec<u8>> {
    let checkpoint: Option<serde_json::Value> =
        checkpoint.and_then(|b| serde_json::from_slice(&b).map_or_else(|error| { oplog::log(format!("Saved transcript/checkpoint encoding invalid: {error}")); None }, Some));
    let pending = checkpoint
        .as_ref()
        .filter(|c| c["in_flight"].as_bool().unwrap_or(false) || transcript.is_none());
    let Some(cp) = pending else {
        return transcript;
    };
    let mut saved: serde_json::Value = match &transcript {
        Some(bytes) => serde_json::from_slice(bytes).map_or_else(|error| { oplog::log(format!("Saved transcript/checkpoint encoding invalid: {error}")); None }, Some)?,
        None => serde_json::json!({ "turns": [] }),
    };
    let prompt = cp["prompt"].as_str().unwrap_or("");
    let mut history = cp["context"]["history"]
        .as_array()
        .cloned()
        .or_else(|| {
            saved["context"]["history"]
                .as_array()
                .filter(|h| !h.is_empty())
                .cloned()
        })
        .or_else(|| saved["relay_history"].as_array().cloned())
        .unwrap_or_else(Vec::new);
    match &cp["context"]["current_message"] {
        serde_json::Value::Null if !prompt.is_empty() => history.push(serde_json::json!({
            "role": "user",
            "content": [{"type": "text", "text": prompt}],
        })),
        serde_json::Value::Null => {}
        message => history.push(message.clone()),
    }
    if history.is_empty() {
        return transcript;
    }
    // The viewer prefers `context.history`; drop the stale one so the merged
    // relay history (which includes the pending turn) is shown.
    if let Some(obj) = saved.as_object_mut() {
        obj.remove("context");
        obj.insert("relay_history".into(), serde_json::Value::Array(history));
        obj.insert("in_flight".into(), cp["in_flight"].clone());
        // An abandoned checkpoint still has a prompt, but no running agent.
        obj.insert("live_progress".into(), serde_json::json!(progress));
        obj.insert("turn_started_at".into(), cp["updated_at_unix_s"].clone());
    }
    serde_json::to_vec(&saved).map_or_else(|error| { oplog::log(format!("Saved transcript/checkpoint encoding invalid: {error}")); None }, Some)
}


fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Verify that a client advertising `X-Jcode-Capabilities` supports all
/// `required` capabilities. Clients that do not send the header are treated as
/// unspecified (legacy/curl) so basic tooling keeps working.
pub fn check_capabilities(
    header: Option<&str>,
    required: &[&str],
) -> std::result::Result<(), Vec<String>> {
    let Some(raw) = header else {
        return Ok(());
    };
    let offered: HashSet<&str> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let missing: Vec<String> = required
        .iter()
        .filter(|req| !offered.contains(**req))
        .map(|s| (*s).to_string())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing)
    }
}


/// Empty exchanges can reuse a stored vault or bootstrap sign-in. A nonempty
/// snapshot replaces the vault, so it must contain a runnable primary slot.
/// Reject before issuing a grant so interactive clients can boot locally.
pub fn validate_byok_snapshot(credentials: &HashMap<String, String>) -> Result<()> {
    anyhow::ensure!(
        credentials.is_empty()
            || ["anthropic", "openai"].iter().any(|slot| {
                credentials
                    .get(*slot)
                    .is_some_and(|key| !key.trim().is_empty())
            }),
        "This vault has no Claude or OpenAI account. Update Jcode for worker-backed inference or run `jcode --no-serverless`."
    );
    Ok(())
}
impl AuthExchangeRequest {
    fn vault_import_payload(&self) -> Result<String> {
        match &self.routing {
            Some(routing) => Ok(serde_json::to_string(&serde_json::json!({
                "credentials": self.credentials,
                "routing": routing,
                "oauth_credentials": self.oauth_credentials,
            }))?),
            None => {
                anyhow::ensure!(
                    self.oauth_credentials.is_empty(),
                    "OAuth metadata requires exact account routing"
                );
                Ok(serde_json::to_string(&self.credentials)?)
            }
        }
    }
}


/// Scan `storage_root` for any `sessions/*.checkpoint.json` files left `in_flight`
/// from an interrupted reload or crash.
#[cfg(unix)]
pub fn scan_inflight_checkpoints(storage_root: &std::path::Path) -> Vec<TurnCheckpoint> {
    inventory::stored_sessions(storage_root)
        .into_iter()
        .filter_map(|(tenant, id)| {
            let bytes = inventory::checkpoint_bytes(storage_root, &tenant, &id)?;
            let cp: TurnCheckpoint = serde_json::from_slice(&bytes).map_or_else(|error| { oplog::log(format!("Saved transcript/checkpoint encoding invalid: {error}")); None }, Some)?;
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
}
impl ServerlessGateway {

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
                    if let Err(error) = handle_request(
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


async fn respond(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}


/// Session identifiers accepted by the gateway and safe as local store keys.
pub fn valid_session_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
