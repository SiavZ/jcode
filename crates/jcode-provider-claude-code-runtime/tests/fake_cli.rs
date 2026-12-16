//! End-to-end tests of the Claude Code runtime against a fake `claude`
//! (`tests/fake_claude.py`) that speaks the Agent SDK stream-json protocol.
// The env lock serialises tests that set process-wide variables across awaits.
#![allow(clippy::await_holding_lock)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use jcode_message_types::{Message, StreamEvent, ToolDefinition};
use jcode_provider_claude_code_runtime::ClaudeCodeProvider;
use jcode_provider_claude_code_runtime::prompt::JCODE_APPEND_SYSTEM_PROMPT;
use jcode_provider_claude_code_runtime::settings::{ClaudeCodeInstance, ClaudeCodeSettings};
use jcode_provider_core::{AccountPin, AccountProviderKind, NativeToolResult, Provider};
use serde_json::{Value, json};

#[path = "cases/profile_sources.rs"]
mod profile_sources;

#[path = "cases/account_refresh.rs"]
mod account_refresh;
#[path = "cases/file_routing.rs"]
mod file_routing;
mod history_continuity;
#[path = "cases/rewind.rs"]
mod rewind;
#[path = "cases/usage_lifecycle.rs"]
mod usage_lifecycle;

struct Fake {
    _dir: tempfile::TempDir,
    root: PathBuf,
    log: PathBuf,
    wrapper: PathBuf,
}

