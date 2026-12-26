// Purpose: Exchange bounded JSON lines and translate matching session notifications into agent events.
// Invariants: Match response IDs, decline interactive permissions, separate context occupancy from token usage and avoid replay on 503.
// Outbound module/file tree:
// crates/jcode-provider-antigravity-runtime/src/rpc.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-antigravity-runtime/src/rpc.rs
// ├── crates/jcode-provider-antigravity-runtime/src/antigravity_tests.rs
// ├── crates/jcode-provider-antigravity-runtime/src/lib.rs
// └── crates/jcode-provider-antigravity-runtime/src/transport.rs
use anyhow::{Context, Result, ensure};
use jcode_message_types::StreamEvent;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::mpsc,
};

const MAX_MESSAGE: usize = 1024 * 1024;
pub(super) const MAX_PROMPT_BYTES: usize = 24 * 1024 * 1024;
const MAX_OUTGOING_MESSAGE: usize = MAX_PROMPT_BYTES + 64 * 1024;

#[derive(Debug)]
pub(super) struct ServiceUnavailable;
impl std::fmt::Display for ServiceUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Antigravity upstream service unavailable (HTTP 503). The request was not automatically replayed. Check tool progress before resending.")
    }
}
impl std::error::Error for ServiceUnavailable {}

pub(super) struct Rpc<R, W> {
    reader: BufReader<R>,
    writer: W,
    next: u64,
    /// The last request got its answer, a refusal included. Without it the
    /// agent is gone or its output can no longer be matched to a request.
    pub answered: bool,
}
impl<R: tokio::io::AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin> Rpc<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader: BufReader::new(reader),
            writer,
            next: 0,
            answered: true,
        }
    }
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&value)?;
        ensure!(
            bytes.len() <= MAX_OUTGOING_MESSAGE,
            "ACP outgoing message exceeds size limit"
        );
        bytes.push(b'\n');
        self.writer.write_all(&bytes).await?;
        self.writer.flush().await?;
        Ok(())
    }
    async fn read(&mut self) -> Result<Value> {
        let mut bytes = Vec::new();
        loop {
            let available = self.reader.fill_buf().await?;
            ensure!(!available.is_empty(), "ACP subprocess closed stdout");
            let n = available
                .iter()
                .position(|b| *b == b'\n')
                .map(|n| n + 1)
                .unwrap_or(available.len());
            ensure!(
                bytes.len().saturating_add(n) <= MAX_MESSAGE,
                "ACP incoming message exceeds size limit"
            );
            let done = available[n - 1] == b'\n';
            bytes.extend_from_slice(&available[..n]);
            self.reader.consume(n);
            if done {
                break;
            }
        }
        let value: Value = serde_json::from_slice(&bytes).context("Invalid ACP JSON")?;
        ensure!(value["jsonrpc"] == "2.0", "Invalid ACP JSON-RPC envelope");
        Ok(value)
    }
    pub async fn request(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
        tx: Option<&mpsc::Sender<Result<StreamEvent>>>,
    ) -> Result<Value> {
        self.next += 1;
        self.answered = false;
        let id = self.next;
        let mut titles = std::collections::HashMap::<String, String>::new();
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        loop {
            let message = self.read().await?;
            if let Some(method) = message["method"].as_str() {
                if let Some(id) = message.get("id") {
                    let response = if method == "session/request_permission" {
                        // Do not silently authorize destructive operations. agy settings
                        // govern automatic approvals, interactive approvals fail closed.
                        if let Some(tx) = tx {
                            tx.send(Ok(StreamEvent::StatusDetail { detail: "Antigravity permission request declined. Configure approvals in the official agy CLI settings".into() })).await.context("ACP stream closed")?;
                        }
                        json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}})
                    } else {
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Client method not supported"}})
                    };
                    self.send(response).await?;
                } else if method == "session/update"
                    && session.is_some()
                    && message["params"]["sessionId"].as_str() == session
                {
                    let update = &message["params"]["update"];
                    // ACP reports occupied context, not billable input/output tokens.
                    // Keep it separate from TokenUsage and account quota.
                    if update["sessionUpdate"] == "usage_update"
                        && let (Some(tx), Some(used), Some(size)) =
                            (tx, update["used"].as_u64(), update["size"].as_u64())
                    {
                        tx.send(Ok(StreamEvent::StatusDetail {
                            detail: format!("Antigravity context: {used}/{size} tokens"),
                        }))
                        .await
                        .context("ACP stream closed")?;
                    }
                    if matches!(
                        update["sessionUpdate"].as_str(),
                        Some("tool_call" | "tool_call_update")
                    ) && let Some(tx) = tx
                    {
                        let id = update["toolCallId"].as_str();
                        let title = update["title"].as_str();
                        if let (Some(id), Some(title)) = (id, title) {
                            titles.insert(id.into(), title.into());
                        }
                        let title = title
                            .or_else(|| id.and_then(|id| titles.get(id).map(String::as_str)))
                            .or(id)
                            .unwrap_or("native tool");
                        let status = update["status"].as_str().unwrap_or("updated");
                        tx.send(Ok(StreamEvent::StatusDetail {
                            detail: format!("Antigravity: {title} ({status})"),
                        }))
                        .await
                        .context("ACP stream closed")?;
                    }
                    if update["sessionUpdate"] == "agent_message_chunk"
                        && update["content"]["type"] == "text"
                        && let (Some(tx), Some(text)) = (tx, update["content"]["text"].as_str())
                    {
                        tx.send(Ok(StreamEvent::TextDelta(text.into())))
                            .await
                            .context("ACP stream closed")?;
                    }
                }
                continue;
            }
            ensure!(
                message.get("id") == Some(&json!(id)),
                "Unexpected ACP response id"
            );
            self.answered = true;
            if let Some(error) = message.get("error") {
                let code = error["code"].as_i64();
                let detail: String = error["message"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                if code == Some(503)
                    || error["data"]["status"].as_u64() == Some(503)
                    || error["data"]["code"].as_u64() == Some(503)
                    || detail
                        .split(|c: char| !c.is_ascii_alphanumeric())
                        .any(|word| word == "503")
                {
                    return Err(ServiceUnavailable.into());
                }
                if detail
                    .to_ascii_lowercase()
                    .contains("authentication required")
                {
                    anyhow::bail!(
                        "Antigravity is not signed in (ACP {method}: {detail}). Run `agy acp --login` (or /login antigravity) and resend"
                    );
                }
                if detail.is_empty() {
                    anyhow::bail!(
                        "ACP {method} failed (code {}). Check agy authentication and configuration",
                        code.map_or("unknown".into(), |c| c.to_string())
                    );
                }
                anyhow::bail!(
                    "ACP {method} failed: {detail} (code {}). Check agy authentication and configuration",
                    code.map_or("unknown".into(), |c| c.to_string())
                );
            }
            return message
                .get("result")
                .cloned()
                .context("ACP response omitted result");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn rpc_streams_only_agent_text_and_retains_transport_across_turns() {
        let (client, server) = tokio::io::duplex(8192);
        let (cr, cw) = tokio::io::split(client);
        let (sr, mut sw) = tokio::io::split(server);
        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(sr);
            for id in 1..=2 {
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                let req: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(req["method"], "session/prompt");
                assert_eq!(req["params"]["sessionId"], "own-session");
                assert_eq!(
                    req["params"]["prompt"],
                    json!([{"type":"text","text":format!("task {id}")}])
                );
                for (session, kind, text) in [
                    ("other", "agent_message_chunk", "wrong"),
                    ("own-session", "agent_thought_chunk", "private"),
                    ("own-session", "tool_call", "tool"),
                    ("own-session", "tool_call_update", "done"),
                    ("own-session", "agent_message_chunk", "hello"),
                ] {
                    let event = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":kind,"toolCallId":"42","title":(kind == "tool_call").then_some("Read file"),"content":{"type":"text","text":text}}}});
                    sw.write_all(format!("{event}\n").as_bytes()).await.unwrap();
                }
                for (session, used) in [
                    ("other", json!(800)),
                    ("own-session", json!("malformed")),
                    ("own-session", json!(123)),
                ] {
                    let event = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":session,"update":{"sessionUpdate":"usage_update","used":used,"size":1000}}});
                    sw.write_all(format!("{event}\n").as_bytes()).await.unwrap();
                }
                let response = json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":"end_turn"}});
                sw.write_all(format!("{response}\n").as_bytes())
                    .await
                    .unwrap();
            }
        });
        let mut rpc = Rpc::new(cr, cw);
        let (tx, mut rx) = mpsc::channel(8);
        for id in 1..=2 {
            let response = rpc.request("session/prompt", json!({"sessionId":"own-session","prompt":[{"type":"text","text":format!("task {id}")}]}), Some("own-session"), Some(&tx)).await.unwrap();
            assert_eq!(response["stopReason"], "end_turn");
            assert!(matches!(
                rx.recv().await.unwrap().unwrap(),
                StreamEvent::StatusDetail { detail } if detail.contains("Read file")
            ));
            assert!(
                matches!(rx.recv().await.unwrap().unwrap(), StreamEvent::StatusDetail { detail } if detail.contains("Read file"))
            );
            assert!(
                matches!(rx.recv().await.unwrap().unwrap(), StreamEvent::TextDelta(s) if s == "hello")
            );
            assert!(
                matches!(rx.recv().await.unwrap().unwrap(), StreamEvent::StatusDetail { detail } if detail == "Antigravity context: 123/1000 tokens")
            );
            assert!(rx.try_recv().is_err());
        }
        server.await.unwrap();
    }
    #[tokio::test]
    async fn malformed_rpc_errors_do_not_echo_secrets() {
        for bytes in [
            "",
            "not-json\n",
            "{}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-1,\"data\":\"secret\"}}\n",
        ] {
            let mut rpc = Rpc::new(bytes.as_bytes(), tokio::io::sink());
            let error = rpc
                .request("initialize", json!({}), None, None)
                .await
                .unwrap_err();
            assert!(!error.to_string().contains("secret"));
        }
    }
    #[tokio::test]
    async fn rejects_oversized_line_and_stalled_request_is_cancellable() {
        let bytes = vec![b'x'; 1024 * 1024 + 1];
        let mut rpc = Rpc::new(bytes.as_slice(), tokio::io::sink());
        assert!(
            rpc.request("initialize", json!({}), None, None)
                .await
                .unwrap_err()
                .to_string()
                .contains("size limit")
        );
        let (client, _server) = tokio::io::duplex(8192);
        let (r, w) = tokio::io::split(client);
        let mut rpc = Rpc::new(r, w);
        assert!(
            tokio::time::timeout(
                Duration::from_millis(10),
                rpc.request("initialize", json!({}), None, None)
            )
            .await
            .is_err()
        );
    }
}
