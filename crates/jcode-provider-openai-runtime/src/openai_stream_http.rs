// Purpose: Authenticate and send a Responses request, handle a rejected status and rebuild video or persistent continuations.
// Invariants: Tenant requests bypass host account state. A persistent rejection is retried once and only before the stream starts.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/recovery.rs
// ├── crates/jcode-provider-core/src/request_compression.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_credentials.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_rate_limit_format.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_timeout.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_usage_recording.rs
// ├── crates/jcode-provider-openai-runtime/src/response_endpoints.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_stream_http.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_http/events.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// └── crates/jcode-provider-openai-runtime/src/tenant.rs

use super::*;

#[path = "openai_stream_http/events.rs"]
mod events;

/// The tenant variant shares the complete native HTTP parser but does not read
/// saved credentials, account quota state, or persist model/usage caches.
#[expect(
    clippy::too_many_arguments,
    reason = "explicit tenant and turn-local media binding"
)]
pub(crate) async fn stream_response_explicit(
    client: Client,
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    request: &Value,
    initial_status_detail: String,
    tx: mpsc::Sender<Result<StreamEvent>>,
    tenant_endpoint: Option<&str>,
    video: Option<&video::Turn>,
    mut persistent_fallback: Option<persistent_reasoning::Fallback>,
) -> Result<(), OpenAIStreamFailure> {
    let mut current = std::borrow::Cow::Borrowed(request);
    let mut detail = initial_status_detail;
    let mut exchange = video
        .filter(|v| !v.preview)
        .map(|_| video::Exchange::default());
    if let Some(turn) = video.filter(|v| v.preview) {
        emit_status_detail(&tx, video::PREVIEW).await;
        let Some(rendered) = while_consumer_open(&tx, turn.render_preview(current.to_mut())).await
        else {
            return Ok(());
        };
        rendered?;
        detail = video::PREVIEW.to_owned();
    }
    loop {
        let mut round = Round {
            tenant_endpoint,
            video: exchange.as_mut(),
            persistent_fallback: persistent_fallback.as_ref(),
            persistent_rejection: None,
        };
        stream_one(
            client.clone(),
            Arc::clone(&credentials),
            account_pin.clone(),
            &current,
            detail,
            tx.clone(),
            &mut round,
        )
        .await?;
        // Consume permission on the first round even on success. A subsequent
        // video continuation already has provider output and must not replay.
        if let (Some(reason), Some(fallback)) =
            (round.persistent_rejection, persistent_fallback.take())
        {
            fallback.apply(current.to_mut());
            // The rejected request did not write a cache entry. Replace its
            // observation with the actual retry, which strips timing items and
            // changes the tool list. Only this exceptional path needs to rehash.
            if tenant_endpoint.is_none()
                && video.is_none()
                && let Some(input) = current["input"].as_array()
            {
                use jcode_provider_core::fingerprint::stable_hash_json;
                let wire = jcode_message_types::cache::WireInput {
                    system: current.get("instructions").map(stable_hash_json),
                    tools: current.get("tools").map(stable_hash_json),
                    items: persistent_ws_input_item_hashes(input),
                };
                if tx
                    .send(Ok(StreamEvent::CacheObservation(CacheObservation::Input(
                        wire,
                    ))))
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
            detail = format!("Persistent unavailable: {reason}. Retrying at Max.");
            continue;
        }
        let (Some(turn), Some(state)) = (video, exchange.as_mut()) else {
            break;
        };
        if state.pending.is_none() || tx.is_closed() {
            break;
        }
        emit_status_detail(&tx, "Reading video on the submitting client").await;
        let Some(result) = while_consumer_open(&tx, state.append(turn, current.to_mut())).await
        else {
            break;
        };
        result?;
        detail = "Continuing OpenAI video analysis".into();
    }
    Ok(())
}

struct Round<'a> {
    tenant_endpoint: Option<&'a str>,
    video: Option<&'a mut video::Exchange>,
    persistent_fallback: Option<&'a persistent_reasoning::Fallback>,
    persistent_rejection: Option<&'static str>,
}