impl Fake {
    fn new() -> Self {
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
            std::fs::copy(script, root.join("fake_claude.py")).unwrap();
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

    fn settings(&self) -> ClaudeCodeSettings {
        ClaudeCodeSettings {
            binary: self.wrapper.display().to_string(),
            ..ClaudeCodeSettings::default()
        }
    }

    fn provider(&self) -> ClaudeCodeProvider {
        ClaudeCodeProvider::with_settings(self.settings())
    }

    fn launches(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn catalog(&self, model: &str) {
        std::fs::write(
            self.root.join("initialize.json"),
            json!({"subtype": "success", "response": {
                "models": [{"value": "future", "resolvedModel": model}]
            }})
            .to_string(),
        )
        .unwrap();
    }

    fn inputs(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.join("argv.log.stdin"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

#[tokio::test]
async fn model_catalog_prefetch_and_forced_refresh_preserve_live_turns_and_last_good_models() {
    use jcode_base::bus::{Bus, BusEvent};
    let fake = Fake::new();
    let provider = fake.provider();
    let fork = provider.fork();
    let first_model = "claude-future-catalog-2099-alpha";
    let second_model = "claude-future-catalog-2099-beta";
    assert!(
        !provider
            .available_models_display()
            .contains(&first_model.into())
    );
    fake.catalog(first_model);
    jcode_base::bus::reset_models_updated_publish_state_for_tests();
    let mut updates = Bus::global().subscribe();
    let (first, second) = tokio::join!(provider.prefetch_models(), fork.prefetch_models());
    first.unwrap();
    second.unwrap();
    assert_eq!(
        fake.launches().len(),
        1,
        "concurrent prefetch shares a probe"
    );
    assert_eq!(provider.available_models_for_switching(), vec![first_model]);
    assert_eq!(fork.available_models_display(), vec![first_model]);
    assert!(
        fake.inputs()
            .iter()
            .all(|row| row["message"]["type"] != "user")
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(updates.recv().await.unwrap(), BusEvent::ModelsUpdated) {
                break;
            }
        }
    })
    .await
    .expect("discovery must notify attached pickers");

    let first_turn = run_turn(&provider, &[Message::user("text")], None).await;
    assert_eq!(text(&first_turn), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 2);
    fake.catalog(second_model);
    provider.prefetch_models().await.unwrap();
    assert_eq!(fake.launches().len(), 2, "a fresh cache skips the probe");
    let summary = provider.refresh_model_catalog().await.unwrap();
    assert_eq!(summary.models_added_names, vec![second_model]);
    assert_eq!(summary.models_removed_names, vec![first_model]);
    assert_eq!(fork.available_models_display(), vec![second_model]);
    let second_turn = run_turn(
        &provider,
        &[
            Message::user("text"),
            Message::assistant_text(&text(&first_turn)),
            Message::user("text again"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&second_turn), "Hello from fake claude");
    assert_eq!(
        fake.launches().len(),
        3,
        "refresh must preserve the live conversation child"
    );
    assert_eq!(provider.available_models_display(), vec![second_model]);

    for response in [
        json!({"subtype": "error", "error": "authentication_failed"}),
        json!({"subtype": "success", "response": {"models": []}}),
        json!({"subtype": "success", "response": {"models": "malformed"}}),
    ] {
        std::fs::write(fake.root.join("initialize.json"), response.to_string()).unwrap();
        assert!(provider.refresh_model_catalog().await.is_err());
        assert_eq!(provider.available_models_display(), vec![second_model]);
        assert_eq!(fork.available_models_display(), vec![second_model]);
    }
    std::fs::write(fake.root.join("initialize.json"), "{").unwrap();
    assert!(provider.refresh_model_catalog().await.is_err());
    assert_eq!(provider.available_models_display(), vec![second_model]);
    assert_eq!(
        fake.inputs()
            .iter()
            .filter(|row| row["message"]["type"] == "user")
            .count(),
        2
    );
    provider.shutdown().await;
}

/// Each daemon session builds its own provider; a new one must start on the
/// catalog an earlier one discovered instead of the fallback list.
#[tokio::test]
async fn a_new_provider_starts_on_the_catalog_another_one_discovered() {
    let fake = Fake::new();
    let model = "claude-future-shared-2099";
    fake.catalog(model);
    fake.provider().prefetch_models().await.unwrap();
    assert_eq!(fake.launches().len(), 1);

    let next = fake.provider();
    assert_eq!(next.available_models_display(), vec![model]);
    next.prefetch_models().await.unwrap();
    assert_eq!(
        fake.launches().len(),
        1,
        "a fresh shared catalog skips the probe"
    );
    assert_eq!(
        next.probe_identity(&next.active_instance())
            .await
            .unwrap()
            .models,
        vec![model]
    );
    assert_eq!(fake.launches().len(), 1, "the identity probe is shared too");
}

#[tokio::test]
async fn model_catalog_is_scoped_to_instance_environment_even_with_the_same_home() {
    let fake = Fake::new();
    let mut instances = Vec::new();
    for id in ["work", "personal"] {
        let path = fake.root.join(format!("{id}.json"));
        std::fs::write(
            &path,
            json!({"subtype": "success", "response": {
                "models": [{"value": "future", "resolvedModel": format!("claude-future-{id}-2099")}]
            }})
            .to_string(),
        )
        .unwrap();
        instances.push(ClaudeCodeInstance {
            id: id.into(),
            env: [(
                "FAKE_CLAUDE_CATALOG_FILE".into(),
                path.display().to_string(),
            )]
            .into_iter()
            .collect(),
            ..Default::default()
        });
    }
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        instances,
        default_instance: "work".into(),
        ..fake.settings()
    });
    provider.prefetch_models().await.unwrap();
    let fork = provider.fork();
    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    assert!(
        !provider
            .available_models_display()
            .contains(&"claude-future-work-2099".into())
    );
    provider.prefetch_models().await.unwrap();
    assert_eq!(
        provider.available_models_display(),
        vec!["claude-future-personal-2099"]
    );
    assert_eq!(
        fork.available_models_display(),
        vec!["claude-future-work-2099"]
    );
    assert_eq!(fake.launches().len(), 2);

    // Routes come from each instance's own catalog, not the active one's.
    let routes_for = |method: &str| -> Vec<String> {
        provider
            .model_routes()
            .into_iter()
            .filter(|route| route.api_method == method)
            .map(|route| route.model)
            .collect()
    };
    assert_eq!(routes_for("claude-code"), vec!["claude-future-work-2099"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-future-personal-2099"]
    );
    let catalog = |id: &str, model: &str| {
        let body = json!({"subtype": "success", "response": {
            "models": [{"value": "next", "resolvedModel": model}]
        }});
        std::fs::write(fake.root.join(format!("{id}.json")), body.to_string()).unwrap();
    };
    // Forced refresh while pinned to `personal` still re-probes `work`.
    catalog("work", "claude-next-work-2100");
    catalog("personal", "claude-next-personal-2100");
    provider.refresh_model_catalog().await.unwrap();
    assert_eq!(routes_for("claude-code"), vec!["claude-next-work-2100"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-next-personal-2100"]
    );
    // Another instance failing keeps its last good routes.
    std::fs::write(fake.root.join("work.json"), "{").unwrap();
    catalog("personal", "claude-last-personal-2101");
    provider.refresh_model_catalog().await.unwrap();
    assert_eq!(routes_for("claude-code"), vec!["claude-next-work-2100"]);
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-last-personal-2101"]
    );
    // A signed-out active instance listed first still lets later ones refresh.
    catalog("personal", "claude-after-failure-2102");
    assert!(fork.refresh_model_catalog().await.is_err());
    assert_eq!(
        routes_for("claude-code:personal"),
        vec!["claude-after-failure-2102"]
    );
}

fn tools() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition::new("bash", "Run a shell command", json!({"type": "object"})),
        ToolDefinition::new(
            "echo",
            "Echo text back",
            json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        ),
    ]
}

const SYSTEM: &str = "You are jcode.";

/// Answers a jcode tool call the way the agent loop would.
type ToolAnswer<'a> = &'a dyn Fn(&str, &Value) -> NativeToolResult;

/// Run one turn and collect every event. Answers NativeToolCalls the way the
/// jcode agent loop does when `answer` is set.
async fn run_turn(
    provider: &ClaudeCodeProvider,
    messages: &[Message],
    answer: Option<ToolAnswer<'_>>,
) -> Vec<StreamEvent> {
    run_turn_with_system(provider, SYSTEM, messages, answer).await
}

async fn run_turn_with_system(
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

fn text(events: &[StreamEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

fn ended(events: &[StreamEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, StreamEvent::MessageEnd { .. }))
}

fn errors(events: &[StreamEvent]) -> Vec<(String, Option<u64>)> {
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

#[tokio::test]
async fn text_turn_streams_once_and_reuses_the_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("text please")], None).await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::SessionId(_)))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::TokenUsage { .. }))
    );
    assert!(errors(&events).is_empty(), "{events:?}");

    let limits = provider.rate_limit_snapshot().expect("rate limits stored");
    assert_eq!(limits.five_hour.unwrap().utilization, Some(0.25));
    // The same report reaches the daemon's account-usage list.
    assert!(
        jcode_provider_core::cli_usage::cli_account_usage()
            .iter()
            .any(|u| u.label.starts_with("Claude Code") && !u.windows.is_empty())
    );

    // Second turn goes to the same child: still one launch.
    let events = run_turn(
        &provider,
        &[
            Message::user("text please"),
            Message::assistant_text("Hello from fake claude"),
            Message::user("text again"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1);

    // The CLI's model list replaces the fallback catalog.
    assert_eq!(
        provider.available_models_display(),
        vec!["claude-opus-5-5".to_string(), "claude-sonnet-5".to_string()]
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn background_task_rows_follow_claude_code_between_turns() {
    use jcode_base::bus::{BackgroundTaskStatus, Bus, BusEvent};
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_session("session-fake-bg");
    let mut bus = Bus::global().subscribe();

    let events = run_turn(&provider, &[Message::user("bgtask")], None).await;
    assert_eq!(text(&events), "started");

    // The finish arrives after the turn ended; it must still reach the bus.
    let mut started = None;
    let mut finished = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while finished.is_none() {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("background task finish published after the turn")
            .unwrap();
        match event {
            BusEvent::UiActivity(a) if a.session_id.as_deref() == Some("session-fake-bg") => {
                started = Some(a.message)
            }
            BusEvent::BackgroundTaskCompleted(c) if c.session_id == "session-fake-bg" => {
                finished = Some(c)
            }
            _ => {}
        }
    }
    assert_eq!(
        started.as_deref(),
        Some("**Background task started** `bgfake1` · `subagent: Fake background agent`")
    );
    let finished = finished.unwrap();
    assert_eq!(finished.task_id, "bgfake1");
    assert!(matches!(finished.status, BackgroundTaskStatus::Completed));
    assert_eq!(
        finished.output_preview,
        "Agent \"Fake background agent\" completed"
    );
}

#[tokio::test]
async fn queued_turn_shows_claude_codes_own_follow_up_turn() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("queued")], None).await;
    // The follow-up turn ahead of ours is shown and its tool request served,
    // but its result does not end ours.
    assert_eq!(text(&events), "follow-up\n\nfollow-up tool allow\n\nanswer");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// A limit rejection of Claude Code's own turn, queued ahead of ours, does
/// not end ours.
#[tokio::test]
async fn rejected_follow_up_does_not_end_the_queued_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("queuedlimit")], None).await;
    assert!(text(&events).ends_with("answer"), "{events:?}");
    // The server ends a request at any error.
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// Claude Code acknowledges each prompt before its output. Once it has, a
/// limit rejection that lands before ours is acknowledged is its own turn's.
#[tokio::test]
async fn rejection_before_the_prompt_is_acknowledged_is_not_ours() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("acked")], None).await;
    let messages = [
        Message::user("acked"),
        Message::assistant_text("answer"),
        Message::user("preack"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "answer", "{events:?}");
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(ended(&events), "{events:?}");
    provider.shutdown().await;
}

