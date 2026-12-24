// Purpose: Test that a remote turn survives connection loss and can be reattached, left to finish or cancelled.
// Invariants: The provider is called exactly once and no prompt is replayed.
// Outbound module/file tree:
// tests/e2e/disconnect/remote_turn.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/e2e/disconnect.rs
// └── tests/e2e/test_support/mod.rs
use super::{ReconnectProvider, assert_retained_and_reconnect, native_until, send_native};
use crate::test_support::*;
use jcode::session::SessionStatus;
use tokio::io::{AsyncBufReadExt, BufReader};

#[derive(Clone, Copy)]
enum RemoteTurnEnd {
    Reattach,
    Detached,
    Cancel,
}

async fn remote_disconnect_turn(end: RemoteTurnEnd) -> Result<()> {
    let _env = setup_test_env()?;
    let runtime = tempfile::tempdir()?;
    let socket = runtime.path().join("server.sock");
    let debug_socket = runtime.path().join("debug.sock");
    let provider = ReconnectProvider::default();
    let server = server::Server::new_with_paths(
        Arc::new(provider.clone()),
        socket.clone(),
        debug_socket.clone(),
    );
    let handle = tokio::spawn(async move { server.run().await });
    let result = async {
        wait_for_server_ready(&socket, &debug_socket).await?;

        // Capability probing must not allocate a session. Old Pong payloads
        // deserialize but lack the feature marker required by the SSH bridge.
        let connection = server::connect_socket(&socket).await?;
        let (reader, mut writer) = connection.into_split();
        let mut reader = BufReader::new(reader);
        send_native(&mut writer, serde_json::json!({"type":"ping", "id":91})).await?;
        native_until(&mut reader, |e| {
            matches!(
                e,
                ServerEvent::Pong {
                    id: 91,
                    native_ssh_protocol: Some(1),
                    ..
                }
            )
        })
        .await?;
        drop((reader, writer));

        let not_a_directory = runtime.path().join("not-a-directory");
        std::fs::write(&not_a_directory, "file")?;
        for invalid in [runtime.path().join("missing"), not_a_directory] {
            let connection = server::connect_socket(&socket).await?;
            let (reader, mut writer) = connection.into_split();
            let mut reader = BufReader::new(reader);
            send_native(
                &mut writer,
                serde_json::json!({
                    "type":"subscribe", "id":92, "working_dir":invalid,
                    "continue_on_disconnect":true,
                }),
            )
            .await?;
            let mut line = String::new();
            timeout(Duration::from_secs(5), reader.read_line(&mut line)).await??;
            anyhow::ensure!(
                matches!(serde_json::from_str::<ServerEvent>(&line)?,
                    ServerEvent::Error {id:92, message, ..}
                        if message.contains("must exist and be a directory on the server")
                ),
                "invalid remote cwd must fail before publishing a session"
            );
        }

        let connection = server::connect_socket(&socket).await?;
        let (reader, mut writer) = connection.into_split();
        let mut reader = BufReader::new(reader);
        send_native(
            &mut writer,
            serde_json::json!({
                "type":"subscribe", "id":1, "working_dir":std::env::current_dir()?,
                "continue_on_disconnect":true, "client_instance_id":"remote-test",
            }),
        )
        .await?;
        let events =
            native_until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 1 })).await?;
        let session_id = events
            .iter()
            .find_map(|e| match e {
                ServerEvent::SessionId { session_id } => Some(session_id.clone()),
                _ => None,
            })
            .context("subscribe did not identify session")?;
        send_native(
            &mut writer,
            serde_json::json!({
                "type":"message", "id":2, "content":"finish exactly once",
            }),
        )
        .await?;
        native_until(&mut reader, |e| matches!(e, ServerEvent::TextDelta { .. })).await?;
        drop((reader, writer)); // Actual transport EOF while the provider is gated.

        if !matches!(end, RemoteTurnEnd::Detached) {
            // Repeated attachment loss must not destroy the original owner's
            // task. No client resends the prompt, and provider calls stay at one.
            for attempt in 0..2 {
                let connection = server::connect_socket(&socket).await?;
                let (reader, mut writer) = connection.into_split();
                let mut reader = BufReader::new(reader);
                send_native(
                    &mut writer,
                    serde_json::json!({
                        "type":"subscribe", "id":3, "working_dir":std::env::current_dir()?,
                        "target_session_id":session_id, "continue_on_disconnect":true,
                        "client_instance_id":"remote-test", "client_has_local_history":false,
                    }),
                )
                .await?;
                let events =
                    native_until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 3 })).await?;
                anyhow::ensure!(
                    events.iter().any(|e| matches!(e,
                        ServerEvent::History {session_id: id, activity: Some(activity), ..}
                        if id == &session_id && activity.is_processing
                    )),
                    "reattach must identify the same busy session"
                );
                if attempt == 1 {
                    if matches!(end, RemoteTurnEnd::Cancel) {
                        send_native(&mut writer, serde_json::json!({"type":"cancel", "id":4}))
                            .await?;
                        // Cancellation suppresses the original turn's success publication.
                        let events =
                            native_until(&mut reader, |e| matches!(e, ServerEvent::Interrupted))
                                .await
                                .context("waiting for reattached turn cancellation")?;
                        anyhow::ensure!(
                            !events
                                .iter()
                                .any(|e| matches!(e, ServerEvent::Done { id: 2 })),
                            "cancelled turn must not report successful completion"
                        );
                        // `Interrupted` only signals cancellation was requested;
                        // the original task may still be unwinding. Wait until
                        // the session reports no active turn before trusting the
                        // saved transcript, or a stuck cancel would pass.
                        timeout(Duration::from_secs(10), async {
                            loop {
                                send_native(
                                    &mut writer,
                                    serde_json::json!({"type":"get_history", "id":40}),
                                )
                                .await?;
                                let events = native_until(&mut reader, |e| {
                                    matches!(e,
                                        ServerEvent::History {id:40, session_id: id, ..}
                                        if id == &session_id
                                    )
                                })
                                .await?;
                                let idle = events.iter().any(|e| {
                                    matches!(e,
                                        ServerEvent::History {id:40, session_id: id, activity, ..}
                                        if id == &session_id
                                            && activity.as_ref().is_none_or(|a| !a.is_processing)
                                    )
                                });
                                if idle {
                                    break Ok::<_, anyhow::Error>(());
                                }
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                        })
                        .await??;
                    } else {
                        provider.finish.notify_one();
                        let events =
                            native_until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 2 }))
                                .await?;
                        anyhow::ensure!(
                            events.iter().any(|e| matches!(e,
                                ServerEvent::TextDelta {text} if text == "after reconnect"
                            )),
                            "new attachment must receive the continuing stream"
                        );
                        let end_pos = events
                            .iter()
                            .position(|e| matches!(e, ServerEvent::MessageEnd { .. }));
                        anyhow::ensure!(
                            end_pos.is_some_and(|i| i < events.len() - 1),
                            "MessageEnd must precede Done"
                        );
                    }
                    // A successor still owns the session after the detached
                    // supervisor completes. Its cleanup must not close it.
                    send_native(
                        &mut writer,
                        serde_json::json!({"type":"get_history", "id":5}),
                    )
                    .await?;
                    native_until(&mut reader, |e| {
                        matches!(e,
                            ServerEvent::History {id:5, session_id: id, ..} if id == &session_id
                        )
                    })
                    .await?;
                    anyhow::ensure!(
                        !matches!(
                            Session::load(&session_id)?.status,
                            SessionStatus::Closed | SessionStatus::Crashed { .. }
                        ),
                        "old supervisor must not close its live successor"
                    );
                }
                drop((reader, writer));
            }
        } else {
            provider.finish.notify_one();
        }

        // continue_on_disconnect sessions are retained (never Closed) after the
        // turn settles. Wait for the turn to persist, then confirm retention.
        timeout(Duration::from_secs(10), async {
            loop {
                let session = Session::load(&session_id)?;
                assert_eq!(session.status, SessionStatus::Active);
                let transcript = serde_json::to_string(&session)?;
                if matches!(end, RemoteTurnEnd::Cancel) || transcript.contains("after reconnect") {
                    if matches!(end, RemoteTurnEnd::Cancel) {
                        anyhow::ensure!(
                            !transcript.contains("after reconnect"),
                            "cancel must stop provider stream"
                        );
                    } else {
                        anyhow::ensure!(
                            transcript.contains("after reconnect"),
                            "completed work must persist"
                        );
                    }
                    break Ok::<_, anyhow::Error>(());
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await??;
        assert_retained_and_reconnect(&socket, &session_id).await?;
        if matches!(end, RemoteTurnEnd::Detached) {
            let connection = server::connect_socket(&socket).await?;
            let (reader, mut writer) = connection.into_split();
            let mut reader = BufReader::new(reader);
            send_native(
                &mut writer,
                serde_json::json!({
                    "type":"subscribe", "id":6, "working_dir":std::env::current_dir()?,
                    "target_session_id":session_id, "continue_on_disconnect":true,
                }),
            )
            .await?;
            let events =
                native_until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 6 })).await?;
            anyhow::ensure!(
                events.iter().any(|e| match e {
                    ServerEvent::History {
                        session_id: id,
                        messages,
                        ..
                    } if id == &session_id => serde_json::to_string(messages)
                        .is_ok_and(|text| text.contains("after reconnect")),
                    _ => false,
                }),
                "late reconnect must restore the completed detached transcript"
            );
            drop((reader, writer));
        }
        anyhow::ensure!(
            provider.calls.load(std::sync::atomic::Ordering::SeqCst) == 1,
            "reconnection must never replay a prompt"
        );
        Ok(())
    }
    .await;
    abort_server_and_cleanup(&handle, &socket, &debug_socket);
    result
}

#[tokio::test]
async fn remote_disconnect_reattaches_twice_and_finishes_original_turn() -> Result<()> {
    remote_disconnect_turn(RemoteTurnEnd::Reattach).await
}

#[tokio::test]
async fn remote_disconnect_finishes_without_reattach_and_retains_session() -> Result<()> {
    remote_disconnect_turn(RemoteTurnEnd::Detached).await
}

#[tokio::test]
async fn remote_disconnect_reattaches_and_cancels_original_turn() -> Result<()> {
    remote_disconnect_turn(RemoteTurnEnd::Cancel).await
}
