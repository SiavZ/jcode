// Purpose: Dispatch fresh WebSocket or HTTPS attempts and learn rejected tool schemas on terminal failure.
// Invariants: Keep retry limits and server delays across transports. Roll back replay-visible output before retry notices and never clear another turn’s socket.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/attempt_tracker.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-openai-runtime/src/browser_catalog_refresh.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_canonical_logging_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_retry_diagnostics.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_cancellation.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/fresh.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime/http_recovery.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_stream_runtime_model_errors.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── crates/jcode-provider-openai-runtime/src/stream_status.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/openai_provider_impl.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/completion.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/overload_retry.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/web_catalog_notification.rs
// ├── crates/jcode-provider-openai-runtime/src/transport_scope_tests.rs
// └── crates/jcode-schema-dialect/tests/recovery_coverage.rs
use super::openai_stream_cancellation::while_consumer_open;
use super::openai_stream_runtime::{
    note_socket_reset, recover_opaque_ws_rejection, stream_response_explicit,
    stream_response_websocket_persistent, try_persistent_ws_continuation,
};
#[cfg(test)]
use super::response_request::canonical_request_fields;
use super::*;
use jcode_message_types::cache::{CacheObservation, WebSocketReset};

#[path = "browser_catalog_refresh.rs"]
mod browser_catalog_refresh;
pub(super) use browser_catalog_refresh::spawn_optional_browser_catalog_refresh;

#[path = "openai_catalog_prefetch.rs"]
mod catalog_prefetch;

#[cfg(test)]
#[path = "openai_canonical_logging_tests.rs"]
mod canonical_logging_tests;

mod completion;
mod provider;

struct StreamTask {
    client: Client,
    credentials: Arc<RwLock<CodexCredentials>>,
    account_pin: AccountPinSlot,
    transport_mode: OpenAITransportMode,
    websocket_cooldowns: Arc<RwLock<HashMap<String, Instant>>>,
    websocket_failure_streaks: Arc<RwLock<HashMap<String, u32>>>,
    model_for_transport: String,
    persistent_ws: Arc<Mutex<Option<PersistentWsState>>>,
    request: Value,
    input_item_count: usize,
    video: Option<video::Turn>,
    persistent_fallback: Option<persistent_reasoning::Fallback>,
    tx: mpsc::Sender<Result<StreamEvent>>,
}