/// A prompt cancelled while queued waits for its own cancellation, not the
/// unnamed result of the CLI's turn ahead of it, so nothing leaks onward.
#[tokio::test]
async fn cancelling_a_queued_prompt_waits_for_its_own_end() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(&[Message::user("queuedcancel")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Cancel once the CLI's own turn is showing, like Esc does.
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(event) = stream.next().await {
            if matches!(event, Ok(StreamEvent::TextDelta(ref t)) if t.contains("follow-up")) {
                break;
            }
        }
    })
    .await
    .unwrap();
    drop(stream);
    let messages = [
        Message::user("queuedcancel"),
        Message::assistant_text("follow-up"),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert_eq!(text(&events), "Hello from fake claude", "{events:?}");
    assert_eq!(fake.launches().len(), 1, "the child is kept");
    provider.shutdown().await;
}

/// A subagent's jcode tool call still open at the turn's end gets an answer,
/// or Claude Code would wait on it forever.
#[tokio::test]
async fn open_jcode_tool_call_is_answered_when_the_turn_ends() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("lateresult")], None).await;
    assert_eq!(text(&events), "ended");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let reply = loop {
        let reply = fake
            .inputs()
            .into_iter()
            .find(|row| row["message"]["response"]["response"]["mcp_response"]["id"] == 7);
        if let Some(reply) = reply {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "open call answered");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let result = &reply["message"]["response"]["response"]["mcp_response"]["result"];
    assert_eq!(result["isError"], true, "{result}");
    provider.shutdown().await;
}

