//! Purpose: Show a turn the daemon starts between prompts (a woken background task) in T3 Code.
//! Invariants: A held turn replays once, ahead of the wire, in the prompt that takes it.
//! Outbound module/file tree:
//! src/cli/acp/wake_relay.rs
//! ├── src/cli/acp.rs
//! ├── external: futures [runtime]
//! └── external: tokio [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/wake_relay.rs
//! ├── src/cli/acp/daemon_events.rs
//! └── src/cli/acp/prompt_execution.rs
//!
//! A client that opted in to `_jcode/background_tasks` (T3's jcode flavor)
//! has post-settle continuation: T3 buffers `session/update`s that arrive
//! after its prompt settled and opens a continuation run that shows them. Such
//! a turn streams as it runs. T3 drops reply text while a background task it
//! tracks still runs, so the relay below still covers that case.
//!
//! Other T3 clients show ACP output only inside an open `session/prompt`. When
//! the daemon starts a turn on its own, the idle reader holds its events and
//! posts a message carrying a marker to the T3 thread (`t3_thread_send`). T3
//! sends that message back as a prompt; the prompt replays the held events and
//! reads the live turn to its end instead of sending a new message. A held
//! tool approval waits `permission::ADOPT_WAIT` for that prompt, then is
//! rejected: a T3 thread wants its gated calls asked, never run unasked.
//!
//! An opted-in client's approval that T3 cannot show (an older T3 without
//! `wakeOnDetachedRequest` for jcode, no run open) starts the same hold mid-turn.
use super::*;
use std::process::Stdio;
use tokio::process::Command;

/// Posts a message to this process's T3 Code thread.
pub(super) type WakePoster =
    Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, Result<()>> + Send + Sync>;

pub(super) const MARKER: &str = "[jcode-wake:";
/// The fixed prose `post_wake` puts in front of the marker. A prompt that only
/// quotes a marker (a user asking what one was) must still run, so the stale
/// branch of `claim_wake` matches the whole announcement, never the marker alone.
pub(super) const ANNOUNCEMENT: &str = "jcode resumed on its own (a background task finished or a message arrived) and continues here.";
const POST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// A daemon turn held until the prompt carrying `marker` arrives.
pub(super) struct PendingWake {
    marker: String,
    pub(super) events: Vec<ServerEvent>,
    /// Request id of the turn's end once seen; the daemon ends its own turns with 0.
    end: Option<u64>,
}

