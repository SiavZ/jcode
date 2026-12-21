// Purpose: Negotiate a compatible hello and multiplex API requests with translated daemon events.
// Invariants: Connect before acknowledging hello, retain partial frames across select cancellation and never replay a runtime mutation.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/allocator.rs
// ├── crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-harness-api-server/src/timing.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/archive.rs
// ├── crates/jcode-harness-api-server/src/translate/events.rs
// ├── crates/jcode-harness-api-server/src/translate/requests.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use crate::{BridgeMode, allocator, framing::*, probes::*, timing, translate};
use anyhow::{Context, Result};
use jcode_harness_api::{API_VERSION_MAJOR, ApiEvent, ErrorCode, ServerFrame};
use jcode_transport::Stream;
use serde_json::Value;
use std::path::PathBuf;
use tokio::io::BufReader;

pub(super) async fn run_bridge_stream_inner<R, W>(
    read_half: R,
    mut write_half: W,
    legacy_socket: PathBuf,
    mode: BridgeMode,
) -> Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    let mut pending = timing::Pending::default();

    // 1. Handshake: first frame must be hello with a compatible version.
    read_frame(&mut reader, &mut line).await?;
    // A malformed first frame used to abort the task, closing the connection
    // with no reply at all: the client saw only an EOF and could not tell a
    // protocol mistake from a crashed bridge. Say what was wrong, then close.
    let hello: Value = match serde_json::from_str(line.trim()) {
        Ok(value) => value,
        Err(error) => {
            let frame = ServerFrame::event(ApiEvent::Error {
                code: ErrorCode::InvalidRequest,
                message: format!("first frame must be a JSON `hello`: {error}"),
            });
            write_json_line(&mut write_half, &frame).await?;
            return Ok(());
        }
    };
    let reply_to = hello["id"].as_u64().unwrap_or(0);
    let named_usage = hello["named_token_usage"].as_bool().unwrap_or(false);
    let client_name = hello_client_name(&hello);
    let compatible = hello["req"] == "hello"
        && hello["min_version"].as_u64().unwrap_or(0) <= u64::from(API_VERSION_MAJOR)
        && hello["max_version"].as_u64().unwrap_or(0) >= u64::from(API_VERSION_MAJOR);
    if !compatible {
        let frame = ServerFrame::reply(
            reply_to,
            ApiEvent::Error {
                code: ErrorCode::UnsupportedVersion,
                message: format!(
                    "bridge speaks API v{API_VERSION_MAJOR}; this client asked for v{}..=v{}",
                    hello["min_version"].as_u64().unwrap_or(0),
                    hello["max_version"].as_u64().unwrap_or(0),
                ),
            },
        );
        write_json_line(&mut write_half, &frame).await?;
        return Ok(());
    }
    let hello_at = std::time::Instant::now();
    // Do not claim a usable connection before the native daemon is reachable.
    let legacy = Stream::connect(&legacy_socket)
        .await
        .with_context(|| format!("connect legacy socket {}", legacy_socket.display()))?;
    let daemon_connected = hello_at.elapsed();
    let capabilities = daemon_capabilities(&legacy_socket).await;
    let daemon_caps = capabilities.as_deref().unwrap_or(&[]);
    timing::log(&format!(
        "hello client={client_name} first_frame={:.1}ms daemon_connect={:.1}ms daemon_caps={:.1}ms",
        timing::ms(pending.connection_age() - hello_at.elapsed()),
        timing::ms(daemon_connected),
        timing::ms(hello_at.elapsed() - daemon_connected),
    ));
    let user_connections_supported = daemon_caps.iter().any(|cap| cap == "session_connections");
    let live_attach_supported = daemon_caps.iter().any(|cap| cap == "live_attach");
    let runtime_commands_supported = daemon_caps.iter().any(|cap| cap == "runtime_commands");
    let rewind_checkpoints_supported = daemon_caps.iter().any(|cap| cap == "rewind_checkpoints");
    let session_tools_supported = daemon_caps.iter().any(|cap| cap == "session_tools");
    let soft_interrupt_ids_supported = daemon_caps.iter().any(|cap| cap == "soft_interrupt_ids");
    let hello_ok = ServerFrame::reply(
        reply_to,
        ApiEvent::HelloOk {
            version: API_VERSION_MAJOR,
            server: format!("jcode-harness-api-bridge/{}", env!("CARGO_PKG_VERSION")),
            capabilities: [
                "sessions",
                "streaming",
                "text_framing",
                "tool_output_delta",
                "turn_stop_reasons",
                "turn_outcome",
                "side_panel",
                "persisted_session_discovery",
                "runtime_info",
                "api_key_provisioning",
                "auth_changed_notification",
                "usage_invalidation",
                "named_token_usage",
                "session_archive",
                "session_retention",
                "session_files",
                "session_fork",
                "todo_state",
            ]
            .into_iter()
            .map(str::to_string)
            .chain(
                daemon_caps
                    .iter()
                    .filter(|cap| cap.as_str() == "mcp_ready")
                    .cloned(),
            )
            .chain(user_connections_supported.then(|| "session_connections".to_string()))
            .chain(runtime_commands_supported.then(|| "runtime_commands".to_string()))
            .chain(rewind_checkpoints_supported.then(|| "rewind_checkpoints".to_string()))
            .chain(session_tools_supported.then(|| "session_tools".to_string()))
            .chain(
                daemon_caps
                    .iter()
                    .filter(|cap| cap.as_str() == "session_tool_policy")
                    .cloned(),
            )
            .chain(
                ["soft_interrupt_ids", "background_tool_result"]
                    .into_iter()
                    .filter(|_| soft_interrupt_ids_supported)
                    .map(str::to_string),
            )
            .collect(),
        },
    );
    write_json_line(&mut write_half, &hello_ok).await?;

    // 2. Dial the legacy daemon for this client.
    let (legacy_read, mut legacy_write) = legacy.into_split();
    let mut legacy_reader = BufReader::new(legacy_read);

    let mut state =
        translate::BridgeState::with_crash_on_disconnect(client_name.starts_with("jcode-desktop-"));
    state.session_tools_supported = session_tools_supported;
    state.supports_tool_output_delta = hello["supports_tool_output_delta"]
        .as_bool()
        .unwrap_or(false);
    state.session_tool_policy_supported =
        daemon_caps.iter().any(|cap| cap == "session_tool_policy");
    state.supports_user_response = hello["supports_user_response"].as_bool().unwrap_or(false);
    state.client_name = daemon_client_name(&hello);
    state.runtime_commands_supported = runtime_commands_supported;
    state.soft_interrupt_ids_supported = soft_interrupt_ids_supported;
    state.require_live = mode == BridgeMode::LiveHandoff;

    // 3. Pump both directions in one select loop so translation state stays
    //    single-threaded.
    let mut api_frame = Vec::new();
    let mut legacy_frame = Vec::new();
    loop {
        tokio::select! {
            // A busy daemon can keep the legacy socket continuously readable.
            // Prefer client requests so locally answered operations such as
            // list_sessions cannot sit behind an unbounded event broadcast.
            biased;
            n = read_frame_bytes(&mut reader, &mut api_frame) => {
                let n = match n {
                    Ok(n) => n,
                    // An oversized frame is unrecoverable: the stream is now
                    // mid-frame with no way to resynchronise. Report and close.
                    Err(error) => {
                        let frame = ServerFrame::event(ApiEvent::Error {
                            code: ErrorCode::InvalidRequest,
                            message: error.to_string(),
                        });
                        write_json_line(&mut write_half, &frame).await?;
                        return Ok(());
                    }
                };
                if n == 0 {
                    if mode == BridgeMode::CleanupOnEof && let Some((session, cancel)) = state.eof_cleanup() {
                        if let Some(cancel) = cancel {
                            tokio::time::timeout(std::time::Duration::from_secs(2), write_json_line(&mut legacy_write, &cancel)).await.context("EOF cancellation timed out")??;
                        }
                        tokio::task::block_in_place(|| translate::BridgeState::archive_owned_session(&session)).map_err(anyhow::Error::msg)?;
                    }
                    return Ok(());
                }
                if api_frame.iter().all(u8::is_ascii_whitespace) {
                    api_frame.clear();
                    continue;
                }
                let parsed = serde_json::from_slice(&api_frame);
                api_frame.clear();
                release_large_frame(&mut api_frame);
                let received = std::time::Instant::now();
                let request: Value = match parsed {
                    Ok(value) => value,
                    Err(error) => {
                        // No `reply_to`: the id lived in the frame that failed
                        // to parse, so there is nothing to correlate against.
                        let frame = ServerFrame::event(ApiEvent::Error {
                            code: ErrorCode::InvalidRequest,
                            message: error.to_string(),
                        });
                        write_json_line(&mut write_half, &frame).await?;
                        continue;
                    }
                };
                // The initial bounded probe may have timed out while the daemon
                // was busy. A missing advertised capability is only a snapshot,
                // not a permanent rejection. Recheck on a disposable connection
                // before dispatch, without reattaching or replaying anything on
                // the live session stream.
                if request["req"] == "runtime_command" && !state.runtime_commands_supported {
                    match daemon_capabilities(&legacy_socket).await {
                        Some(capabilities) => {
                            state.runtime_commands_supported = capabilities.iter().any(|cap| cap == "runtime_commands");
                        }
                        None => {
                            write_json_line(&mut write_half, &ServerFrame::reply(
                                request["id"].as_u64().unwrap_or(0),
                                ApiEvent::Error {
                                    code: ErrorCode::Internal,
                                    message: "Could not verify runtime command support because the daemon capability probe failed. Retry the command once the runtime is responsive. The command was not executed.".into(),
                                },
                            )).await?;
                            continue;
                        }
                    }
                }
                // An already-running older TUI daemon ignores require_live.
                // Check its connected users, not a list assembled from disk.
                // A failed or unsupported probe must also fail closed.
                if state.require_live && !live_attach_supported && request["req"] == "attach_session" {
                    let target = request["session_id"].as_str().unwrap_or("");
                    if !daemon_user_connections(&legacy_socket).await.session_ids.contains(target) {
                        write_json_line(&mut write_half, &ServerFrame::reply(
                            request["id"].as_u64().unwrap_or(0),
                            ApiEvent::Error {
                                code: ErrorCode::UnknownSession,
                                message: format!("Could not confirm a live connection for session '{target}' on this daemon"),
                            },
                        )).await?;
                        continue;
                    }
                }
                if request["req"] == "list_sessions" {
                    let presence = if user_connections_supported {
                        daemon_user_connections(&legacy_socket).await
                    } else {
                        DaemonUserConnections::default()
                    };
                    state.user_connected_sessions = presence.session_ids;
                    state.user_connected_session_dirs = presence.session_dirs;
                }
                // Translation may inspect persisted session/archive files. Tell
                // Tokio before entering that synchronous region so it can keep
                // the accept loop and fresh-client handshakes scheduled.
                let translate_started = std::time::Instant::now();
                let outbound = tokio::task::block_in_place(|| {
                    state.api_request_to_legacy(&request)
                });
                if let Some(id) = request["id"].as_u64() {
                    pending.begin(
                        id,
                        request["req"].as_str().unwrap_or("?"),
                        received,
                        translate_started.elapsed(),
                    );
                }
                let heavy = allocator::request_is_heavy(&request);
                drop(request);
                for out in outbound {
                    match out {
                        translate::Outbound::Legacy(value) => {
                            write_json_line(&mut legacy_write, &value).await?;
                        }
                        translate::Outbound::Reply(frame) => {
                            write_frame_timed(&mut write_half, &frame, &mut pending, "bridge", named_usage).await?;
                        }
                    }
                }
                if heavy {
                    allocator::trim();
                }
            }
            n = read_frame_bytes(&mut legacy_reader, &mut legacy_frame) => {
                if n? == 0 {
                    let frame = ServerFrame::event(ApiEvent::Error {
                        code: ErrorCode::Internal,
                        message: "daemon connection closed".into(),
                    });
                    write_json_line(&mut write_half, &frame).await?;
                    return Ok(());
                }
                if legacy_frame.iter().all(u8::is_ascii_whitespace) {
                    legacy_frame.clear();
                    continue;
                }
                let parsed = serde_json::from_slice(&legacy_frame);
                let large = legacy_frame.capacity() > LARGE_FRAME_BYTES;
                legacy_frame.clear();
                let event: Value = match parsed {
                    Ok(value) => value,
                    Err(_) => {
                        release_large_frame(&mut legacy_frame);
                        continue;
                    }
                };
                // Only a few replies read persisted session files. Streaming
                // deltas are pure translation, and routing each one through
                // block_in_place handed the worker core to a fresh blocking
                // thread per event: a busy session grew the bridge to 69 idle
                // threads, each pinning its own allocator arena.
                let translate_started = std::time::Instant::now();
                let frames = if translate::legacy_event_may_block(&event) {
                    tokio::task::block_in_place(|| state.legacy_event_to_api(&event))
                } else {
                    state.legacy_event_to_api(&event)
                };
                let translated = translate_started.elapsed();
                if translated > timing::SLOW_TRANSLATE {
                    timing::log(&format!(
                        "slow_event {} translate={:.1}ms",
                        event["type"].as_str().unwrap_or("?"),
                        timing::ms(translated),
                    ));
                }
                drop(event);
                for frame in frames {
                    write_frame_timed(&mut write_half, &frame, &mut pending, "daemon", named_usage).await?;
                }
                if large {
                    release_large_frame(&mut legacy_frame);
                }
            }
        }
    }
}

