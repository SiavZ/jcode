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
    let asked = jcode_ext::one_shot_request(&request, |event| match event {
        ServerEvent::Done { .. } => Some(Ok(())),
        ServerEvent::Error { message, .. } => Some(Err(anyhow::anyhow!(message))),
        _ => None,
    });
    let Err(error) = asked.await else {
        return Ok(());
    };
    if !no_daemon(&error) {
        return Err(error);
    }
    crate::logging::debug(&format!("No daemon to close {session_id}: {error:#}"));
    // Either would send the closed session's request again.
    let ended = crate::server::stop_pending_resume(session_id);
    crate::server::end_closed_session(session_id).await;
    ended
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