/// A wake whose turn a prompt already showed ends cleanly and sends nothing.
#[tokio::test]
async fn stale_wake_ends_with_message_end_and_sends_nothing() {
    use jcode_base::bus::{Bus, BusEvent};
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_session("session-fake-stale");
    let mut bus = Bus::global().subscribe();
    run_turn(&provider, &[Message::user("selfdone")], None).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let wake = loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("self-started turn wakes the session")
            .unwrap();
        if let BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == "session-fake-stale"
        {
            break event.message;
        }
    };
    assert!(!provider.is_stale_wake(&wake), "its output is still held");
    // A prompt runs first and shows the held turn.
    let history = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &history, None).await;
    let shown = text(&events);
    assert!(shown.contains("continued"), "{events:?}");
    // jcode drops it now instead of running a turn for it.
    assert!(provider.is_stale_wake(&wake));
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("text"),
        Message::assistant_text(&shown),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(ended(&events), "{events:?}");
    assert!(text(&events).is_empty(), "{events:?}");
    // Final as it is: jcode must not retry it as a failed empty response.
    assert!(
        events.iter().any(
            |e| matches!(e, StreamEvent::MessageEnd { stop_reason: Some(r) }
            if r == jcode_message_types::NO_REPLY_STOP_REASON)
        ),
        "{events:?}"
    );
    let prompts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .count();
    assert_eq!(prompts, 2, "the stale wake is not sent to Claude Code");
    provider.shutdown().await;
}

/// Run `prompt` on a provider bound to `session` and return the wake its
/// self-started turn publishes.
async fn wake_after(provider: &ClaudeCodeProvider, session: &str, prompt: &str) -> String {
    use jcode_base::bus::{Bus, BusEvent};
    provider.bind_session(session);
    let mut bus = Bus::global().subscribe();
    run_turn(provider, &[Message::user(prompt)], None).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("self-started turn wakes the session")
            .unwrap();
        if let BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == session
        {
            return event.message;
        }
    }
}

