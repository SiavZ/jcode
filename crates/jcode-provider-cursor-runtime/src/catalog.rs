// Purpose: Fetch JSON and protobuf model listings and merge live IDs with fallback and current selections.
// Invariants: Bound the agent response at four MiB, reject truncated fields and retain unique nonempty IDs.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/cursor.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── external: Cursor models and AgentService GetUsableModels [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/command.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use crate::agent_transport;
use anyhow::{Context, Result};
use jcode_base::auth::cursor as cursor_auth;
use jcode_base::provider::cursor::AVAILABLE_MODELS;
use serde::Deserialize;

const MODELS_API_URL: &str = "https://api.cursor.com/v0/models";
const MAX_AGENT_MODELS_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct CursorModelsResponse {
    #[serde(default)]
    models: Vec<String>,
}

/// Decode the model ids returned by Cursor's native
/// `agent.v1.AgentService/GetUsableModels` endpoint.
///
/// Cursor's CLI uses a raw protobuf unary response rather than the Connect
/// streaming envelope used by `Run`. The response contains repeated
/// `ModelDetails` messages in field 1, and `ModelDetails.model_id` is field 1.
/// Keep this parser deliberately small and forward-compatible: unknown fields
/// are skipped, while malformed/truncated input is rejected.
pub(super) fn decode_agent_models(mut payload: &[u8]) -> Result<Vec<String>> {
    if payload.len() >= 5 && (payload[0] == 0 || payload[0] == 1) {
        let framed_len =
            u32::from_be_bytes([payload[1], payload[2], payload[3], payload[4]]) as usize;
        if framed_len == payload.len().saturating_sub(5) {
            payload = &payload[5..];
        }
    }

    let mut models = Vec::new();
    for field in protobuf_fields(payload)? {
        if field.number != 1 || field.wire_type != 2 {
            continue;
        }
        let model_id = protobuf_fields(field.data)?
            .into_iter()
            .find(|nested| nested.number == 1 && nested.wire_type == 2)
            .and_then(|nested| match std::str::from_utf8(nested.data) {
                Ok(id) => Some(id),
                Err(err) => {
                    jcode_base::logging::debug(&format!("Skipping invalid Cursor model ID: {err}"));
                    None
                }
            })
            .map(str::trim)
            .filter(|model| !model.is_empty());
        if let Some(model) = model_id
            && !models.iter().any(|known| known == model)
        {
            models.push(model.to_string());
        }
    }
    Ok(models)
}

#[derive(Debug)]
struct ProtobufField<'a> {
    number: u64,
    wire_type: u8,
    data: &'a [u8],
}

fn protobuf_fields(mut payload: &[u8]) -> Result<Vec<ProtobufField<'_>>> {
    let mut fields = Vec::new();
    while !payload.is_empty() {
        let (tag, rest) = read_protobuf_varint(payload)?;
        payload = rest;
        let number = tag >> 3;
        let wire_type = (tag & 7) as u8;
        if number == 0 {
            anyhow::bail!("Cursor model catalog contained an invalid protobuf field number");
        }
        match wire_type {
            0 => {
                let (_, rest) = read_protobuf_varint(payload)?;
                payload = rest;
                fields.push(ProtobufField {
                    number,
                    wire_type,
                    data: &[],
                });
            }
            1 => {
                if payload.len() < 8 {
                    anyhow::bail!("Cursor model catalog protobuf was truncated");
                }
                payload = &payload[8..];
                fields.push(ProtobufField {
                    number,
                    wire_type,
                    data: &[],
                });
            }
            2 => {
                let (length, rest) = read_protobuf_varint(payload)?;
                let length = usize::try_from(length)
                    .context("Cursor model catalog protobuf length overflowed")?;
                if rest.len() < length {
                    anyhow::bail!("Cursor model catalog protobuf was truncated");
                }
                fields.push(ProtobufField {
                    number,
                    wire_type,
                    data: &rest[..length],
                });
                payload = &rest[length..];
            }
            5 => {
                if payload.len() < 4 {
                    anyhow::bail!("Cursor model catalog protobuf was truncated");
                }
                payload = &payload[4..];
                fields.push(ProtobufField {
                    number,
                    wire_type,
                    data: &[],
                });
            }
            _ => anyhow::bail!("Cursor model catalog used unsupported protobuf wire type"),
        }
    }
    Ok(fields)
}