impl AcpRuntime {
    /// Idle reader, under its read lock: hold the events of a turn that starts
    /// with no prompt open, once its marker reached T3. Returns the event to
    /// forward now. If the post fails the turn streams as before: T3 keeps it
    /// in the thread history only.
    pub(super) async fn hold_for_wake(
        &self,
        session: &Arc<DaemonSession>,
        event: ServerEvent,
    ) -> Option<ServerEvent> {
        // The turn waits for this answer before it starts Claude Code.
        if matches!(event, ServerEvent::FullAccessCheck { .. }) {
            return Some(event);
        }
        if let Some(wake) = session
            .wake
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            if wake.end.is_none()
                && let ServerEvent::Done { id } | ServerEvent::Error { id: id @ 0, .. } = &event
            {
                wake.end = Some(*id);
            }
            if let ServerEvent::ToolApproval { request_id, .. } = &event {
                if session.in_peer_turn() {
                    // Another client's turn: `answer_tool_approval` defers it.
                    return Some(event);
                }
                self.expire_held_approval(Arc::clone(session), request_id.clone());
            }
            wake.events.push(event);
            return None;
        }
        let (ServerEvent::TurnStarted { identity }, Some(post)) = (&event, &self.wake_poster)
        else {
            return Some(event);
        };
        if session.open_turn().as_ref() == Some(identity)
            || self.ext_enabled(jcode_ext::BACKGROUND_TASKS) && !session.ext.reports_running_task()
        {
            // T3 already shows this turn (it resumed), or its post-settle
            // continuation will; see the module docs.
            return Some(event);
        }
        let Some(marker) = post_wake(post).await else {
            return Some(event);
        };
        *session.wake.lock().unwrap_or_else(|e| e.into_inner()) = Some(PendingWake {
            marker,
            events: Vec::new(),
            end: None,
        });
        None
    }

    /// Hold `approval` (a `ToolApproval` T3 could not show) and the rest of
    /// its turn for a wake prompt. False when no wake could be posted.
    pub(super) async fn hold_approval_for_wake(
        &self,
        session: &Arc<DaemonSession>,
        approval: ServerEvent,
    ) -> bool {
        let ServerEvent::ToolApproval { request_id, .. } = &approval else {
            return false;
        };
        let request_id = request_id.clone();
        // Another approval of this turn may have posted the wake already.
        let pending = session
            .wake
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let posted = if pending {
            None
        } else {
            let Some(post) = &self.wake_poster else {
                return false;
            };
            let Some(marker) = post_wake(post).await else {
                return false;
            };
            Some(marker)
        };
        {
            let mut slot = session.wake.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(wake) = slot.as_mut() {
                // After a raced post, the other wake's prompt asks this one; ours finds nothing.
                wake.events.push(approval);
            } else if let Some(marker) = posted {
                *slot = Some(PendingWake {
                    marker,
                    events: vec![approval],
                    end: None,
                });
            } else {
                // A prompt took the pending wake meanwhile.
                return false;
            }
        }
        self.expire_held_approval(Arc::clone(session), request_id);
        true
    }

    /// A wake prompt that has not come in `ADOPT_WAIT` rejects the approval,
    /// so the daemon turn does not wait forever and nothing runs unasked.
    fn expire_held_approval(&self, session: Arc<DaemonSession>, request_id: String) {
        let runtime = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(permission::ADOPT_WAIT).await;
            let expired = session
                .wake
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
                .is_some_and(|wake| {
                    let held = wake.events.len();
                    wake.events.retain(|event| {
                        !matches!(event, ServerEvent::ToolApproval { request_id: id, .. } if *id == request_id)
                    });
                    wake.events.len() < held
                });
            if !expired {
                return;
            }
            crate::logging::warn(&format!(
                "ACP: no T3 prompt took the wake holding approval {request_id}; rejecting"
            ));
            let answer = Request::ToolApprovalResponse {
                id: session.next_id(),
                request_id,
                allow: false,
                defer: false,
            };
            runtime.answer_daemon(&session, answer).await;
        });
    }

    /// Reports of a turn held for a wake prompt wait with its output: T3 starts
    /// no queued prompt while a reported turn holds a run open. A turn reported
    /// before it was held (for an approval) still ends without that prompt
    /// after `ADOPT_WAIT`; the end of an unreported one writes nothing.
    pub(super) fn hold_turn_signal(
        &self,
        session: &Arc<DaemonSession>,
        signal: &ServerEvent,
    ) -> bool {
        match session
            .wake
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            Some(wake) => wake.events.push(signal.clone()),
            None => return false,
        }
        if !turn_signal::is_end_signal(signal) {
            return true;
        }
        let (runtime, session) = (self.clone(), Arc::clone(session));
        tokio::spawn(async move {
            tokio::time::sleep(permission::ADOPT_WAIT).await;
            let ends = session
                .wake
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
                .map_or_else(Vec::new, |wake| {
                    wake.events
                        .extract_if(.., |event| turn_signal::is_end_signal(event))
                        .collect()
                });
            for end in ends {
                if let Err(error) = runtime.write_turn_signal(&session, &end).await {
                    crate::logging::warn(&format!("ACP turn state not written: {error:#}"));
                }
            }
        });
        true
    }

    /// A prompt starts: queue the held turn ahead of the wire. Returns the turn
    /// a wake prompt adopts (it sends no message); `None` for any other prompt,
    /// which shows the held turn before its own, like a turn it queues behind.
    pub(super) async fn claim_wake(&self, session: &DaemonSession, text: &str) -> Option<u64> {
        // Wait out an idle read: the reader holds every event it read before letting go.
        session.reader_handoff.notify_waiters();
        drop(session.idle_reader.lock().await);
        let mut slot = session.wake.lock().unwrap_or_else(|e| e.into_inner());
        // T3 may wrap the message in its own instruction blocks: match within the text.
        if slot
            .as_ref()
            .is_some_and(|wake| text.contains(&wake.marker))
        {
            let wake = slot.take()?;
            session.deferred_extend(wake.events);
            return Some(wake.end.unwrap_or(0));
        }
        if is_wake_announcement(text) {
            // A wake already shown by an earlier prompt or lost with a daemon
            // restart: end at once, sending nothing. Logged because a turn that
            // ends with no output at all is otherwise impossible to diagnose.
            crate::logging::info(
                "ACP: a wake announcement arrived with no turn held for it (already shown, or lost in a restart); ending that prompt with no output",
            );
            session.deferred_extend(vec![ServerEvent::Done { id: 0 }]);
            return Some(0);
        }
        if let Some(wake) = slot.take() {
            session.deferred_extend(wake.events);
        }
        None
    }
}

