// Purpose: Buffer partial SSE lines, assemble data events and decode wrapped Code Assist or bare Developer API frames.
// Invariants: Handle CRLF and trailing data, suppress empty and DONE frames and surface inline JSON errors before decoding.
// Outbound module/file tree:
// crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-gemini/src/stream/sse.rs
// ├── crates/jcode-provider-gemini-runtime/src/generate.rs
// ├── crates/jcode-provider-gemini-runtime/src/lib_provider_impl.rs
// ├── crates/jcode-provider-gemini/src/stream.rs
// └── crates/jcode-provider-gemini/src/stream/tests.rs
use crate::{CodeAssistGenerateResponse, VertexGenerateContentResponse};
use anyhow::Result;

/// Wire framing used by the SSE endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeminiSseEnvelope {
    /// Cloud Code / Antigravity `v1internal:streamGenerateContent?alt=sse`,
    /// where each SSE `data:` frame is a [`CodeAssistGenerateResponse`]
    /// (`{"response": {...}, "traceId": "..."}`).
    CodeAssist,
    /// Official Gemini Developer API `v1beta/models/{model}:streamGenerateContent?alt=sse`,
    /// where each SSE `data:` frame is a bare [`VertexGenerateContentResponse`].
    DeveloperApi,
}

/// Incremental Server-Sent Events parser for `streamGenerateContent?alt=sse`.
///
/// Feed UTF-8 text decoded from HTTP body chunks (using a UTF-8 stream decoder
/// so multi-byte codepoints split across chunks are preserved). Emits one
/// string per complete non-empty SSE `data:` event.
#[derive(Debug, Default)]
pub struct GeminiSseParser {
    line_buf: String,
    data_lines: Vec<String>,
}

impl GeminiSseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a UTF-8 text chunk and return all complete SSE `data` payloads.
    pub fn push(&mut self, chunk: &str) -> Vec<String> {
        let mut events = Vec::new();
        self.line_buf.push_str(chunk);
        while let Some(pos) = self.line_buf.find('\n') {
            let line = self.line_buf[..pos].trim_end_matches('\r').to_string();
            self.line_buf.drain(..=pos);
            if let Some(payload) = self.process_line(&line) {
                events.push(payload);
            }
        }
        events
    }

    /// Flush any trailing line/event at EOF.
    pub fn finish(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        if !self.line_buf.is_empty() {
            let line = std::mem::take(&mut self.line_buf);
            let trimmed = line.trim_end_matches('\r');
            if let Some(payload) = self.process_line(trimmed) {
                events.push(payload);
            }
        }
        if let Some(payload) = self.flush_event() {
            events.push(payload);
        }
        events
    }

    fn process_line(&mut self, line: &str) -> Option<String> {
        if line.is_empty() {
            return self.flush_event();
        }
        if line.starts_with(':') {
            return None;
        }
        if let Some(rest) = line.strip_prefix("data:") {
            let value = rest.strip_prefix(' ').unwrap_or(rest);
            self.data_lines.push(value.to_string());
        }
        None
    }

    fn flush_event(&mut self) -> Option<String> {
        if self.data_lines.is_empty() {
            return None;
        }
        let joined = self.data_lines.join("\n");
        self.data_lines.clear();
        let trimmed = joined.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            return None;
        }
        Some(joined)
    }
}

/// Decode a single SSE `data` JSON payload into a [`VertexGenerateContentResponse`].
///
/// Surfaces inline errors at `error` or, for CodeAssist, `response.error` as `Err`.
pub fn decode_sse_chunk(
    envelope: GeminiSseEnvelope,
    data: &str,
) -> Result<Option<VertexGenerateContentResponse>> {
    // Only inspect protocol error slots, never model output or function arguments.
    let error_paths: &[&str] = match envelope {
        GeminiSseEnvelope::CodeAssist => &["/error", "/response/error"],
        GeminiSseEnvelope::DeveloperApi => &["/error"],
    };
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(data)
        && let Some(err_obj) = error_paths
            .iter()
            .filter_map(|path| value.pointer(path))
            .find(|err| !err.is_null())
    {
        if let Some(stop) = jcode_tool_types::recovery::error_envelope_stop(&value) {
            anyhow::bail!("{} Gemini stream error", stop.marker());
        }
        let message = err_obj
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err_obj.to_string());
        anyhow::bail!("Gemini stream error: {message}");
    }

    match envelope {
        GeminiSseEnvelope::CodeAssist => {
            let wrapped: CodeAssistGenerateResponse = serde_json::from_str(data)?;
            Ok(wrapped.response)
        }
        GeminiSseEnvelope::DeveloperApi => {
            let response: VertexGenerateContentResponse = serde_json::from_str(data)?;
            Ok(Some(response))
        }
    }
}
