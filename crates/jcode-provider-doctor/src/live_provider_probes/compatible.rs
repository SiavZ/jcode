// Purpose: Fetch chat-capable model IDs and verify completion, streamed output and tool arguments over HTTP.
// Invariants: Apply host-specific authentication and output caps, normalize Gemini IDs and allow only longer timeout overrides.
// Outbound module/file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/compatible.rs
// ├── crates/jcode-base/src/live_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: OpenAI-compatible models and chat completions [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-doctor/src/live_provider_probes/compatible.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_cerebras.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_opencode.rs
// ├── crates/jcode-provider-doctor/src/lifecycle_driver/tests/live_target.rs
// ├── crates/jcode-provider-doctor/src/live_provider_probes.rs
// └── crates/jcode-provider-doctor/src/live_provider_probes/tests.rs
use anyhow::{Context, ensure};
use jcode_base::provider_catalog::{OpenAiCompatibleProfile, ResolvedOpenAiCompatibleProfile};
use serde::Deserialize;

/// Resolve the per-request timeout for an OpenAI-compatible smoke probe.
///
/// Defaults to `default_secs` (the historical hard-coded values), but callers can
/// raise it via `JCODE_LIVE_SMOKE_TIMEOUT_SECS` for slow reasoning models (e.g.
/// NVIDIA's 550B Nemotron Ultra, which emits long hidden reasoning and can take
/// well over a minute to return a single completion). The override applies a floor
/// so it can only extend, never shorten, the built-in deadline.
fn smoke_timeout(default_secs: u64) -> std::time::Duration {
    let secs = match jcode_env::var("JCODE_LIVE_SMOKE_TIMEOUT_SECS") {
        Ok(raw) => raw.trim().parse::<u64>().unwrap_or_else(|err| {
            eprintln!("Ignoring invalid JCODE_LIVE_SMOKE_TIMEOUT_SECS: {err}");
            default_secs
        }),
        Err(std::env::VarError::NotPresent) => default_secs,
        Err(std::env::VarError::NotUnicode(_)) => {
            eprintln!("Ignoring non-Unicode JCODE_LIVE_SMOKE_TIMEOUT_SECS");
            default_secs
        }
    };
    std::time::Duration::from_secs(secs.max(default_secs))
}

/// Apply the right auth headers for a resolved OpenAI-compatible profile.
///
/// Most providers use `Authorization: Bearer <key>`. Anthropic's
/// OpenAI-compatible endpoints authenticate with `x-api-key` plus a required
/// `anthropic-version` header and reject Bearer auth (401), so key off the
/// resolved host. Keep this delegated to the shared helper used by the other
/// OpenAI-compatible probes so their authentication cannot drift apart.
fn apply_provider_auth(
    request: reqwest::RequestBuilder,
    resolved: &ResolvedOpenAiCompatibleProfile,
    api_key: &str,
) -> reqwest::RequestBuilder {
    jcode_base::provider_catalog::apply_openai_compatible_catalog_auth(
        request,
        &resolved.api_base,
        api_key,
    )
}

/// Set an output-token cap on a chat-completions body using the parameter name
/// the provider accepts. OpenAI's newer models (gpt-5.x) reject the legacy
/// `max_tokens` and require `max_completion_tokens`; most OpenAI-compatible and
/// Anthropic endpoints still take `max_tokens`. Keying off the resolved host
/// keeps the live probes one round-trip without provider-specific retries.
fn set_output_token_cap(
    body: &mut serde_json::Value,
    resolved: &ResolvedOpenAiCompatibleProfile,
    cap: u32,
) {
    let key = if resolved
        .api_base
        .to_ascii_lowercase()
        .contains("api.openai.com")
    {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    body[key] = serde_json::json!(cap);
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleModelsResponse {
    #[serde(default)]
    data: Vec<OpenAiCompatibleModelInfo>,
}

#[derive(Debug, Deserialize)]
struct OpenAiCompatibleModelInfo {
    id: String,
}

pub async fn fetch_live_openai_compatible_models(
    profile: OpenAiCompatibleProfile,
    api_key: &str,
) -> anyhow::Result<Vec<String>> {
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    let url = format!("{}/models", resolved.api_base.trim_end_matches('/'));
    let request = jcode_base::provider::shared_http_client().get(&url);
    let request = apply_provider_auth(request, &resolved, api_key);
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), request.send())
        .await
        .context("timed out fetching live model catalog")?
        .with_context(|| {
            format!(
                "fetch live {} model catalog from {url}",
                resolved.display_name
            )
        })?;
    let status = response.status();
    let body = response.text().await.with_context(|| {
        format!(
            "read live {} response (HTTP {status})",
            resolved.display_name
        )
    })?;
    ensure!(
        status.is_success(),
        "{} live model catalog failed (HTTP {}): {}",
        resolved.display_name,
        status,
        body.trim()
    );

    let parsed: OpenAiCompatibleModelsResponse = serde_json::from_str(&body)
        .with_context(|| format!("parse live {} model catalog", resolved.display_name))?;
    let models = parsed
        .data
        .into_iter()
        .map(|model| normalize_openai_compatible_model_id(&resolved, model.id.trim()))
        .filter(|model| {
            !model.is_empty()
                && jcode_base::provider_catalog::openai_compatible_profile_model_supports_chat(
                    resolved.id.as_str(),
                    model,
                )
        })
        .collect::<Vec<_>>();
    ensure!(
        !models.is_empty(),
        "{} live model catalog returned no models",
        resolved.display_name
    );
    Ok(models)
}