/// The user's own message inside T3's wrapper, else the whole prompt. T3 wraps
/// the first prompt of a session and any whose instruction state changed, in
/// blocks on both sides of the message (`t3AcpPromptWithInstructions`).
fn user_request(text: &str) -> &str {
    text.split_once("<user_request>")
        .and_then(|(_, rest)| rest.rsplit_once("</user_request>"))
        .map_or(text, |(request, _)| request)
}

/// Whether this prompt is an announcement `post_wake` generated and T3 sent
/// back, rather than one that quotes a marker: asking what a marker was must
/// still run the turn. So the whole announcement has to be the message's own
/// last line, with its marker as the last token.
/// shortcut: a prompt that is nothing but a pasted announcement still ends
/// silently; keep the markers this process issued if that ever bites.
fn is_wake_announcement(text: &str) -> bool {
    let Some((before, marker)) = user_request(text).trim_end().rsplit_once(ANNOUNCEMENT) else {
        return false;
    };
    (before.is_empty() || before.ends_with('\n')) && {
        let marker = marker.trim_start();
        marker.starts_with(MARKER) && marker.ends_with(']') && !marker.contains(char::is_whitespace)
    }
}

/// Post a wake message to T3; its marker, or `None` when the post failed.
async fn post_wake(post: &WakePoster) -> Option<String> {
    let marker = format!("{MARKER}{}]", crate::id::new_id("wake"));
    let message = format!("{ANNOUNCEMENT} {marker}");
    match tokio::time::timeout(POST_TIMEOUT, post(message)).await {
        Ok(Ok(())) => Some(marker),
        Ok(Err(error)) => {
            crate::logging::warn(&format!("ACP: could not post a wake to T3: {error:#}"));
            None
        }
        Err(_) => {
            crate::logging::warn("ACP: posting a wake to T3 timed out");
            None
        }
    }
}

/// How to reach the T3 thread this process serves; `None` outside T3 Code.
/// shortcut: assumes one T3 thread per ACP process (T3 starts one per thread); key by session if that changes.
pub(super) fn t3_poster() -> Option<WakePoster> {
    let thread = match jcode_env::var("T3CODE_THREAD_ID") {
        Ok(id) if !id.is_empty() => id,
        Ok(_) | Err(std::env::VarError::NotPresent) => return None,
        Err(error) => {
            crate::logging::warn(&format!(
                "ACP: no wake relay to T3: T3CODE_THREAD_ID is unusable: {error}"
            ));
            return None;
        }
    };
    let reachable = jcode_env::var_os(if cfg!(windows) {
        "T3_ACP_MCP_CALL"
    } else {
        "T3_ACP_MCP_NODE"
    })
    .is_some()
        || jcode_env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                ["t3", "t3.exe", "t3.cmd"]
                    .iter()
                    .any(|t3| dir.join(t3).is_file())
            })
        });
    reachable.then(|| -> WakePoster {
        Arc::new(move |message| Box::pin(post_to_t3(thread.clone(), message)))
    })
}

