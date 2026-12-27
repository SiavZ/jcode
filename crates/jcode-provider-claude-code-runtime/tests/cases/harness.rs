// Purpose: Stage the CLI fixture and collect prompts, streamed events and correlated wake notifications.
// Invariants: Use per-test directories and copy both Python files when staging the Windows launcher.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/windows_launcher.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_claude.py
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_claude_startup.py
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/account_refresh.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/agent_hook.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/catalog.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/file_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/follow_up.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/profile_sources.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/replay.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/rewind.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/unfinished.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/usage_lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
// └── crates/jcode-provider-claude-code-runtime/tests/history_continuity/mod.rs
use super::*;

pub(super) struct Fake {
    _dir: tempfile::TempDir,
    pub(super) root: PathBuf,
    pub(super) log: PathBuf,
    wrapper: PathBuf,
}

impl Fake {
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let log = root.join("argv.log");
        // A tiny wrapper so each test has its own state dir and argv log.
        let wrapper = root
            .join("claude")
            .with_extension(std::env::consts::EXE_EXTENSION);
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py");
        #[cfg(windows)]
        {
            // A batch wrapper cannot forward the CLI's quoted JSON arguments intact.
            static LAUNCHER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
            let bytes = LAUNCHER.get_or_init(|| {
                let status = jcode_env::command("rustc")
                    .arg(script.with_file_name("cases").join("windows_launcher.rs"))
                    .arg("-o")
                    .arg(&wrapper)
                    .status()
                    .expect("compile fake Claude launcher");
                assert!(status.success());
                std::fs::read(&wrapper).unwrap()
            });
            if !wrapper.exists() {
                std::fs::write(&wrapper, bytes).unwrap();
            }
            for name in [
                "fake_claude.py",
                "fake_claude_startup.py",
                "fake_claude_steer.py",
            ] {
                std::fs::copy(script.with_file_name(name), root.join(name)).unwrap();
            }
        }
        #[cfg(not(windows))]
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nFAKE_CLAUDE_STATE='{}' FAKE_CLAUDE_LOG='{}' exec python3 '{}' \"$@\"\n",
                root.display(),
                log.display(),
                script.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self {
            _dir: dir,
            root,
            log,
            wrapper,
        }
    }

    pub(super) fn settings(&self) -> ClaudeCodeSettings {
        ClaudeCodeSettings {
            binary: self.wrapper.display().to_string(),
            ..ClaudeCodeSettings::default()
        }
    }

    pub(super) fn provider(&self) -> ClaudeCodeProvider {
        ClaudeCodeProvider::with_settings(self.settings())
    }

    pub(super) fn launches(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub(super) fn catalog(&self, model: &str) {
        std::fs::write(
            self.root.join("initialize.json"),
            json!({"subtype": "success", "response": {
                "models": [{"value": "future", "resolvedModel": model}]
            }})
            .to_string(),
        )
        .unwrap();
    }

    pub(super) fn inputs(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join("argv.log.stdin"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

pub(super) fn tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition::new("bash", "Run a shell command", json!({"type": "object"})),
        ToolDefinition::new(
            "echo",
            "Echo text back",
            json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        ),
    ]
}

pub(super) const SYSTEM: &str = "You are jcode.";

/// Answers a jcode tool call the way the agent loop would.
pub(super) type ToolAnswer<'a> = &'a dyn Fn(&str, &Value) -> NativeToolResult;

/// Run one turn and collect every event. Answers NativeToolCalls the way the
/// jcode agent loop does when `answer` is set.
pub(super) async fn run_turn(
    provider: &ClaudeCodeProvider,
    messages: &[Message],
    answer: Option<ToolAnswer<'_>>,
) -> Vec<StreamEvent> {
    run_turn_with_system(provider, SYSTEM, messages, answer).await
}

pub(super) async fn run_turn_with_system(
    provider: &ClaudeCodeProvider,
    system: &str,
    messages: &[Message],
    answer: Option<ToolAnswer<'_>>,
) -> Vec<StreamEvent> {
    let mut stream = provider
        .complete(messages, &tools(), system, None)
        .await
        .unwrap();
    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while let Ok(Some(item)) = tokio::time::timeout_at(deadline, stream.next()).await {
        let event = item.unwrap();
        if let (
            Some(answer),
            StreamEvent::NativeToolCall {
                request_id,
                tool_name,
                input,
            },
        ) = (answer, &event)
        {
            let mut result = answer(tool_name, input);
            result.request_id = request_id.clone();
            provider
                .native_result_sender()
                .unwrap()
                .send(result)
                .await
                .unwrap();
        }
        let done = matches!(event, StreamEvent::MessageEnd { .. });
        events.push(event);
        if done {
            break;
        }
    }
    events
}

pub(super) fn text(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

pub(super) fn ended(events: &[StreamEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, StreamEvent::MessageEnd { .. }))
}

pub(super) fn errors(events: &[StreamEvent]) -> Vec<(String, Option<u64>)> {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Error {
                message,
                retry_after_secs,
            } => Some((message.clone(), *retry_after_secs)),
            _ => None,
        })
        .collect()
}

/// Run `prompt` on a provider bound to `session` and return the wake its
/// self-started turn publishes.
pub(super) async fn wake_after(
    provider: &ClaudeCodeProvider,
    session: &str,
    prompt: &str,
) -> String {
    wake_and_turn(provider, session, &[Message::user(prompt)])
        .await
        .0
}

/// `wake_after` for a whole request, with the events of its own turn.
pub(super) async fn wake_and_turn(
    provider: &ClaudeCodeProvider,
    session: &str,
    messages: &[Message],
) -> (String, Vec<StreamEvent>) {
    provider.bind_session(session);
    let mut bus = jcode_base::bus::Bus::global().subscribe();
    let shown = run_turn(provider, messages, None).await;
    (next_wake(&mut bus, session).await, shown)
}

/// The next wake a self-started turn publishes for `session`.
pub(super) async fn next_wake(
    bus: &mut tokio::sync::broadcast::Receiver<jcode_base::bus::BusEvent>,
    session: &str,
) -> String {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("self-started turn wakes the session")
            .unwrap();
        if let jcode_base::bus::BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == session
        {
            return event.message;
        }
    }
}

/// Permission mode of the latest `claude` launch.
pub(super) fn launched_permission_mode(fake: &Fake) -> String {
    let launches = fake.launches();
    let launch = launches.last().unwrap();
    let argv: Vec<&str> = launch["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let at = argv.iter().position(|a| *a == "--permission-mode").unwrap();
    argv[at + 1].to_string()
}

pub(super) async fn native_permission_behavior(mode: &str, tool_name: &str) -> String {
    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        permission_mode: mode.into(),
        ..fake.settings()
    });
    let events = run_turn(
        &provider,
        &[Message::user(&format!("perm {tool_name}"))],
        None,
    )
    .await;
    provider.shutdown().await;
    text(&events)
}