/// Normalize a model id returned by a provider's `/models` endpoint into the
/// bare id jcode uses for routing and coverage keys.
///
/// Google's OpenAI-compatible Gemini surface returns ids prefixed with
/// `models/` (e.g. `models/gemini-2.5-flash`); chat/stream/tool calls accept
/// either form, but the coverage ledger and picker want the bare name so the
/// pair lines up with the native `gemini` provider's models.
pub(super) fn normalize_openai_compatible_model_id(
    resolved: &ResolvedOpenAiCompatibleProfile,
    model: &str,
) -> String {
    if resolved
        .api_base
        .to_ascii_lowercase()
        .contains("generativelanguage.googleapis.com")
    {
        return model.trim_start_matches("models/").to_string();
    }
    model.to_string()
}

pub async fn run_live_openai_compatible_smoke(
    profile: OpenAiCompatibleProfile,
    api_key: &str,
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    let url = format!(
        "{}/chat/completions",
        resolved.api_base.trim_end_matches('/')
    );
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": "Reply with exactly AUTH_TEST_OK and nothing else."}
        ],
        "stream": false
    });
    let request = jcode_base::provider::shared_http_client()
        .post(&url)
        .json(&body);
    let request = apply_provider_auth(request, &resolved, api_key);
    let response = tokio::time::timeout(smoke_timeout(30), request.send())
        .await
        .context("timed out running live smoke completion")?
        .with_context(|| format!("run live {} smoke completion", resolved.display_name))?;
    let status = response.status();
    let text = response.text().await.with_context(|| {
        format!(
            "read live {} response (HTTP {status})",
            resolved.display_name
        )
    })?;
    ensure!(
        status.is_success(),
        "{} live smoke failed (HTTP {}): {}",
        resolved.display_name,
        status,
        text.trim()
    );
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("parse live {} smoke response", resolved.display_name))?;
    let content = parsed
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(|content| content.as_str())
        .context("live smoke response missing message content")?
        .trim();
    ensure!(
        content.contains("AUTH_TEST_OK"),
        "{} live smoke returned unexpected content: {:?}",
        resolved.display_name,
        content
    );
    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::NON_STREAMING_CHAT_COMPLETION,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("http_status", serde_json::json!(status.as_u16()))
    .with_evidence("matched_expected_content", serde_json::json!(true));
    for key in ["id", "model", "usage", "cost"] {
        if let Some(value) = parsed.get(key) {
            stage = stage.with_evidence(key, value.clone());
        }
    }
    Ok(stage)
}

pub async fn run_live_openai_compatible_stream_smoke(
    profile: OpenAiCompatibleProfile,
    api_key: &str,
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    let url = format!(
        "{}/chat/completions",
        resolved.api_base.trim_end_matches('/')
    );
    let body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": "Reply with exactly STREAM_TEST_OK and nothing else."}
        ],
        "stream": true,
        "stream_options": {"include_usage": true}
    });
    let request = jcode_base::provider::shared_http_client()
        .post(&url)
        .json(&body);
    let request = apply_provider_auth(request, &resolved, api_key);
    let response = tokio::time::timeout(smoke_timeout(45), request.send())
        .await
        .context("timed out running live stream smoke completion")?
        .with_context(|| format!("run live {} stream smoke completion", resolved.display_name))?;
    let status = response.status();
    let text = response.text().await.with_context(|| {
        format!(
            "read live {} response (HTTP {status})",
            resolved.display_name
        )
    })?;
    ensure!(
        status.is_success(),
        "{} live stream smoke failed (HTTP {}): {}",
        resolved.display_name,
        status,
        text.trim()
    );

    let mut content = String::new();
    let mut chunk_count = 0usize;
    let mut finish_reason = serde_json::Value::Null;
    let mut usage = serde_json::Value::Null;
    for line in text.lines() {
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        if data.is_empty() {
            continue;
        }
        let parsed: serde_json::Value = serde_json::from_str(data)
            .with_context(|| format!("parse live {} stream chunk", resolved.display_name))?;
        chunk_count += 1;
        if let Some(reported) = parsed.get("usage").filter(|usage| !usage.is_null()) {
            usage = reported.clone();
        }
        if let Some(delta) = parsed
            .get("choices")
            .and_then(|choices| choices.get(0))
            .and_then(|choice| choice.get("delta"))
            && let Some(part) = delta.get("content").and_then(|content| content.as_str())
        {
            content.push_str(part);
        }
        if let Some(reason) = parsed
            .get("choices")
            .and_then(|choices| choices.get(0))
            .and_then(|choice| choice.get("finish_reason"))
            .filter(|reason| !reason.is_null())
        {
            finish_reason = reason.clone();
        }
    }
    ensure!(
        content.contains("STREAM_TEST_OK"),
        "{} live stream smoke returned unexpected content: {:?}",
        resolved.display_name,
        content
    );
    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::STREAMING_CHAT_COMPLETION,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("http_status", serde_json::json!(status.as_u16()))
    .with_evidence("chunk_count", serde_json::json!(chunk_count))
    .with_evidence("finish_reason", finish_reason)
    .with_evidence("matched_expected_content", serde_json::json!(true));
    if !usage.is_null() {
        stage = stage.with_evidence("usage", usage);
    }
    Ok(stage)
}

