// Purpose: Hold the gated provider and native socket helpers that the disconnect tests share, and test one-socket capability probes.
// Invariants: Requests that return an error fail the wait at once. Retention is checked after the old connection has closed.
// Outbound module/file tree:
// tests/e2e/disconnect.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/e2e/disconnect/abrupt.rs
// ├── tests/e2e/disconnect/desktop_handoff.rs
// ├── tests/e2e/disconnect/remote_turn.rs
// └── tests/e2e/test_support/mod.rs
//! Desktop and remote abrupt disconnects through the real server and durable storage.

use crate::test_support::*;
use jcode::session::SessionStatus;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

mod abrupt;
mod desktop_handoff;
mod remote_turn;

#[derive(Clone, Default)]
struct ReconnectProvider {
    finish: Arc<tokio::sync::Notify>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Provider for ReconnectProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume: Option<&str>,
    ) -> Result<EventStream> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Box::pin(stream::unfold(
            (0, Arc::clone(&self.finish)),
            |(step, finish)| async move {
                let event = match step {
                    0 => StreamEvent::TextDelta("before disconnect ".into()),
                    1 => {
                        finish.notified().await;
                        StreamEvent::TextDelta("after reconnect".into())
                    }
                    2 => StreamEvent::MessageEnd {
                        stop_reason: Some("end_turn".into()),
                    },
                    _ => return None,
                };
                Some((Ok(event), (step + 1, finish)))
            },
        )))
    }

    fn name(&self) -> &str {
        "reconnect-test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

async fn send_native<W: tokio::io::AsyncWrite + Unpin>(
    writer: &mut W,
    value: serde_json::Value,
) -> Result<()> {
    writer.write_all(format!("{value}\n").as_bytes()).await?;
    Ok(())
}

async fn native_until<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    predicate: impl Fn(&ServerEvent) -> bool,
) -> Result<Vec<ServerEvent>> {
    timeout(Duration::from_secs(10), async {
        let mut events = Vec::new();
        loop {
            let mut line = String::new();
            anyhow::ensure!(reader.read_line(&mut line).await? > 0, "unexpected EOF");
            let event = serde_json::from_str::<ServerEvent>(&line)?;
            if let ServerEvent::Error { message, .. } = &event {
                anyhow::bail!("native request failed: {message}");
            }
            let done = predicate(&event);
            events.push(event);
            if done {
                return Ok(events);
            }
        }
    })
    .await?
}

/// Observe durable retention after EOF, then reclaim the same idle live session.
async fn assert_retained_and_reconnect(socket: &std::path::Path, session_id: &str) -> Result<()> {
    // Give the old attachment's EOF cleanup a chance to run. Check throughout
    // the interval rather than accepting a single pre-cleanup Active snapshot.
    for _ in 0..25 {
        assert_eq!(Session::load(session_id)?.status, SessionStatus::Active);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let connection = server::connect_socket(socket).await?;
    let (reader, mut writer) = connection.into_split();
    let mut reader = BufReader::new(reader);
    send_native(
        &mut writer,
        serde_json::json!({
            "type":"subscribe", "id":61, "working_dir":std::env::current_dir()?,
            "target_session_id":session_id, "continue_on_disconnect":true,
            "client_has_local_history":false,
        }),
    )
    .await?;
    let events = native_until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 61 })).await?;
    anyhow::ensure!(
        events.iter().any(|e| matches!(e,
            ServerEvent::History {session_id: id, activity, ..}
                if id == session_id && activity.as_ref().is_none_or(|a| !a.is_processing)
        )),
        "reconnect must restore the same retained idle session"
    );
    assert_eq!(Session::load(session_id)?.status, SessionStatus::Active);
    drop((reader, writer));
    Ok(())
}

#[tokio::test]
async fn native_ping_ping_subscribe_history_keeps_one_socket() -> Result<()> {
    let _env = setup_test_env()?;
    let runtime = tempfile::tempdir()?;
    let socket = runtime.path().join("server.sock");
    let debug_socket = runtime.path().join("debug.sock");
    let server = server::Server::new_with_paths(
        Arc::new(MockProvider::new()),
        socket.clone(),
        debug_socket.clone(),
    );
    let handle = tokio::spawn(async move { server.run().await });
    let result = async {
        wait_for_server_ready(&socket, &debug_socket).await?;
        let connection = server::connect_socket(&socket).await?;
        let (reader, mut writer) = connection.into_split();
        let mut reader = BufReader::new(reader);
        for ping_id in [71, 72] {
            send_native(
                &mut writer,
                serde_json::json!({"type":"ping", "id":ping_id}),
            )
            .await?;
            native_until(&mut reader, |event| {
                matches!(event,
                    ServerEvent::Pong {id, native_ssh_protocol: Some(1), ..} if *id == ping_id
                )
            })
            .await?;
        }
        send_native(
            &mut writer,
            serde_json::json!({
                "type":"subscribe", "id":73, "working_dir":std::env::current_dir()?,
                "continue_on_disconnect":true,
            }),
        )
        .await?;
        let events = native_until(&mut reader, |event| {
            matches!(event, ServerEvent::Done { id: 73 })
        })
        .await?;
        let session_id = events
            .iter()
            .find_map(|event| match event {
                ServerEvent::SessionId { session_id } => Some(session_id.clone()),
                _ => None,
            })
            .context("subscribe after capability probes must create a session")?;
        send_native(
            &mut writer,
            serde_json::json!({"type":"get_history", "id":74}),
        )
        .await?;
        native_until(&mut reader, |event| {
            matches!(event,
                ServerEvent::History {id:74, session_id: id, ..} if id == &session_id
            )
        })
        .await?;
        drop((reader, writer));
        Ok(())
    }
    .await;
    abort_server_and_cleanup(&handle, &socket, &debug_socket);
    result
}