/// `t3_thread_send` through T3's MCP call command, else the `t3` CLI: the MCP
/// token dies when T3 releases the session or restarts, the CLI does not.
async fn post_to_t3(thread: String, message: String) -> Result<()> {
    let args = json!({"threadId": thread, "message": message, "mode": "queue"}).to_string();
    let via_mcp = match mcp_call("t3_thread_send", &args) {
        Some((command, stdin)) => run(command, stdin).await,
        None => Err(anyhow::anyhow!("T3 set no MCP call command")),
    };
    let Err(error) = via_mcp else {
        return Ok(());
    };
    crate::logging::warn(&format!(
        "ACP: T3 MCP thread send failed, trying the t3 CLI: {error:#}"
    ));
    let mut cli = jcode_env::tokio_command("t3");
    cli.args(["thread", "send", &thread, &message]);
    run(cli, None).await.map(|_| ()).context("t3 thread send")
}

/// With no modelSelection this only reads the calling thread. Never infer
/// access from the prompt, client name, or a previous turn. T3 can refuse the
/// MCP call while the thread has no run open; the `t3` CLI still answers then.
pub(super) async fn t3_full_access() -> bool {
    let Ok(thread) = jcode_env::var("T3CODE_THREAD_ID") else {
        return false;
    };
    let mut cli = jcode_env::tokio_command("t3");
    cli.args(["thread", "show", &thread, "--messages", "1", "--json"]);
    let timeout = std::time::Duration::from_secs(3);
    for (command, stdin) in mcp_call("t3_thread_configure", "{}")
        .into_iter()
        .chain([(cli, None)])
    {
        if let Ok(Ok(bytes)) = tokio::time::timeout(timeout, run(command, stdin)).await
            && let Ok(result) = serde_json::from_slice::<Value>(&bytes)
        {
            return grants_full_access(&thread, &result);
        }
    }
    crate::logging::warn("ACP: could not read T3 access mode, keeping client approvals");
    false
}

pub(super) fn grants_full_access(thread: &str, result: &Value) -> bool {
    // The MCP result, or `t3 thread show --json`.
    let config = result.get("structuredContent").unwrap_or(&result["thread"]);
    !thread.is_empty()
        && result.get("isError").is_none_or(|error| error == false)
        && config["threadId"] == thread
        && config["runtimeMode"] == "full-access"
        && config["interactionMode"] == "default"
}

fn mcp_call(tool: &str, args: &str) -> Option<(Command, Option<String>)> {
    if cfg!(windows) {
        // A wrapper that reads the tool arguments from stdin.
        let mut command = jcode_env::tokio_command(jcode_env::var_os("T3_ACP_MCP_CALL")?);
        command.args([tool, "-"]);
        return Some((command, Some(args.to_owned())));
    }
    let mut command = jcode_env::tokio_command(jcode_env::var_os("T3_ACP_MCP_NODE")?);
    command.env("ELECTRON_RUN_AS_NODE", "1");
    if let Some(entry) = jcode_env::var_os("T3_ACP_MCP_ENTRYPOINT").filter(|e| !e.is_empty()) {
        command.arg(entry);
    }
    command.args(["acp-mcp-call", tool, args]);
    Some((command, None))
}

pub(super) async fn run(mut command: Command, stdin: Option<String>) -> Result<Vec<u8>> {
    // Never inherit stdout: it carries this process's JSON-RPC stream.
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(input.as_bytes()).await?;
    }
    let output = child.wait_with_output().await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    // The `isError` result carries the reason in its content: keep it in the error.
    anyhow::ensure!(
        output.status.success()
            && !stdout
                .replace(char::is_whitespace, "")
                .contains("\"isError\":true"),
        "{}: stderr: {}; stdout: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim(),
        stdout.trim()
    );
    Ok(output.stdout)
}