pub async fn run_live_openai_compatible_tool_smoke(
    profile: OpenAiCompatibleProfile,
    api_key: &str,
    model: &str,
) -> anyhow::Result<jcode_base::live_tests::LiveVerificationStage> {
    let started = std::time::Instant::now();
    let resolved = jcode_base::provider_catalog::resolve_openai_compatible_profile(profile);
    let url = format!(
        "{}/chat/completions",
        resolved.api_base.trim_end_matches('/')
    );
    let tool_name = "auth_tool_probe";
    let mut body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "user", "content": "Call the auth_tool_probe tool now. Do not answer in text."}
        ],
        "tools": [
            {
                "type": "function",
                "function": {
                    "name": tool_name,
                    "description": "A no-op live auth/tool-call smoke-test tool.",
                    "parameters": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": false
                    }
                }
            }
        ],
        "stream": false
    });
    // Reasoning models can consume hundreds of hidden tokens before emitting a
    // tool call. Leave enough room to test the tool path rather than truncation.
    set_output_token_cap(&mut body, &resolved, 1_024);
    if !resolved.api_base.contains("fptcloud.com") {
        body["tool_choice"] = serde_json::json!("auto");
    }
    let request = jcode_base::provider::shared_http_client()
        .post(&url)
        .json(&body);
    let request = apply_provider_auth(request, &resolved, api_key);
    let response = tokio::time::timeout(smoke_timeout(45), request.send())
        .await
        .context("timed out running live tool-call smoke completion")?
        .with_context(|| format!("run live {} tool-call smoke", resolved.display_name))?;
    let status = response.status();
    let text = response.text().await.with_context(|| {
        format!(
            "read live {} response (HTTP {status})",
            resolved.display_name
        )
    })?;
    ensure!(
        status.is_success(),
        "{} live tool-call smoke failed (HTTP {}): {}",
        resolved.display_name,
        status,
        text.trim()
    );
    let parsed: serde_json::Value = serde_json::from_str(&text).with_context(|| {
        format!(
            "parse live {} tool-call smoke response",
            resolved.display_name
        )
    })?;
    let tool_call = parsed
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("tool_calls"))
        .and_then(|tool_calls| tool_calls.get(0))
        .with_context(|| {
            format!(
                "{} live tool-call smoke returned no tool calls: {}",
                resolved.display_name,
                jcode_base::util::truncate_str(text.trim(), 1200)
            )
        })?;
    let function = tool_call
        .get("function")
        .and_then(|function| function.as_object())
        .context("live tool-call smoke response missing function object")?;
    let returned_name = function
        .get("name")
        .and_then(|name| name.as_str())
        .context("live tool-call smoke response missing function name")?;
    ensure!(
        returned_name == tool_name,
        "{} live tool-call smoke returned unexpected tool name {:?}",
        resolved.display_name,
        returned_name
    );
    let arguments = function
        .get("arguments")
        .and_then(|arguments| arguments.as_str())
        .context("live tool-call smoke response missing string arguments")?;
    let parsed_arguments = jcode_base::message::ToolCall::parse_streamed_input_to_object(arguments);
    ensure!(
        parsed_arguments.is_object(),
        "{} live tool-call smoke returned non-object tool arguments: {:?}",
        resolved.display_name,
        arguments
    );
    let choice = parsed
        .get("choices")
        .and_then(|choices| choices.get(0))
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let mut stage = jcode_base::live_tests::LiveVerificationStage::passed(
        jcode_base::live_tests::checkpoints::TOOL_CALL_PARSE,
    )
    .with_duration_ms(started.elapsed().as_millis() as u64)
    .with_evidence("http_status", serde_json::json!(status.as_u16()))
    .with_evidence("tool_name", serde_json::json!(returned_name))
    .with_evidence("tool_arguments", parsed_arguments)
    .with_evidence(
        "finish_reason",
        choice
            .get("finish_reason")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    );
    for key in ["id", "model", "usage", "cost"] {
        if let Some(value) = parsed.get(key) {
            stage = stage.with_evidence(key, value.clone());
        }
    }
    Ok(stage)
}