impl StreamTask {
    async fn run_fresh(
        self,
        mut retry_diagnostics: openai_retry_diagnostics::OpenAIRetryDiagnostics,
    ) {
        let Self {
            client,
            credentials,
            account_pin,
            transport_mode,
            websocket_cooldowns,
            websocket_failure_streaks,
            model_for_transport,
            persistent_ws,
            request,
            input_item_count,
            video,
            mut persistent_fallback,
            tx,
        } = self;
        // Normal path: fresh connection with full input (with retry logic)
        let mut last_error = None;
        let mut force_https_for_request = false;
        let mut skip_backoff_once = false;
        let mut next_retry_delay = None;

        for attempt in 0..MAX_RETRIES {
            if tx.is_closed() {
                return;
            }
            if attempt > 0 {
                emit_connection_phase(
                    &tx,
                    jcode_message_types::ConnectionPhase::Retrying {
                        attempt: attempt + 1,
                        max: MAX_RETRIES,
                    },
                )
                .await;
            }
            if attempt > 0 && !skip_backoff_once {
                let delay = jcode_provider_core::retry_after::retry_delay(
                    attempt,
                    RETRY_BASE_DELAY_MS,
                    next_retry_delay.take(),
                );
                if while_consumer_open(&tx, tokio::time::sleep(delay))
                    .await
                    .is_none()
                {
                    return;
                }
                jcode_base::logging::info(&format!(
                    "Retrying OpenAI API request (attempt {}/{})",
                    attempt + 1,
                    MAX_RETRIES
                ));
            }
            skip_backoff_once = false;

            let transport = if force_https_for_request {
                OpenAITransport::HTTPS
            } else {
                match transport_mode {
                    OpenAITransportMode::HTTPS => OpenAITransport::HTTPS,
                    OpenAITransportMode::WebSocket => OpenAITransport::WebSocket,
                    OpenAITransportMode::Auto => {
                        if !OpenAIProvider::should_prefer_websocket(&model_for_transport) {
                            OpenAITransport::HTTPS
                        } else if let Some(remaining) =
                            websocket_cooldown_remaining(&websocket_cooldowns, &model_for_transport)
                                .await
                        {
                            jcode_base::logging::info(&format!(
                                "OpenAI websocket cooldown active for model='{}' ({}s remaining); using HTTPS",
                                model_for_transport,
                                remaining.as_secs()
                            ));
                            emit_status_detail(
                                &tx,
                                format!("https cooldown {}", format_status_duration(remaining)),
                            )
                            .await;
                            OpenAITransport::HTTPS
                        } else {
                            OpenAITransport::WebSocket
                        }
                    }
                }
            };

            let transport_label = transport.as_str();
            let attempt_started = Instant::now();
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Info,
                "attempt_start",
                vec![
                    ("model", model_for_transport.clone()),
                    ("attempt", (attempt + 1).to_string()),
                    ("max_attempts", MAX_RETRIES.to_string()),
                    ("transport", transport_label.to_string()),
                    ("transport_mode", transport_mode.as_str().to_string()),
                    ("forced_https", force_https_for_request.to_string()),
                ],
            );
            jcode_base::logging::info(&format!(
                "OpenAI stream attempt {}/{} using transport '{}'; model='{}'; mode='{}'",
                attempt + 1,
                MAX_RETRIES,
                transport_label,
                model_for_transport,
                transport_mode.as_str()
            ));

            let use_websocket = matches!(transport, OpenAITransport::WebSocket);
            // Track whether this attempt streams replay-visible output
            // so a mid-stream transport fault can roll the partial
            // output back on the consumer before the retry (or HTTPS
            // fallback) replays the response from the top.
            let (attempt_tx, attempt_guard) =
                jcode_provider_core::attempt_tracker::track_attempt_output(tx.clone());
            let result = if use_websocket {
                stream_response_websocket_persistent(
                    Arc::clone(&credentials),
                    account_pin.clone(),
                    &request,
                    attempt_tx,
                    Arc::clone(&persistent_ws),
                    input_item_count,
                )
                .await
            } else {
                // Retries use a fresh unpooled client: the fault that
                // broke attempt N (e.g. TLS BadRecordMac from a
                // corrupting middlebox) may also have poisoned other
                // idle pooled connections opened through the same
                // path, so reusing the shared pool can fail
                // identically. A fresh client guarantees a brand-new
                // TCP+TLS connection. (Websocket attempts always dial
                // a new connection already.)
                let attempt_client = if attempt == 0 {
                    client.clone()
                } else {
                    jcode_provider_core::fresh_transport_client()
                };
                stream_response_explicit(
                    attempt_client,
                    Arc::clone(&credentials),
                    account_pin.clone(),
                    &request,
                    if force_https_for_request {
                        let reason = last_error
                            .as_ref()
                            .map(|error: &anyhow::Error| {
                                summarize_websocket_fallback_reason(&error.to_string())
                            })
                            .unwrap_or("websocket error");
                        format!("https fallback: {}", reason)
                    } else if let Some(remaining) =
                        websocket_cooldown_remaining(&websocket_cooldowns, &model_for_transport)
                            .await
                    {
                        format!("https cooldown {}", format_status_duration(remaining))
                    } else {
                        "https".to_string()
                    },
                    attempt_tx,
                    None,
                    video.as_ref(),
                    persistent_fallback.take(),
                )
                .await
            };
            let failure = result.as_ref().err().map(OpenAIStreamFailure::detail);
            let Some(saw_output) = attempt_guard.finish_checked(&tx, failure.as_deref()).await
            else {
                return;
            };

            match result {
                Err(OpenAIStreamFailure::OpaqueWsRejection) => {
                    recover_opaque_ws_rejection(
                        Arc::clone(&credentials),
                        account_pin.clone(),
                        &request,
                        &tx,
                    )
                    .await;
                    return;
                }
                Ok(()) => {
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Info,
                        "attempt_success",
                        vec![
                            ("model", model_for_transport.clone()),
                            ("attempt", (attempt + 1).to_string()),
                            ("transport", transport_label.to_string()),
                            (
                                "elapsed_ms",
                                attempt_started.elapsed().as_millis().to_string(),
                            ),
                        ],
                    );
                    if use_websocket {
                        record_websocket_success(
                            &websocket_cooldowns,
                            &websocket_failure_streaks,
                            &model_for_transport,
                        )
                        .await;
                    }
                    return;
                }
                Err(OpenAIStreamFailure::FallbackToHttps(error)) => {
                    let elapsed_ms = attempt_started.elapsed().as_millis();
                    let reason = summarize_websocket_fallback_reason(&error.to_string());
                    let fallback_reason = classify_websocket_fallback_reason(&error.to_string());
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Warn,
                        "fallback_to_https",
                        vec![
                            ("model", model_for_transport.clone()),
                            ("attempt", (attempt + 1).to_string()),
                            ("transport", transport_label.to_string()),
                            ("reason", reason.to_string()),
                            ("fallback_reason", fallback_reason.summary().to_string()),
                            ("elapsed_ms", elapsed_ms.to_string()),
                        ],
                    );
                    jcode_base::logging::warn(&format!(
                        "WebSocket fallback after {}ms: {}",
                        elapsed_ms, error
                    ));
                    emit_status_detail(&tx, format!("https fallback: {}", reason)).await;
                    if saw_output {
                        // Partial output already reached the consumer
                        // before the websocket fault; roll it back so
                        // the HTTPS replay renders cleanly instead of
                        // duplicating.
                        send_best_effort(
                            &tx,
                            Ok(StreamEvent::RetryRollback {
                                attempt: attempt + 2,
                                max: MAX_RETRIES,
                            }),
                        )
                        .await;
                    }
                    force_https_for_request = true;
                    if let Some(notice) = retry_diagnostics.record(&format!("{error:#}")) {
                        emit_status_detail(&tx, notice).await;
                    }
                    skip_backoff_once = true;
                    if matches!(transport_mode, OpenAITransportMode::Auto) {
                        let (streak, cooldown) = record_websocket_fallback(
                            &websocket_cooldowns,
                            &websocket_failure_streaks,
                            &model_for_transport,
                            fallback_reason,
                        )
                        .await;
                        jcode_base::logging::warn(&format!(
                            "OpenAI websocket backoff for model='{}': reason='{}' streak={} cooldown={}s",
                            model_for_transport,
                            fallback_reason.summary(),
                            streak,
                            cooldown.as_secs()
                        ));
                    }
                    // A failed fresh attempt never published its socket.
                    // Persistent reuse already invalidates under its own
                    // lock. Clearing here could erase a replacement
                    // connection successfully published by another turn.
                    last_error = Some(error);
                    continue;
                }
                Err(
                    OpenAIStreamFailure::Other(error)
                    | OpenAIStreamFailure::TenantPlanRejected(error),
                ) => {
                    let overload_notice = retry_diagnostics.record(&format!("{error:#}"));
                    let elapsed_ms = attempt_started.elapsed().as_millis();
                    // Full anyhow chain ({:#}) so a send-level transport
                    // cause wrapped behind `.context("Failed to send
                    // request to OpenAI API")` (e.g. TLS BadRecordMac) is
                    // visible to the retry classifier.
                    let error_str = format!("{error:#}").to_lowercase();
                    let hint = jcode_provider_core::retry_after::retry_after_from_error(&error);
                    if is_retryable_error_with_hint(&error_str, hint) && attempt + 1 < MAX_RETRIES {
                        if saw_output {
                            // Partial output already reached the
                            // consumer; roll it back so the retried
                            // response replays cleanly instead of
                            // duplicating.
                            send_best_effort(
                                &tx,
                                Ok(StreamEvent::RetryRollback {
                                    attempt: attempt + 2,
                                    max: MAX_RETRIES,
                                }),
                            )
                            .await;
                        }
                        log_openai_stream_lifecycle(
                            jcode_base::logging::LogLevel::Warn,
                            "retry_scheduled",
                            vec![
                                ("model", model_for_transport.clone()),
                                ("attempt", (attempt + 1).to_string()),
                                ("next_attempt", (attempt + 2).to_string()),
                                ("transport", transport_label.to_string()),
                                ("error", error.to_string()),
                                ("elapsed_ms", elapsed_ms.to_string()),
                            ],
                        );
                        // A durable UI notice is a transcript fence. It
                        // must follow rollback of this failed attempt.
                        if let Some(notice) = overload_notice {
                            emit_status_detail(&tx, notice).await;
                        }
                        jcode_base::logging::info(&format!(
                            "Transient error after {}ms, will retry: {}",
                            elapsed_ms, error
                        ));
                        next_retry_delay = hint;
                        last_error = Some(error);
                        continue;
                    }
                    log_openai_stream_lifecycle(
                        jcode_base::logging::LogLevel::Error,
                        "attempt_failed",
                        vec![
                            ("model", model_for_transport.clone()),
                            ("attempt", (attempt + 1).to_string()),
                            ("transport", transport_label.to_string()),
                            ("will_retry", "false".to_string()),
                            ("error", error.to_string()),
                            ("elapsed_ms", elapsed_ms.to_string()),
                        ],
                    );
                    if let Some(notice) = overload_notice {
                        emit_status_detail(&tx, notice).await;
                    }
                    // A tool schema OpenAI rejects fails every turn, not
                    // just this one, and one bad construct invalidates
                    // the whole catalog (#446, #543, #687, #711, #713).
                    // Learn what it refused so the user's next request
                    // omits it, instead of every request failing until
                    // a release adds the keyword to a list. Learning,
                    // not retrying: this loop owns its own retry and
                    // backoff, and a second retry inside it would double
                    // attempts against a possibly rate-limited endpoint.
                    let error = match jcode_schema_dialect::learn_from_error(
                        &error.to_string(),
                        &jcode_schema_dialect::registry::OPENAI,
                    ) {
                        Some(explanation) => {
                            jcode_base::logging::warn(&format!(
                                "OpenAI tool-schema rejection: {explanation}"
                            ));
                            error.context(explanation)
                        }
                        None => error,
                    };
                    send_best_effort(&tx, Err(retry_diagnostics.annotate(error))).await;
                    return;
                }
            }
        }

        // All retries exhausted
        if let Some(e) = last_error {
            log_openai_stream_lifecycle(
                jcode_base::logging::LogLevel::Error,
                "retries_exhausted",
                vec![
                    ("model", model_for_transport.clone()),
                    ("max_attempts", MAX_RETRIES.to_string()),
                    ("error", e.to_string()),
                ],
            );
            send_best_effort(
                &tx,
                Err(retry_diagnostics.annotate(anyhow::anyhow!(
                    "Failed after {} retries: {}",
                    MAX_RETRIES,
                    e
                ))),
            )
            .await;
        }
    }
}
