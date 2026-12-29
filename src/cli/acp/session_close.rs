//! Purpose: Tell the daemon that the user closed a session this bridge has no working connection for.
//! Invariants: A running daemon decides what a close ends. Its files are changed here only when no daemon answers.
use super::*;

pub(super) fn close_request(id: u64, session_id: &str) -> Request {
    Request::Cancel {
        id,
        turn: None,
        close: Some(session_id.to_owned()),
        retry: false,
    }
}

/// Close a session over a connection of its own. The daemon may still run it,
/// for another client or for none. `Err` when a daemon runs but did not do it,
/// or when the disk keeps the session's wait.
pub(super) async fn close_unattached(session_id: &str) -> Result<()> {
    let request = close_request(1, session_id);
    match jcode_ext::one_shot_request(&request, |event| answer(1, &event)).await {
        Err(err) if err.is::<ConnectFailed>() && no_daemon(&err) => {
            crate::server::end_closed_session(session_id).await
        }
        result => result,
    }
}

#[derive(Debug)]
pub(super) struct WriteFailed;
impl std::fmt::Display for WriteFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("session close was not sent")
    }
}

#[derive(Debug)]
pub(super) struct ConnectFailed;
impl std::fmt::Display for ConnectFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("connecting to Jcode daemon")
    }
}

fn answer(expected: u64, event: &ServerEvent) -> Option<Result<()>> {
    match event {
        ServerEvent::SessionRetired { id } if *id == expected => Some(Ok(())),
        ServerEvent::Done { id } if *id == expected => Some(Err(anyhow::anyhow!(
            "Daemon did not confirm durable session close"
        ))),
        ServerEvent::Error { id, message, .. } if *id == expected => {
            Some(Err(anyhow::anyhow!(message.clone())))
        }
        _ => None,
    }
}

pub(super) type Reply = (u64, tokio::sync::oneshot::Sender<Result<()>>);

impl DaemonSession {
    pub(super) fn accept_close_reply(&self, event: &ServerEvent) -> bool {
        let mut slot = self
            .close_reply
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((id, _)) = slot.as_ref()
            && let Some(result) = answer(*id, event)
            && let Some((_, tx)) = slot.take()
        {
            if tx.send(result).is_err() {
                crate::logging::debug("Late close reply");
            }
            return true;
        }
        false
    }

    pub(super) async fn close_attached(&self) -> Result<()> {
        let id = self.next_id();
        let mut request = close_request(id, &self.session_id);
        if let Request::Cancel { turn, .. } = &mut request {
            *turn = self.daemon_open_turn();
        }
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        let slot = || {
            self.close_reply
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        *slot() = Some((id, tx));
        let result = async {
            for attempt in 0..=3 {
                match self.send(&request).await {
                    Err(error) if attempt < 3 && session_wire::not_sent(&error) => continue,
                    Err(error) if error.is::<WriteFailed>() => {
                        // Only the first write failed. A replacement daemon may
                        // own a different turn, so never send it a stale close.
                        match crate::server::connect_socket(&crate::server::socket_path()).await {
                            Err(connect) if no_daemon(&connect) => {
                                return crate::server::end_closed_session(&self.session_id).await;
                            }
                            _ => return Err(error),
                        }
                    }
                    Err(error) => return Err(error),
                    Ok(()) => break,
                }
            }
            tokio::time::timeout(self.control_timeout, async {
                loop {
                    tokio::select! {
                        biased;
                        reply=&mut rx=>return reply?,
                        read=self.queue_wire_frame(false)=>read?,
                    }
                }
            })
            .await?
        }
        .await;
        drop(slot().take());
        result
    }
}

#[cfg(test)]
#[test]
fn close_requires_matching_durable_receipt() {
    assert!(answer(4, &ServerEvent::SessionRetired { id: 3 }).is_none());
    assert!(matches!(
        answer(4, &ServerEvent::Done { id: 4 }),
        Some(Err(_))
    ));
    assert!(matches!(
        answer(4, &ServerEvent::SessionRetired { id: 4 }),
        Some(Ok(()))
    ));
}

fn no_daemon(error: &anyhow::Error) -> bool {
    use std::io::ErrorKind::{ConnectionRefused, NotFound};
    error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| matches!(io.kind(), ConnectionRefused | NotFound))
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// With no daemon the bridge ends the wait itself. While the disk keeps it,
    /// the closed session's request could run again, so the close failed.
    #[tokio::test]
    #[expect(clippy::await_holding_lock, reason = "env lock spans the test")]
    async fn a_close_says_when_the_disk_keeps_the_sessions_wait() {
        let _lock = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let _env = jcode_env::EnvVarGuard::set("JCODE_HOME", home.path());
        let _socket = jcode_env::EnvVarGuard::set("JCODE_SOCKET", home.path().join("none.sock"));
        let waits = home.path().join("provider-waits");
        std::fs::create_dir(&waits).unwrap();
        let name: String = "closed".bytes().map(|b| format!("{b:02x}")).collect();
        let record = waits.join(format!("{name}.json"));
        let state = json!({"session_id":"closed","generation":"g",
            "resume_at":"2026-12-24T18:00:00Z","quota_resumes_used":0,
            "overload_resumes_used":0,"kind":"UsageLimit","system_reminder":null});
        std::fs::write(&record, state.to_string()).unwrap();
        let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
        let (output, replies) = tokio::io::duplex(1 << 16);
        runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
        let mut replies = BufReader::new(replies).lines();
        for (mode, closes) in [(0o500, false), (0o700, true)] {
            std::fs::set_permissions(&waits, std::fs::Permissions::from_mode(mode)).unwrap();
            let close = JsonRpcMessage {
                id: Some(json!(2)),
                method: Some("session/close".into()),
                params: json!({"sessionId":"closed"}),
            };
            runtime.handle_session_close(close).await.unwrap();
            let reply = replies.next_line().await.unwrap().unwrap();
            let reply: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(reply.get("error").is_none(), closes, "{reply}");
            assert_eq!(record.exists(), !closes);
        }
    }
}

#[cfg(test)]
pub(super) async fn wait_removed(runtime: &AcpRuntime) {
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while runtime.sessions.lock().await.contains_key("fixture") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}
