//! Purpose: Read bounded gateway requests and dispatch health, operator, account and tenant traffic.
//! Invariants: Read limits precede dispatch. Tenant routes receive a scoped context only after verification of the client grant.
//! Outbound module/file tree:
//! crates/jcode-serverless/src/gateway/request.rs
//! ├── crates/jcode-serverless/src/auth_proxy.rs
//! ├── crates/jcode-serverless/src/gateway.rs
//! ├── crates/jcode-serverless/src/gateway/admin.rs
//! ├── crates/jcode-serverless/src/gateway/admin_reads.rs
//! ├── crates/jcode-serverless/src/gateway/client_identity.rs
//! ├── crates/jcode-serverless/src/gateway/exchange.rs
//! ├── crates/jcode-serverless/src/gateway/handoff.rs
//! ├── crates/jcode-serverless/src/gateway/metrics.rs
//! ├── crates/jcode-serverless/src/gateway/sessions.rs
//! ├── crates/jcode-serverless/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! └── external: tokio [runtime]
use super::*;

pub(super) async fn handle_request(
    mut stream: TcpStream,
    storage_root: PathBuf,
    proxy_endpoint: String,
    signer: TenantGrantSigner,
    handlers: GatewayHandlers,
    metrics: Arc<StdMutex<GatewayMetrics>>,
) -> Result<()> {
    let mut reader = BufReader::new(&mut stream);
    let mut request_line = String::new();
    let Ok(Ok(n)) =
        tokio::time::timeout(REQUEST_READ_TIMEOUT, reader.read_line(&mut request_line)).await
    else {
        return Ok(());
    };
    if n == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");

    let mut grant_token: Option<String> = None;
    let mut mobile_account = None;
    let mut admin_token_hdr: Option<String> = None;
    let mut upgrade_proto: Option<String> = None;
    let mut workdir_header: Option<String> = None;
    let mut env_name_header: Option<String> = None;
    let mut capabilities_header: Option<String> = None;
    let mut version_header = None;
    let mut os_header = None;
    let mut client_env_header = None;
    let mut saw_client_env = false;
    let mut saw_client_os = false;
    let mut saw_client_version = false;
    let mut turn_id_header: Option<String> = None;
    let mut supersede_stale_turn = None;
    let mut stream_turn = false;
    let mut receipts = response_usage::ReceiptHeaders::default();
    let mut migration = handoff::Headers::default();
    let mut content_length: usize = 0;
    let mut header_count: usize = 0;
    loop {
        let mut line = String::new();
        let Ok(Ok(n)) =
            tokio::time::timeout(REQUEST_READ_TIMEOUT, reader.read_line(&mut line)).await
        else {
            drop(reader);
            return respond(
                &mut stream,
                "408 Request Timeout",
                "text/plain",
                b"request timeout",
            )
            .await;
        };
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADER_LINES {
            drop(reader);
            return respond(
                &mut stream,
                "431 Request Header Fields Too Large",
                "text/plain",
                b"too many headers",
            )
            .await;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            if path == "/v1/mobile/turn" && key == "authorization" {
                let Some(value) = val.strip_prefix("Bearer ").filter(|s| {
                    mobile_account.is_none()
                        && !s.is_empty()
                        && s.len() <= 4096
                        && s.bytes().all(|b| b.is_ascii_graphic())
                }) else {
                    return respond(
                        &mut stream,
                        "400 Bad Request",
                        "text/plain",
                        b"invalid authorization",
                    )
                    .await;
                };
                mobile_account = Some(SecretString::new(value));
            } else if key == GRANT_HEADER {
                grant_token = Some(val.to_string());
            } else if key == ADMIN_TOKEN_HEADER {
                admin_token_hdr = Some(val.to_string());
            } else if key == "upgrade" {
                upgrade_proto = Some(val.to_string());
            } else if key == ENV_NAME_HEADER {
                env_name_header = Some(val.to_string());
            } else if key == WORKDIR_HEADER {
                workdir_header = Some(val.to_string());
            } else if key == CAPABILITIES_HEADER {
                capabilities_header = Some(val.to_string());
            } else if matches!(
                key.as_str(),
                CLIENT_VERSION_HEADER | CLIENT_OS_HEADER | CLIENT_ENV_HEADER
            ) {
                let line_value = v
                    .strip_suffix("\r\n")
                    .or_else(|| v.strip_suffix('\n'))
                    .unwrap_or(v);
                let value = line_value.trim_matches([' ', '\t']);
                if key == CLIENT_ENV_HEADER {
                    client_env_header = if saw_client_env {
                        None
                    } else {
                        client_env(value)
                    };
                    saw_client_env = true;
                } else if key == CLIENT_OS_HEADER {
                    os_header = if saw_client_os {
                        None
                    } else {
                        client_os(value)
                    };
                    saw_client_os = true;
                } else {
                    version_header = if saw_client_version {
                        None
                    } else {
                        client_version(value).map(str::to_owned)
                    };
                    saw_client_version = true;
                }
            } else if key == "x-jcode-handoff" {
                migration.enabled = val == "v1";
            } else if key == "x-jcode-resume" {
                migration.resume = Some(val.to_owned());
            } else if key == TURN_ID_HEADER {
                turn_id_header = Some(val.to_string());
            } else if key == SUPERSEDE_STALE_TURN_HEADER {
                supersede_stale_turn = Some(val.to_owned());
            } else if key == STREAM_TURN_HEADER {
                stream_turn = val == "1";
            } else if key == SERVING_MODEL_HEADER {
                receipts.serving_model = val == "1";
            } else if key == RESPONSE_USAGE_HEADER {
                receipts.set_response_usage(val);
            } else if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
        }
    }
    if path.starts_with("/v1/client-view/") && content_length > client_view::MAX_BYTES {
        drop(reader);
        return respond(
            &mut stream,
            "413 Payload Too Large",
            "text/plain",
            b"client view too large",
        )
        .await;
    }
    if content_length > MAX_BODY_BYTES {
        drop(reader);
        return respond(
            &mut stream,
            "413 Payload Too Large",
            "text/plain",
            b"payload exceeds 32 MiB limit",
        )
        .await;
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        let Ok(Ok(_)) =
            tokio::time::timeout(REQUEST_READ_TIMEOUT, reader.read_exact(&mut body)).await
        else {
            drop(reader);
            return respond(
                &mut stream,
                "408 Request Timeout",
                "text/plain",
                b"body read timeout",
            )
            .await;
        };
    }
    drop(reader);

    if method == "GET" && path == "/health" {
        let capabilities = SERVER_SUPPORTED_CAPABILITIES
            .iter()
            .filter(|&&cap| {
                cap != CAP_MOBILE_CLOUD_V1
                    || (handlers.mobile_models.is_some()
                        && handlers.turn_executor.is_some()
                        && handlers.account_verifier.is_some())
            })
            .collect::<Vec<_>>();
        let body = serde_json::json!({
            "ok": true,
            "capabilities": capabilities,
        })
        .to_string();
        return respond(&mut stream, "200 OK", "application/json", body.as_bytes()).await;
    }

    if method == "GET"
        && (path == "/v1/admin/sessions"
            || path.starts_with("/v1/admin/session/")
            || path.starts_with("/v1/admin/turns/"))
    {
        return admin_reads::handle(
            &mut stream,
            storage_root,
            path,
            admin_token_hdr,
            &handlers,
            &metrics,
        )
        .await;
    }

    if method == "GET" && (path == "/v1/admin/logs" || path.starts_with("/v1/admin/logs?")) {
        return admin::logs(stream, path, admin_token_hdr, &handlers).await;
    }
    if method == "GET" && path == "/v1/admin/status" {
        return admin::status(
            stream,
            storage_root,
            proxy_endpoint,
            admin_token_hdr,
            &handlers,
            &metrics,
        )
        .await;
    }
    if method == "POST" && matches!(path, "/v1/admin/drain" | "/v1/admin/undrain") {
        return admin::drain(stream, path, admin_token_hdr, &handlers, &metrics).await;
    }
    if method == "POST" && path == "/v1/admin/reload" {
        return admin::reload(stream, admin_token_hdr, handlers, body).await;
    }
    if method == "POST" && path == "/v1/auth/exchange" {
        return exchange::handle(
            stream,
            storage_root,
            proxy_endpoint,
            signer,
            handlers,
            metrics,
            body,
        )
        .await;
    }

    let Some(token) = grant_token else {
        metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .auth_rejections += 1;
        return respond(
            &mut stream,
            "401 Unauthorized",
            "text/plain",
            b"missing tenant grant",
        )
        .await;
    };
    let Ok((tenant_key, grant_provider, grant_expires)) = signer.verify_with_expiry(&token) else {
        metrics
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .auth_rejections += 1;
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            b"invalid tenant grant",
        )
        .await;
    };
    let Ok(tenant_id) = TenantId::remote(tenant_key) else {
        return respond(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            b"invalid tenant id",
        )
        .await;
    };
    metrics
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .tenants_seen
        .insert(tenant_id.as_key().to_string());
    // The client grant only proves who is calling. Turns can outlive it (the
    // client renews only when under a minute remains), so mid-turn Auth Proxy
    // calls used to fail with 403. Mint a gateway-internal grant that covers
    // the whole turn. It never leaves this host.
    let Ok(ctx) = TenantContext::hosted(
        tenant_id,
        &storage_root,
        proxy_endpoint,
        &signer,
        &grant_provider,
        INTERNAL_TURN_GRANT_TTL_SECS,
    ) else {
        return respond(
            &mut stream,
            "500 Internal Server Error",
            "text/plain",
            b"store error",
        )
        .await;
    };

    if method == "POST" && matches!(path, "/v1/mobile/cloud" | "/v1/mobile/turn") {
        return mobile_http::handle(
            &mut stream,
            &ctx,
            &grant_provider,
            &body,
            handlers,
            metrics,
            (path == "/v1/mobile/turn").then_some(mobile_http::Submission {
                account: mobile_account,
                inline_html: mobile_http::inline_html_requested(capabilities_header.as_deref()),
                turn_id: turn_id_header,
                stream: stream_turn,
                client_version: version_header,
                client_os: os_header,
            }),
        )
        .await;
    }

    if method == "POST"
        && let Some(session) = path.strip_prefix("/v1/client-view/")
    {
        return client_view::receive(&mut stream, ctx.store(), session, &body, &metrics).await;
    }

    if method == "POST"
        && let Some(session) = path.strip_prefix("/v1/feedback/invite/")
        && valid_session_id(session)
    {
        let session = session.to_owned();
        let invited = onboarding::off_worker(ctx.store(), move |store| {
            onboarding::claim_invitation(store, &session).unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        return respond(
            &mut stream,
            "200 OK",
            "application/json",
            if invited { b"true" } else { b"false" },
        )
        .await;
    }

    let request = sessions::Request {
        method,
        path,
        body,
        upgrade_proto,
        workdir_header,
        env_name_header,
        capabilities_header,
        version_header,
        client_env_header,
        turn_id_header,
        os_header,
        supersede_stale_turn,
        stream_turn,
        receipts,
        grant_expires,
        migration,
    };
    sessions::handle(stream, ctx, request, handlers, metrics).await
}