fn hello_client_name(hello: &Value) -> &str {
    hello["client"].as_str().unwrap_or("")
}

// Use the existing daemon client_name extension mechanism. Older daemons
// simply ignore this segment and older clients remain opted out.
fn daemon_client_name(hello: &Value) -> Option<String> {
    const TOKEN: &str = "inline_html_v1";
    // The public API requires explicit consent, even for a client whose
    // version string happens to contain the private daemon marker.
    let mut parts: Vec<_> = hello_client_name(hello)
        .split('/')
        .filter(|part| *part != TOKEN)
        .collect();
    if hello["supports_inline_html"] == true {
        parts.push(TOKEN);
    }
    let name = parts.join("/");
    (!name.is_empty()).then_some(name)
}

#[test]
fn inline_html_hello_opt_in() {
    let mut hello = serde_json::json!({"client":"jcode-ios/2"});
    assert_eq!(daemon_client_name(&hello).as_deref(), Some("jcode-ios/2"));
    hello["client"] = "jcode-ios/2/inline_html_v1".into();
    assert_eq!(daemon_client_name(&hello).as_deref(), Some("jcode-ios/2"));
    hello["supports_inline_html"] = true.into();
    assert_eq!(
        daemon_client_name(&hello).as_deref(),
        Some("jcode-ios/2/inline_html_v1")
    );
}