/// A wake from a child that died with its follow-up unshown is still known to
/// the replacement. The resumed session holds the notification but answers
/// nothing by itself, so it is asked to continue (never sent the wake).
#[tokio::test]
async fn wake_from_an_exited_child_continues_the_resumed_session() {
    wake_from_an_exited_child(false).await;
}

/// When the session cannot be resumed the new one lacks the follow-up, so the
/// loss is reported.
#[tokio::test]
async fn wake_from_an_exited_child_is_not_sent_to_a_new_session() {
    wake_from_an_exited_child(true).await;
}

async fn wake_from_an_exited_child(forget_session: bool) {
    let fake = Fake::new();
    let provider = fake.provider();
    let session = format!("session-fake-exit-{forget_session}");
    let wake = wake_after(&provider, &session, "selfexit").await;
    // Let the child exit before the wake is handled.
    tokio::time::sleep(Duration::from_millis(800)).await;
    if forget_session {
        std::fs::remove_file(fake.root.join("sessions.json")).unwrap();
    }
    let messages = [
        Message::user("selfexit"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    assert!(!provider.is_stale_wake(&wake), "the loss is still reported");
    let events = run_turn(&provider, &messages, None).await;
    let errors = errors(&events);
    let prompts: Vec<String> = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| row["message"].to_string())
        .collect();
    assert!(
        prompts.iter().all(|prompt| !prompt.contains("wake")),
        "the wake is never sent: {prompts:?}"
    );
    if forget_session {
        assert!(
            errors
                .iter()
                .any(|(message, _)| message.contains("restarted")),
            "{events:?}"
        );
        assert_eq!(prompts.len(), 1, "{prompts:?}");
    } else {
        assert!(errors.is_empty(), "{events:?}");
        assert_eq!(prompts.len(), 2, "{prompts:?}");
        assert!(prompts[1].contains("A background task you started has finished"));
        assert!(text(&events).contains("unknown command A"), "{events:?}");
    }
    provider.shutdown().await;
}

/// A lost wake beside a real prompt does not stop the prompt, but says so.
#[tokio::test]
async fn lost_wake_beside_a_prompt_is_reported() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-exit-mixed", "selfexit").await;
    // Let the child exit before the wake is handled.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let messages = [
        Message::user("selfexit"),
        Message::assistant_text("started"),
        Message::user(&wake),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(
        events.iter().any(|event| matches!(event,
            StreamEvent::StatusDetail { detail } if detail.contains("restarted"))),
        "{events:?}"
    );
    provider.shutdown().await;
}

/// A child stopped with its follow-up still held loses that follow-up; the
/// next child must not take the wake as its own, and is asked to continue.
#[tokio::test]
async fn wake_from_a_stopped_child_continues_the_resumed_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-stopped", "selfdone").await;
    provider.shutdown().await;
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(text(&events).contains("unknown command A"), "{events:?}");
    assert_eq!(fake.launches().len(), 2, "resumed once");
    provider.shutdown().await;
}

/// A launch option changes while Claude Code runs its own follow-up. The
/// adopting turn keeps the child that holds it; the next turn restarts.
#[tokio::test]
async fn follow_up_keeps_its_child_when_the_launch_shape_changed() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-shape", "selfturn").await;
    provider.set_reasoning_effort("high").unwrap();
    let messages = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    let shown = text(&events);
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(shown.starts_with("continued"), "{events:?}");
    assert_eq!(fake.launches().len(), 1, "the follow-up's child is kept");
    let next = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(&wake),
        Message::assistant_text(&shown),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &next, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(
        fake.launches().len(),
        2,
        "the changed effort applies next turn"
    );
    provider.shutdown().await;
}

/// A wake drained beside a real follow-up is stripped from the prompt; the
/// prompt's turn shows the held output.
#[tokio::test]
async fn wake_beside_a_prompt_is_not_sent() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-mixed", "selfdone").await;
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user(&wake),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).contains("continued"), "{events:?}");
    let prompts: Vec<String> = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| row["message"]["message"].to_string())
        .collect();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(
        prompts[1].contains("text") && !prompts[1].contains("(wake "),
        "{prompts:?}"
    );
    assert!(provider.is_stale_wake(&wake));
    provider.shutdown().await;
}