async fn stream_one(
    client: Client,
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    request: &Value,
    initial_status_detail: String,
    tx: mpsc::Sender<Result<StreamEvent>>,
    round: &mut Round<'_>,
) -> Result<(), OpenAIStreamFailure> {
    let tenant_endpoint = round.tenant_endpoint;
    let tenant = tenant_endpoint.is_some();
    use jcode_message_types::ConnectionPhase;
    let request_model = openai_request_model(request);
    let stream_started_at = Instant::now();
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "https_request_start",
        vec![
            ("model", request_model.clone()),
            ("transport", "https".to_string()),
        ],
    );
    let (usage_diag, usage_exhausted) = if tenant {
        ("tenant".to_string(), false)
    } else {
        serving_account_diag(&*credentials.read().await)
    };
    jcode_base::logging::info(&format!(
        "OpenAI limit diag: starting fresh HTTPS request usage=({usage_diag})"
    ));
    emit_status_detail(&tx, initial_status_detail).await;
    emit_connection_phase(&tx, ConnectionPhase::Authenticating).await;
    if tx.is_closed() {
        return Ok(());
    }
    let access_token = if tenant {
        credentials.read().await.access_token.clone()
    } else {
        openai_access_token(&credentials, &account_pin).await?
    };
    if tx.is_closed() {
        return Ok(());
    }
    let creds = credentials.read().await;
    // Account switching can race token refresh. Never combine an old bearer
    // with a new account header or attribute that request to the new account.
    if access_token != creds.access_token {
        return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
            "OpenAI credentials changed before request, retrying"
        )));
    }
    let usage_recorder = (!tenant).then(|| UsageRecorder::capture(&creds, request));
    let is_chatgpt_mode = !creds.refresh_token.is_empty() || creds.id_token.is_some();
    if is_chatgpt_mode && round.video.is_some() {
        return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
            "OpenAI account mode changed during a video read. Retry the request."
        )));
    }
    let catalog_scope = if tenant {
        String::new()
    } else {
        OpenAIProvider::catalog_scope_for(&creds)
    };
    let url = tenant_endpoint
        .map(str::to_owned)
        .unwrap_or_else(|| OpenAIProvider::responses_url(&creds));
    let account_id = creds.account_id.clone();
    drop(creds);

    let builder = response_http_request(
        &client,
        &url,
        &access_token,
        is_chatgpt_mode,
        account_id.as_deref(),
        request.get("prompt_cache_key").and_then(Value::as_str),
        request.get("model").and_then(Value::as_str),
        request.get("service_tier").and_then(Value::as_str),
    );

    emit_connection_phase(&tx, ConnectionPhase::SendingRequest).await;
    let connect_start = std::time::Instant::now();
    let idle_timeout = if tenant {
        Duration::from_secs(300)
    } else {
        effective_https_idle_timeout(request)
    };
    let builder = jcode_provider_core::request_compression::json_body(
        builder,
        &url,
        request,
        if tenant {
            jcode_provider_core::request_compression::CompressionMode::Off
        } else {
            jcode_base::provider::request_compression_mode()
        },
    )
    .map_err(OpenAIStreamFailure::Other)?;

    let response = while_consumer_open(
        &tx,
        jcode_provider_core::transport::send_with_initial_response_timeout(builder, idle_timeout),
    )
    .await;
    let Some(response) = response else {
        return Ok(());
    };
    let response = response
        .context("Failed to send request to OpenAI API")
        .map_err(OpenAIStreamFailure::Other)?;

    let connect_ms = connect_start.elapsed().as_millis();
    jcode_base::logging::info(&format!(
        "HTTP connection established in {}ms (status={})",
        connect_ms,
        response.status()
    ));
    // Correlation ids let a stalled request be looked up provider-side
    // without logging any content (issue #1759). Carried into every later
    // lifecycle event for this stream.
    let response_ids = reqwest_header_fields(response.headers());
    let mut connected_fields = vec![
        ("model", request_model.clone()),
        ("status", response.status().as_u16().to_string()),
        ("connect_ms", connect_ms.to_string()),
    ];
    connected_fields.extend(response_ids.iter().cloned());
    log_openai_stream_lifecycle(
        jcode_base::logging::LogLevel::Info,
        "https_connected",
        connected_fields,
    );
    if response.status().is_success() && usage_exhausted {
        jcode_base::logging::warn(&format!(
            "OpenAI limit diag: fresh HTTPS request accepted while the serving account's usage indicates exhausted usage=({usage_diag})"
        ));
    }

    if !response.status().is_success() {
        let status = response.status();
        let retry_after = jcode_provider_core::retry_after::retry_after(response.headers());

        let Some(body) = while_consumer_open(
            &tx,
            jcode_base::util::http_error_body(response, "HTTP error"),
        )
        .await
        else {
            return Ok(());
        };
        // A stop can be in a sibling detail field that quota formatting or
        // request-shape recovery would discard. Never turn it into a retry.
        if let Some(stop) = jcode_provider_core::recovery::error_body_stop(&body) {
            return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                "{} OpenAI API error {status}: {body}",
                stop.marker()
            )));
        }
        let retry_after =
            retry_after.or_else(|| jcode_provider_core::retry_after::retry_after_body(&body));
        stream_status::log_http_error(
            &request_model,
            status,
            retry_after,
            tenant,
            &body,
            stream_started_at,
        );

        // Never infer replay permission from an SSE error or an outer hosted
        // error string. This request was rejected before the stream started.
        if status == StatusCode::BAD_REQUEST
            && let Some(fallback) = round.persistent_fallback
            && let Some(reason) = fallback.rejection(&body)
        {
            round.persistent_rejection = Some(reason);
            return Ok(());
        }

        if !tenant
            && let Some(reason) = classify_unavailable_model_error(status, &body)
            && let Some(model_name) = request.get("model").and_then(|m| m.as_str())
        {
            jcode_base::provider::record_model_unavailable_for_scope(
                &catalog_scope,
                model_name,
                &reason,
            );
            jcode_base::logging::warn(&format!(
                "Recorded OpenAI model '{}' as unavailable: {}",
                model_name, reason
            ));
        }

        // Check if we need to refresh token
        if !tenant && should_refresh_token(status, &body) {
            if tx.is_closed() {
                return Ok(());
            }
            // The server rejected our access token (401/403). Proactively
            // refresh it in place so the retry loop reconnects with a fresh
            // token instead of surfacing a raw "Token refresh needed" error.
            let refresh_token = {
                let creds = credentials.read().await;
                creds.refresh_token.clone()
            };

            if refresh_token.is_empty() {
                return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                    "OpenAI rejected the access token and no refresh token is available; run /login to re-authenticate: {}",
                    body
                )));
            }

            match force_refresh_openai_token(&credentials, &account_pin, &refresh_token).await {
                Ok(_) => {
                    jcode_base::logging::info(
                        "OpenAI access token rejected; refreshed credentials and will retry",
                    );
                    // Surface a retryable error so the retry loop reconnects
                    // with the freshly refreshed token.
                    return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                        "openai token refreshed, retrying: {}",
                        body
                    )));
                }
                Err(refresh_err) => {
                    return Err(OpenAIStreamFailure::Other(anyhow::anyhow!(
                        "OpenAI token refresh failed; run /login to re-authenticate: {refresh_err:#}"
                    )));
                }
            }
        }

        // For rate limits, format structured payloads into a readable message.
        let msg = if status == StatusCode::TOO_MANY_REQUESTS {
            let detail = format_rate_limit_error(&body, retry_after.map(|hint| hint.remaining()));
            // Formatting a structured response can discard the only evidence
            // of plan exhaustion (the error code, not the human message).
            if jcode_provider_core::is_definitive_usage_exhaustion(&body)
                && !jcode_provider_core::is_definitive_usage_exhaustion(&detail)
            {
                format!("Usage exhausted: {detail}")
            } else {
                detail
            }
        } else {
            format!("OpenAI API error {}: {}", status, body)
        };
        let error = jcode_provider_core::retry_after::error_with_retry_after(msg, retry_after);
        if tenant
            && is_chatgpt_mode
            && matches!(status.as_u16(), 400 | 404 | 422)
            && crate::tenant::is_chatgpt_plan_model_rejection(&body)
        {
            return Err(OpenAIStreamFailure::TenantPlanRejected(error));
        }
        return Err(OpenAIStreamFailure::Other(error));
    }

    // A tenant plan retry can accept a different model and then stream text
    // without an SSE model field. Report the accepted wire model, never a
    // rejected attempt, before the gateway commits the first output frame.
    if tenant
        && is_chatgpt_mode
        && tx
            .send(Ok(StreamEvent::ResolvedModel {
                model: request_model.clone(),
            }))
            .await
            .is_err()
    {
        return Ok(());
    }
    emit_connection_phase(&tx, ConnectionPhase::WaitingForResponse).await;

    if tx
        .send(Ok(StreamEvent::ConnectionType {
            connection: "https/sse".to_string(),
        }))
        .await
        .is_err()
    {
        return Ok(());
    }

    events::forward_events(
        tx,
        request,
        response,
        round,
        request_model,
        catalog_scope,
        idle_timeout,
        stream_started_at,
        response_ids,
        usage_recorder,
    )
    .await
}
