// Purpose: Capture synthetic chat requests to check tool continuation and history after directory changes.
// Invariants: Serialize process state changes, use a loopback proxy and verify the full conversational history after drift.
// Outbound module/file tree:
// crates/jcode-provider-grok-build-runtime/src/tests/chat_proxy.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-grok-build-runtime/src/lib.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

/// Serializes tests that rewrite process-wide state (env overlay, cwd).
static PROCESS_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct ChatProxyCapture {
    requests: Vec<String>,
    items: Vec<String>,
}

fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "jcode-grok-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run one real `GrokBuildProvider::complete` turn against a local fake of
/// the Grok CLI chat proxy and return every POSTed request plus the turn's
/// stream items. `before_turn` runs with the env overlay in place.
fn run_turn_against_fake_chat_proxy(
    messages: &[Message],
    resume_session_id: Option<&str>,
    before_turn: impl FnOnce(),
) -> ChatProxyCapture {
    use jcode_base::env::EnvVarGuard;
    use std::io::{Read, Write};

    let _lock = PROCESS_STATE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let grok_home = unique_temp_dir("home");
    std::fs::write(
        grok_home.join("auth.json"),
        format!(
            r#"{{"https://auth.x.ai::{}": {{"key":"oidc-access","auth_mode":"oidc","expires_at":"2999-01-01T00:00:00Z"}}}}"#,
            jcode_base::auth::grok_build::OAUTH_CLIENT_ID
        ),
    )
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            stream
                .set_read_timeout(Some(std::time::Duration::from_millis(500)))
                .unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 65536];
            // Read headers plus the full Content-Length body.
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
                let text = String::from_utf8_lossy(&raw);
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|value| value.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
            }
            let request = String::from_utf8_lossy(&raw).to_string();
            let (content_type, body) = if request.starts_with("GET ") {
                (
                    "application/json",
                    r#"{"data":[{"model":"grok-4.6","context_window":500000}]}"#.to_string(),
                )
            } else {
                let _ = tx.send(request);
                (
                    "text/event-stream",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
                        .to_string(),
                )
            };
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let _home = EnvVarGuard::set("GROK_HOME", &grok_home);
    let _deploy = EnvVarGuard::remove("GROK_DEPLOYMENT_KEY");
    let _base = EnvVarGuard::set(
        jcode_base::auth::grok_build::CLI_CHAT_PROXY_BASE_URL_ENV,
        format!("http://{address}/v1"),
    );
    before_turn();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let items = runtime.block_on(async {
        let provider = GrokBuildProvider::with_model("grok-4.6");
        let stream = provider
            .complete(messages, &[], "JCODE SYSTEM PROMPT", resume_session_id)
            .await
            .expect("Grok Build turn must start");
        stream
            .map(|item| match item {
                Ok(event) => format!("{event:?}"),
                Err(error) => format!("ERROR: {error:#}"),
            })
            .collect::<Vec<_>>()
            .await
    });
    let requests = rx.try_iter().collect();
    let _ = std::fs::remove_dir_all(&grok_home);
    ChatProxyCapture { requests, items }
}

fn request_body(request: &str) -> serde_json::Value {
    serde_json::from_str(request.split_once("\r\n\r\n").expect("body").1).expect("json body")
}

fn tool_round_trip_history() -> Vec<Message> {
    let task = "Print degrees from local BE /api/v2/basic";
    vec![
        Message::user(task),
        Message {
            role: jcode_message_types::Role::Assistant,
            content: vec![jcode_message_types::ContentBlock::ToolUse {
                id: "call_degrees".into(),
                name: "bash".into(),
                input: serde_json::json!({"command": "curl localhost:1424/api/v2/basic"}),
                thought_signature: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        },
        Message::tool_result("call_degrees", "{\"degrees\": 21.5}", false),
    ]
}

/// Regression for #1300. The removed ACP bridge turned the latest
/// user-role message (a `tool_result`) plus the system dump into a fresh
/// Grok `<user_query>`, so every tool completion restarted the last task.
/// The chat proxy turn must hand the tool output back as a `tool` message
/// answering the assistant's call, with the task stated exactly once and
/// the system prompt only in the system slot.
#[test]
fn tool_completion_continues_the_turn_instead_of_restating_the_task() {
    let capture = run_turn_against_fake_chat_proxy(&tool_round_trip_history(), None, || {});
    assert_eq!(capture.requests.len(), 1, "{:?}", capture.requests);
    let body = request_body(&capture.requests[0]);
    let messages = body["messages"].as_array().expect("messages");
    let roles: Vec<_> = messages
        .iter()
        .map(|message| message["role"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool"], "{body:#}");
    assert_eq!(
        messages[2]["tool_calls"][0]["id"], "call_degrees",
        "{body:#}"
    );
    assert_eq!(messages[3]["tool_call_id"], "call_degrees", "{body:#}");
    assert!(
        messages[3]["content"]
            .to_string()
            .contains("degrees\\\": 21.5"),
        "{body:#}"
    );
    let wire = body.to_string();
    assert_eq!(
        wire.matches("Print degrees from local BE").count(),
        1,
        "the task must not be re-sent as a new prompt: {body:#}"
    );
    assert_eq!(wire.matches("JCODE SYSTEM PROMPT").count(), 1, "{body:#}");
    assert!(
        messages[0]["content"]
            .to_string()
            .contains("JCODE SYSTEM PROMPT")
    );
    assert!(
        capture.items.iter().all(|item| !item.starts_with("ERROR")),
        "{:?}",
        capture.items
    );
}

/// Regression for #1298. The removed ACP bridge resumed Grok sessions
/// with `session/resume` keyed by the daemon's current directory, so a cwd
/// change made Grok look in the wrong `~/.grok/sessions/<cwd>` folder and
/// fail with FS_NOT_FOUND. Turns are now stateless: a stale resume id from
/// another workspace, a new cwd and an empty Grok session store must still
/// produce a normal turn that carries the full history.
#[test]
fn turn_after_cwd_drift_ignores_stale_grok_session_and_sends_full_history() {
    let original_cwd = std::env::current_dir().unwrap();
    let drifted_cwd = unique_temp_dir("drifted-cwd");
    let mut history = tool_round_trip_history();
    history.push(Message::assistant_text("It is 21.5 degrees."));
    history.push(Message::user("and in fahrenheit?"));
    let capture = run_turn_against_fake_chat_proxy(
        &history,
        Some("grok-session-from-/mnt/c/Users/HASAKI"),
        || std::env::set_current_dir(&drifted_cwd).unwrap(),
    );
    std::env::set_current_dir(&original_cwd).unwrap();
    let _ = std::fs::remove_dir_all(&drifted_cwd);

    assert!(
        capture.items.iter().all(|item| !item.starts_with("ERROR")
            && !item.contains("FS_NOT_FOUND")
            && !item.contains("session/resume")),
        "{:?}",
        capture.items
    );
    assert!(
        capture.items.iter().any(|item| item.contains("ok")),
        "{:?}",
        capture.items
    );
    assert_eq!(capture.requests.len(), 1, "{:?}", capture.requests);
    let request = &capture.requests[0];
    assert!(
        request.starts_with("POST /v1/chat/completions "),
        "{request}"
    );
    assert!(!request.contains("session/resume"), "{request}");
    let body = request_body(request);
    let roles: Vec<_> = body["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|message| message["role"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        roles,
        ["system", "user", "assistant", "tool", "assistant", "user"],
        "{body:#}"
    );
    let wire = body.to_string();
    assert!(wire.contains("Print degrees from local BE"), "{body:#}");
    assert!(wire.contains("and in fahrenheit?"), "{body:#}");
}