/// A child that dies after the adopted follow-up was shown reports a failure,
/// not a quiet end: the partial reply is no finished turn.
#[tokio::test]
async fn exit_after_adopted_output_is_an_error() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-adoptexit", "selfexit").await;
    let messages = [
        Message::user("selfexit"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).contains("continued"), "{events:?}");
    assert!(!errors(&events).is_empty(), "{events:?}");
    let prompts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .count();
    assert_eq!(prompts, 1, "the wake is not sent as a prompt");
    provider.shutdown().await;
}

/// A usage limit Claude Code hits in its own follow-up reaches the adopting
/// turn with its reset time.
#[tokio::test]
async fn adopted_follow_up_keeps_its_usage_limit() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-selflimit", "selflimit").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let messages = [
        Message::user("selflimit"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    let errors = errors(&events);
    assert!(
        errors.iter().any(|(_, retry)| retry.is_some()),
        "{events:?}"
    );
    provider.shutdown().await;
}

/// A wake after turns the child never saw (another provider ran them) does
/// not adopt: that would skip them. The next prompt carries them.
#[tokio::test]
async fn wake_after_an_unseen_exchange_keeps_it_for_the_next_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-unseen", "selfdone").await;
    let mut messages = vec![
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user("asked elsewhere"),
        Message::assistant_text("answered elsewhere"),
        Message::user(&wake),
    ];
    // Twice: the wake stays unseen, so it is still recognized.
    for _ in 0..2 {
        let events = run_turn(&provider, &messages, None).await;
        assert!(ended(&events), "{events:?}");
        assert!(text(&events).is_empty(), "{events:?}");
    }
    messages.push(Message::user("text"));
    let events = run_turn(&provider, &messages, None).await;
    assert!(
        text(&events).contains("continued"),
        "held output is shown: {events:?}"
    );
    let prompts: Vec<String> = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .map(|row| row["message"]["message"].to_string())
        .collect();
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[1].contains("answered elsewhere"), "{prompts:?}");
    provider.shutdown().await;
}

/// The CLI's own follow-up was shown before the child died, so the prompt is
/// not retried: the retry's checkpoint would lack that output. The prompt,
/// still queued, never started, so the next request carries it.
#[tokio::test]
async fn exit_after_shown_follow_up_is_not_retried() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let mut messages = vec![
        Message::user("text"),
        Message::assistant_text("Hello from fake claude"),
        Message::user("queuedexit"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).contains("follow-up"), "{events:?}");
    assert!(!errors(&events).is_empty(), "{events:?}");
    assert_eq!(fake.launches().len(), 1, "no retry");
    messages.push(Message::assistant_text("follow-up"));
    messages.push(Message::user("echo-prompt"));
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).contains("queuedexit"), "{events:?}");
    provider.shutdown().await;
}

/// An unseen exchange with no text (an image, a tool result) also keeps a
/// wake from adopting past it.
#[tokio::test]
async fn wake_after_an_unseen_textless_exchange_does_not_adopt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let wake = wake_after(&provider, "session-fake-textless", "selfdone").await;
    let messages = [
        Message::user("selfdone"),
        Message::assistant_text("started"),
        Message::user_with_images("", vec![("image/png".into(), "aGk=".into())]),
        Message::tool_result("toolu_x", "", false),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(ended(&events), "{events:?}");
    assert!(text(&events).is_empty(), "not adopted: {events:?}");
    provider.shutdown().await;
}