fn read_protobuf_varint(payload: &[u8]) -> Result<(u64, &[u8])> {
    let mut value = 0u64;
    for (index, byte) in payload.iter().copied().enumerate() {
        if index >= 10 {
            anyhow::bail!("Cursor model catalog protobuf varint overflowed");
        }
        value |= u64::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            return Ok((value, &payload[index + 1..]));
        }
    }
    anyhow::bail!("Cursor model catalog protobuf varint was truncated")
}

pub(super) fn merge_cursor_models(dynamic: &[String], current: &str) -> Vec<String> {
    let mut merged = Vec::new();

    for model in dynamic {
        let trimmed = model.trim();
        if !trimmed.is_empty() && !merged.iter().any(|known| known == trimmed) {
            merged.push(trimmed.to_string());
        }
    }

    for model in AVAILABLE_MODELS {
        let trimmed = model.trim();
        if !trimmed.is_empty() && !merged.iter().any(|known| known == trimmed) {
            merged.push(trimmed.to_string());
        }
    }

    let current = current.trim();
    if !current.is_empty() && !merged.iter().any(|known| known == current) {
        merged.push(current.to_string());
    }

    merged
}

pub(super) enum CursorModelsAuth<'a> {
    ApiKey(&'a str),
    Bearer(&'a str),
}

pub(super) async fn fetch_available_models(
    client: &reqwest::Client,
    auth: CursorModelsAuth<'_>,
) -> Result<Vec<String>> {
    let request = client.get(MODELS_API_URL);
    let request = match auth {
        CursorModelsAuth::ApiKey(api_key) => request.basic_auth(api_key, Some("")),
        CursorModelsAuth::Bearer(access_token) => request.bearer_auth(access_token),
    };
    let response = request
        .send()
        .await
        .context("Failed to fetch Cursor model catalog")?;

    if !response.status().is_success() {
        let status = response.status();
        let body = jcode_base::util::http_error_body(response, "HTTP error").await;
        anyhow::bail!(
            "Cursor model catalog request failed ({}): {}",
            status,
            body.trim()
        );
    }

    let parsed: CursorModelsResponse = response
        .json()
        .await
        .context("Failed to decode Cursor model catalog response")?;
    Ok(parsed
        .models
        .into_iter()
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
        .collect())
}

pub(super) async fn fetch_agent_models(
    client: &reqwest::Client,
    access_token: &str,
) -> Result<Vec<String>> {
    let host = agent_transport::agent_host();
    let url = format!("https://{host}/agent.v1.AgentService/GetUsableModels");
    let response = client
        .post(url)
        .header("authorization", format!("Bearer {access_token}"))
        .header("content-type", "application/proto")
        .header("connect-protocol-version", "1")
        .header("x-ghost-mode", "true")
        .header("x-cursor-client-type", "cli")
        .header(
            "x-cursor-client-version",
            agent_transport::cli_client_version(),
        )
        .header(
            "x-session-id",
            cursor_auth::session_id_for_access_token(access_token),
        )
        .body(Vec::<u8>::new())
        .send()
        .await
        .context("Failed to fetch Cursor AgentService model catalog")?;

    if !response.status().is_success() {
        let status = response.status();
        let body = jcode_base::util::http_error_body(response, "HTTP error").await;
        anyhow::bail!(
            "Cursor AgentService model catalog request failed ({}): {}",
            status,
            body.trim()
        );
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_AGENT_MODELS_RESPONSE_BYTES)
    {
        anyhow::bail!("Cursor AgentService model catalog response exceeded 4 MiB");
    }
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .context("Failed to read Cursor AgentService model catalog")?
    {
        if body.len() as u64 + chunk.len() as u64 > MAX_AGENT_MODELS_RESPONSE_BYTES {
            anyhow::bail!("Cursor AgentService model catalog response exceeded 4 MiB");
        }
        body.extend_from_slice(&chunk);
    }
    decode_agent_models(&body)
}

pub(super) fn runtime_cursor_api_key() -> Option<String> {
    match cursor_auth::load_api_key() {
        Ok(key) => Some(key),
        Err(err) => {
            jcode_base::logging::debug(&format!("Cursor API key unavailable: {err}"));
            None
        }
    }
}