/// The real CLI names the prompt on its results and not on its own turns'.
/// Once it has, a result naming nothing does not end a prompt's turn, even
/// when that turn's start was not seen while detached.
#[tokio::test]
async fn unnamed_result_does_not_end_a_prompt_once_the_cli_names_prompts() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let messages = [
        Message::user("text"),
        Message::assistant_text("Hello from fake claude"),
        Message::user("racefollow"),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(text(&events).ends_with("answer"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn self_started_turn_wakes_the_session_and_is_adopted_without_a_prompt() {
    use jcode_base::bus::{Bus, BusEvent};
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_session("session-fake-self");
    let mut bus = Bus::global().subscribe();

    let events = run_turn(&provider, &[Message::user("selfturn")], None).await;
    assert_eq!(text(&events), "started");

    // Claude Code starts its own turn after ours ended; jcode is asked to wake.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let wake = loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("self-started turn wakes the session")
            .unwrap();
        if let BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == "session-fake-self"
        {
            break event.message;
        }
    };

    // The woken turn shows that turn and answers its held tool request,
    // without sending the wake to Claude Code as a prompt.
    let messages = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    let shown = text(&events);
    assert!(shown.starts_with("continued"), "{shown}");
    assert!(
        shown.ends_with("tool allow"),
        "held tool request served: {shown}"
    );
    assert!(errors(&events).is_empty(), "{events:?}");
    let prompts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .count();
    assert_eq!(prompts, 1, "the wake is not sent to Claude Code");
    provider.shutdown().await;
}

/// A client that answered approvals unbinds once its prompt ends. Claude
/// Code's own follow-up then runs with no approver; the child launched to ask
/// about every tool still serves it, so the follow-up is shown, not lost.
#[tokio::test]
async fn follow_up_after_the_approving_client_unbinds_is_shown() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        planning: false,
        approver: Some(std::sync::Arc::new(|_, _, _| {
            Box::pin(async { Some(false) })
        })),
    });
    let wake = wake_after(&provider, "session-fake-unbound", "selfturn").await;
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding::default());
    let messages = [
        Message::user("selfturn"),
        Message::assistant_text("started"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    let shown = text(&events);
    assert!(errors(&events).is_empty(), "{events:?}");
    assert!(shown.starts_with("continued"), "{events:?}");
    // The configured bypass decides, not the unbound client's denial.
    assert!(shown.ends_with("tool allow"), "{shown}");
    assert_eq!(fake.launches().len(), 1, "the child is not restarted");
    provider.shutdown().await;
}

/// The live shape of a background subagent (probe, 2026-12-02): after our
/// turn ends, the subagent calls a jcode tool over SDK MCP, then Claude Code
/// runs a follow-up turn of its own with no command_lifecycle. The subagent's
/// work alone must not wake jcode: that would hold the session busy for as
/// long as it runs. Its idle call is refused; the follow-up is adopted.
#[tokio::test]
async fn background_subagent_follow_up_is_adopted_and_its_idle_call_refused() {
    use jcode_base::bus::{Bus, BusEvent};
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_session("session-fake-bgagent");
    let mut bus = Bus::global().subscribe();

    let events = run_turn(&provider, &[Message::user("bgagent")], None).await;
    assert_eq!(text(&events), "launched");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let wake = loop {
        let event = tokio::time::timeout_at(deadline, bus.recv())
            .await
            .expect("the follow-up turn wakes the session")
            .unwrap();
        if let BusEvent::ProviderTurnStarted(event) = event
            && event.session_id == "session-fake-bgagent"
        {
            break event.message;
        }
    };

    let messages = [
        Message::user("bgagent"),
        Message::assistant_text("launched"),
        Message::user(&wake),
    ];
    let events = run_turn(&provider, &messages, None).await;
    assert!(errors(&events).is_empty(), "{events:?}");
    assert_eq!(text(&events), " subagent said denied");
    assert!(ended(&events), "{events:?}");
    let prompts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .count();
    assert_eq!(prompts, 1, "the wake is not sent to Claude Code");
    provider.shutdown().await;
}

/// Permission mode `claude` was launched with.
fn launched_permission_mode(fake: &Fake) -> String {
    let launch = &fake.launches()[0];
    let argv: Vec<&str> = launch["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let at = argv.iter().position(|a| *a == "--permission-mode").unwrap();
    argv[at + 1].to_string()
}

async fn native_permission_behavior(mode: &str, tool_name: &str) -> String {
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

// A resumed reload continuation hit the weekly limit, and jcode's interrupt
// left "[Request interrupted by user]" in Claude Code's transcript. The CLI
// ends a rejected turn itself, so jcode must not interrupt it.

#[path = "cases/native_cases_1_tests.rs"]
mod native_cases_1;

#[path = "cases/native_cases_2_tests.rs"]
mod native_cases_2;
