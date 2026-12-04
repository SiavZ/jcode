//! End-to-end tests of the Claude Code runtime against a fake `claude`
//! (`tests/fake_claude.py`) that speaks the Agent SDK stream-json protocol.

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

struct Fake {
    _dir: tempfile::TempDir,
    root: PathBuf,
    log: PathBuf,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let log = root.join("argv.log");
        // A tiny wrapper so each test has its own state dir and argv log.
        let wrapper = root.join("claude");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake_claude.py");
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
        }
    }

    fn settings(&self) -> ClaudeCodeSettings {
        ClaudeCodeSettings {
            binary: self.root.join("claude").display().to_string(),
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
/// the replacement, which reports the loss instead of sending the wake as a
/// prompt or ending as if there was nothing.
#[tokio::test]
async fn wake_from_an_exited_child_is_not_sent_as_a_prompt() {
    wake_from_an_exited_child(false).await;
}

/// Likewise when the session cannot be resumed and the replacement is new.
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
    assert!(
        errors
            .iter()
            .any(|(message, _)| message.contains("restarted")),
        "{events:?}"
    );
    let prompts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["type"] == "user")
        .count();
    assert_eq!(prompts, 1, "the wake is not sent to the new child");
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
/// next child must not take the wake as its own.
#[tokio::test]
async fn wake_from_a_stopped_child_reports_the_loss() {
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
    assert!(
        errors(&events)
            .iter()
            .any(|(message, _)| message.contains("restarted")),
        "{events:?}"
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

#[tokio::test]
async fn idle_jcode_tool_call_says_the_turn_ended() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("idlemcp")], None).await;
    assert_eq!(text(&events), "ended");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let reply = loop {
        let reply = fake
            .inputs()
            .into_iter()
            .find(|row| row["message"]["response"]["response"]["mcp_response"]["id"] == 9);
        if let Some(reply) = reply {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "idle call answered");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let result = &reply["message"]["response"]["response"]["mcp_response"]["result"];
    assert_eq!(
        result["content"][0]["text"],
        "The jcode turn that requested this tool has ended."
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn child_gets_the_requesting_clients_lane_env() {
    let fake = Fake::new();
    let provider = fake.provider();
    let lane = vec![
        ("AM_ME".to_string(), "lane-a".to_string()),
        ("YARAN_HOME".to_string(), "/lanes/yaran".to_string()),
    ];
    let messages = [Message::user("text")];
    jcode_base::hooks::with_client_terminal_env(lane, run_turn(&provider, &messages, None)).await;
    let launch = &fake.launches()[0];
    assert_eq!(launch["lane"]["AM_ME"], "lane-a");
    assert_eq!(launch["lane"]["YARAN_HOME"], "/lanes/yaran");
    provider.shutdown().await;
}

#[tokio::test]
async fn spawn_argv_matches_the_sdk_protocol() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.set_reasoning_effort("high").unwrap();
    run_turn(&provider, &[Message::user("text")], None).await;
    let launch = &fake.launches()[0];
    let argv: Vec<&str> = launch["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for flag in [
        "--output-format",
        "stream-json",
        "--input-format",
        "--permission-prompt-tool",
        "stdio",
        "--include-partial-messages",
        "--mcp-config",
    ] {
        assert!(argv.contains(&flag), "missing {flag} in {argv:?}");
    }
    assert!(argv.iter().any(|a| a.starts_with("--session-id=")));
    assert!(argv.windows(2).any(|w| w == ["--effort", "high"]));
    assert!(argv.windows(2).any(|w| w == ["--model", "claude-opus-5-5"]));
    assert!(
        launch["config_dir"].is_null(),
        "default instance has no CLAUDE_CONFIG_DIR"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn builtin_tool_turn_renders_tool_use_and_result() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("tool")], None).await;
    let start = events
        .iter()
        .position(|e| matches!(e, StreamEvent::ToolUseStart { name, .. } if name == "Read"));
    let result = events.iter().position(|e| {
        matches!(e, StreamEvent::ToolResult { content, is_error: false, .. } if content.contains("hello"))
    });
    assert!(start.is_some() && result.is_some(), "{events:?}");
    assert!(start < result);
    assert!(text(&events).contains("The file says hello"));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::NativeToolCall { .. })),
        "built-in tools never round-trip through jcode"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn permission_request_is_answered_by_mode() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("perm")], None).await;
    assert_eq!(text(&events), "permission:allow");
    provider.shutdown().await;

    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        permission_mode: "dontAsk".into(),
        ..fake.settings()
    });
    let events = run_turn(&provider, &[Message::user("perm")], None).await;
    assert_eq!(text(&events), "permission:deny");
    provider.shutdown().await;
}

#[tokio::test]
async fn instance_permission_arguments_control_native_tool_replies() {
    for args in [
        "--permission-mode=default",
        "--permission-mode plan",
        "--permission-mode=acceptEdits",
        "--permission-mode=dontAsk",
        "--permission-mode=invalid",
        "--permission-mode",
    ] {
        let fake = Fake::new();
        let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
            instances: vec![ClaudeCodeInstance {
                id: "restricted".into(),
                launch_args: Some(args.into()),
                ..Default::default()
            }],
            ..fake.settings()
        });
        let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
        assert_eq!(text(&events), "permission:deny", "{args}");
        provider.shutdown().await;
    }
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

#[tokio::test]
async fn approving_client_answers_native_permission_requests() {
    // `None`: the client cannot answer, so the configured bypass decides.
    for (answer, expected) in [
        (Some(false), "permission:deny"),
        (Some(true), "permission:allow"),
        (None, "permission:allow"),
    ] {
        let fake = Fake::new();
        // The configured bypass default must yield to the approving client.
        let provider = fake.provider();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
            planning: false,
            approver: Some(std::sync::Arc::new(move |id, name, input: Value| {
                seen.lock()
                    .unwrap()
                    .push((id, name, input["file_path"].clone()));
                Box::pin(async move { answer })
            })),
        });
        let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
        assert_eq!(text(&events), expected, "{answer:?}");
        assert_eq!(launched_permission_mode(&fake), "default");
        assert_eq!(
            *asked.lock().unwrap(),
            vec![(
                "toolu_w".to_string(),
                "Bash".to_string(),
                json!("/tmp/p.txt")
            )]
        );
        provider.shutdown().await;
    }
}

#[tokio::test]
async fn planning_binding_launches_plan_mode_and_denies_edits() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        planning: true,
        approver: Some(std::sync::Arc::new(|_, _, _| {
            Box::pin(async { Some(true) })
        })),
    });
    let events = run_turn(&provider, &[Message::user("perm Write")], None).await;
    assert_eq!(text(&events), "permission:deny");
    assert_eq!(launched_permission_mode(&fake), "plan");
    provider.shutdown().await;
}

#[tokio::test]
async fn unanswered_approval_keeps_a_restrictive_configured_mode() {
    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        permission_mode: "default".into(),
        ..fake.settings()
    });
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        planning: false,
        approver: Some(std::sync::Arc::new(|_, _, _| Box::pin(async { None }))),
    });
    let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
    assert_eq!(text(&events), "permission:deny");
    provider.shutdown().await;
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

#[tokio::test]
async fn explicit_default_denies_native_permission_requests() {
    for tool_name in ["Bash", "Write", "Edit"] {
        assert_eq!(
            native_permission_behavior("default", tool_name).await,
            "permission:deny",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn invalid_permission_mode_denies_native_permission_requests() {
    for tool_name in ["Bash", "Write", "Edit"] {
        assert_eq!(
            native_permission_behavior("invalid", tool_name).await,
            "permission:deny",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn accept_edits_denies_bash_permission_request() {
    assert_eq!(
        native_permission_behavior("acceptEdits", "Bash").await,
        "permission:deny"
    );
}

#[tokio::test]
async fn accept_edits_allows_native_edit_permission_requests() {
    for tool_name in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        assert_eq!(
            native_permission_behavior("acceptEdits", tool_name).await,
            "permission:allow",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn explicit_bypass_allows_bash_permission_request() {
    assert_eq!(
        native_permission_behavior("bypassPermissions", "Bash").await,
        "permission:allow"
    );
}

#[tokio::test]
async fn restrictive_mode_preserves_jcode_mcp_permission_policy() {
    assert_eq!(
        native_permission_behavior("default", "mcp__jcode__echo").await,
        "permission:allow"
    );
}

#[tokio::test]
async fn jcode_tool_is_bridged_over_sdk_mcp() {
    let fake = Fake::new();
    let provider = fake.provider();
    let answer = |name: &str, input: &Value| {
        assert_eq!(name, "echo");
        NativeToolResult::success(
            String::new(),
            format!("echo:{}", input["text"].as_str().unwrap()),
        )
    };
    let events = run_turn(&provider, &[Message::user("mcp echo")], Some(&answer)).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            // The call carries the CLI's tool_use id, not the control request id.
            StreamEvent::NativeToolCall { request_id, tool_name, input }
                if request_id == "toolu_m" && tool_name == "echo" && input["text"] == "MCPOK"
        )),
        "{events:?}"
    );
    // Rendered under the bare jcode tool name.
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolUseStart { name, .. } if name == "echo"))
    );
    assert!(text(&events).contains("mcp:echo:MCPOK"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn native_duplicate_tools_are_not_exposed() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("mcp bash")], None).await;
    // `bash` is not served over MCP, so the call is refused without reaching jcode.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::NativeToolCall { .. }))
    );
    assert!(text(&events).contains("Unknown jcode tool"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn rejected_rate_limit_stops_the_turn_with_retry_after() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(&[Message::user("ratelimit")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        events.push(item.unwrap());
    }
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(errs[0].0.contains("5-hour limit"), "{errs:?}");
    assert!(errs[0].1.unwrap() > 3600);
    let events = run_turn(
        &provider,
        &[Message::user("ratelimit"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

/// A resumed reload continuation hit the weekly limit, and jcode's interrupt
/// left "[Request interrupted by user]" in Claude Code's transcript. The CLI
/// ends a rejected turn itself, so jcode must not interrupt it.
#[tokio::test]
async fn usage_limit_turn_ends_without_an_interrupt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("limit")], None).await;
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(errs[0].0.contains("5-hour limit"), "{errs:?}");
    let events = run_turn(
        &provider,
        &[Message::user("limit"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "the child stays usable");
    // Counted after the next turn, so the fake has read anything sent before it.
    let interrupts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["request"]["subtype"] == "interrupt")
        .count();
    assert_eq!(interrupts, 0, "{:?}", fake.inputs());
    provider.shutdown().await;
}

#[tokio::test]
async fn auth_failure_points_at_the_instance_login() {
    let fake = Fake::new();
    let home = fake.root.join("work-home");
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "work".into(),
        instances: vec![ClaudeCodeInstance {
            id: "work".into(),
            home: Some(home.display().to_string()),
            ..ClaudeCodeInstance::default()
        }],
        ..fake.settings()
    });
    let events = run_turn(&provider, &[Message::user("authfail")], None).await;
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(
        errs[0]
            .0
            .contains(&format!("CLAUDE_CONFIG_DIR={}", home.display())),
        "{errs:?}"
    );
    assert!(errs[0].0.contains("auth login"));
    assert_eq!(
        fake.launches()[0]["config_dir"],
        json!(home.display().to_string())
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn crash_restarts_with_resume_once() {
    let fake = Fake::new();
    let provider = fake.provider();
    let first = run_turn(&provider, &[Message::user("session")], None).await;
    let session = text(&first);
    assert!(session.starts_with("session:new:"), "{session}");
    let session_id = session.trim_start_matches("session:new:").to_string();

    let events = run_turn(
        &provider,
        &[
            Message::user("session"),
            Message::assistant_text(&session),
            Message::user("crash"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&events), "recovered after crash", "{events:?}");
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    let argv = launches[1]["argv"].as_array().unwrap();
    assert!(
        argv.iter()
            .any(|a| a.as_str() == Some(&format!("--resume={session_id}"))),
        "{argv:?}"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn unknown_resume_id_falls_back_to_a_new_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(
            &[Message::user("session")],
            &tools(),
            SYSTEM,
            Some("6f1d2c3b-0000-4000-8000-000000000000"),
        )
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        let event = item.unwrap();
        let done = matches!(event, StreamEvent::MessageEnd { .. });
        events.push(event);
        if done {
            break;
        }
    }
    assert!(text(&events).starts_with("session:new:"), "{events:?}");
    assert_eq!(
        fake.launches().len(),
        2,
        "failed resume, then a new session"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn dropping_the_stream_interrupts_and_keeps_the_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(&[Message::user("slow")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Wait for the turn to start, then cancel like Esc does.
    let first = tokio::time::timeout(Duration::from_secs(20), stream.next())
        .await
        .unwrap();
    assert!(first.is_some());
    drop(stream);
    let events = run_turn(
        &provider,
        &[Message::user("slow"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "interrupt keeps the child alive");
    provider.shutdown().await;
}

#[tokio::test]
async fn cancelling_before_the_turn_sends_never_delivers_the_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    // A conversation with earlier context, so the first send would carry a
    // transcript. Cancelling before it sends must not record that history as
    // seen, or the next request drops the earlier context.
    let history = [
        Message::user("earlier-context-xyz"),
        Message::assistant_text("ok"),
        Message::user("cancel-me"),
    ];
    let stream = provider
        .complete(&history, &tools(), SYSTEM, None)
        .await
        .unwrap();
    // Cancel before consuming any event: the CLI start handshake is still in
    // flight, so the turn must see the closed stream and skip the send.
    drop(stream);
    // The next cumulative request must resend the earlier context, because the
    // cancelled turn delivered nothing to the child.
    let next = [
        Message::user("earlier-context-xyz"),
        Message::assistant_text("ok"),
        Message::user("text"),
    ];
    let events = run_turn(&provider, &next, None).await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "the started child is reused");
    assert!(
        fake.inputs()
            .iter()
            .all(|row| !row.to_string().contains("cancel-me")),
        "the cancelled prompt must never reach the CLI: {:?}",
        fake.inputs()
    );
    assert!(
        fake.inputs()
            .iter()
            .any(|row| row.to_string().contains("earlier-context-xyz")),
        "earlier context must be resent after a before-send cancel: {:?}",
        fake.inputs()
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn model_switch_uses_set_model_and_instance_switch_restarts() {
    let fake = Fake::new();
    let other_home = fake.root.join("personal");
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        instances: vec![
            ClaudeCodeInstance {
                id: "default".into(),
                ..ClaudeCodeInstance::default()
            },
            ClaudeCodeInstance {
                id: "personal".into(),
                home: Some(other_home.display().to_string()),
                ..ClaudeCodeInstance::default()
            },
        ],
        ..fake.settings()
    });
    let mut history = vec![Message::user("text")];
    let first = run_turn(&provider, &history, None).await;
    history.push(Message::assistant_text(&text(&first)));
    history.push(Message::user("model"));
    provider.set_model("claude-code:claude-sonnet-5").unwrap();
    let events = run_turn(&provider, &history, None).await;
    assert_eq!(text(&events), "model:claude-sonnet-5");
    assert_eq!(fake.launches().len(), 1, "set_model is a control request");

    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    assert!(
        provider
            .set_account_pin(
                AccountProviderKind::ClaudeCode,
                Some(AccountPin::new("missing", None)),
            )
            .is_err()
    );
    history.push(Message::assistant_text(&text(&events)));
    history.push(Message::user("session"));
    let events = run_turn(&provider, &history, None).await;
    assert!(
        text(&events).starts_with("session:new:"),
        "another account starts a new Claude session"
    );
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    assert_eq!(
        launches[1]["config_dir"],
        json!(other_home.display().to_string())
    );
    assert_eq!(
        provider.resolved_account_label(AccountProviderKind::ClaudeCode),
        Some("personal".into())
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn supplied_system_prompt_reaches_claude_and_a_change_restarts_with_resume() {
    let fake = Fake::new();
    let provider = fake.provider();
    let french = "Answer in French.";
    let mut history = vec![Message::user("system")];
    let events = run_turn_with_system(&provider, french, &history, None).await;
    let reply = text(&events);
    assert!(
        reply.starts_with("system:You are running inside jcode"),
        "{reply}"
    );
    assert!(reply.ends_with("\n\nAnswer in French."), "{reply}");

    history.push(Message::assistant_text(&reply));
    history.push(Message::user("text"));
    let second = run_turn_with_system(&provider, french, &history, None).await;
    assert_eq!(
        fake.launches().len(),
        1,
        "same instructions reuse the child"
    );

    history.push(Message::assistant_text(&text(&second)));
    history.push(Message::user("system"));
    let events = run_turn_with_system(&provider, "Answer in German.", &history, None).await;
    assert!(
        text(&events).ends_with("\n\nAnswer in German."),
        "{events:?}"
    );
    let launches = fake.launches();
    assert_eq!(launches.len(), 2, "new instructions restart the child");
    assert!(
        launches[1]["argv"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a.as_str().unwrap().starts_with("--resume=")),
        "the restarted child keeps the Claude session"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn session_working_dir_becomes_the_child_cwd_and_is_not_appended() {
    let fake = Fake::new();
    let provider = fake.provider();
    let dir = tempfile::tempdir().unwrap();
    let system = format!(
        "{}\n\nAnswer in French.",
        jcode_base::prompt::own_prompt_session_context(&dir.path().display().to_string())
    );
    let events = run_turn_with_system(&provider, &system, &[Message::user("system")], None).await;
    assert_eq!(
        text(&events),
        format!("system:{JCODE_APPEND_SYSTEM_PROMPT}\n\nAnswer in French.")
    );
    let cwd = fake.launches()[0]["cwd"].as_str().unwrap().to_string();
    assert_eq!(Path::new(&cwd), dir.path().canonicalize().unwrap());
    provider.shutdown().await;
}

#[tokio::test]
async fn instance_switch_ignores_the_agents_stale_resume_id() {
    // The agent keeps passing the last SessionId it saw as
    // resume_session_id. After switching accounts that id belongs to the old
    // instance and must not be resumed under the new one.
    let fake = Fake::new();
    let other_home = fake.root.join("personal");
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        instances: vec![
            ClaudeCodeInstance {
                id: "default".into(),
                ..ClaudeCodeInstance::default()
            },
            ClaudeCodeInstance {
                id: "personal".into(),
                home: Some(other_home.display().to_string()),
                ..ClaudeCodeInstance::default()
            },
        ],
        ..fake.settings()
    });
    let first = run_turn(&provider, &[Message::user("session")], None).await;
    let old_session = text(&first).trim_start_matches("session:new:").to_string();
    provider
        .set_account_pin(
            AccountProviderKind::ClaudeCode,
            Some(AccountPin::new("personal", None)),
        )
        .unwrap();
    let history = [
        Message::user("session"),
        Message::assistant_text(&text(&first)),
        Message::user("echo-prompt"),
    ];
    let mut stream = provider
        .complete(&history, &tools(), SYSTEM, Some(&old_session))
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        let event = item.unwrap();
        let done = matches!(event, StreamEvent::MessageEnd { .. });
        events.push(event);
        if done {
            break;
        }
    }
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    let argv: Vec<&str> = launches[1]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        !argv.iter().any(|a| a.starts_with("--resume=")),
        "new account must not resume the old account's session: {argv:?}"
    );
    assert!(argv.iter().any(|a| a.starts_with("--session-id=")));
    // The new session gets the conversation so far.
    assert!(
        text(&events).contains("previous_conversation"),
        "{events:?}"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn complete_simple_uses_a_one_shot_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    let out = provider
        .complete_simple("summarize this", "be brief")
        .await
        .unwrap();
    assert_eq!(out, "oneshot:summarize this");
    let argv = fake.launches()[0]["argv"].clone();
    let argv: Vec<&str> = argv
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(argv.contains(&"-p"));
    assert!(
        argv.windows(2)
            .any(|w| w == ["--system-prompt", "be brief"])
    );
}

#[tokio::test]
async fn complete_simple_with_usage_uses_one_shot_and_preserves_failed_usage() {
    let fake = Fake::new();
    let provider = fake.provider();
    let (text, usage) = provider
        .complete_simple_with_usage("text", "be brief")
        .await
        .unwrap();
    assert_eq!(text, "oneshot:text");
    assert_eq!(usage.input_tokens, Some(11));
    assert_eq!(usage.output_tokens, Some(7));
    assert_eq!(usage.cache_read_input_tokens, Some(23));
    assert_eq!(usage.cache_creation_input_tokens, Some(13));
    assert_eq!(usage.requested_model, Some(provider.model()));
    assert_eq!(
        usage.resolved_model.as_deref(),
        Some("claude-haiku-4-5-20251001")
    );
    for prompt in ["authfail", "exitfail"] {
        let error = provider
            .complete_simple_with_usage(prompt, "be brief")
            .await
            .unwrap_err();
        let failure = error
            .downcast_ref::<jcode_provider_core::SimpleCompletionError>()
            .unwrap();
        assert_eq!(failure.usage.input_tokens, Some(11));
        assert_eq!(failure.usage.output_tokens, Some(7));
        assert_eq!(failure.provider, "claude-code");
        if prompt == "authfail" {
            assert!(error.to_string().contains("auth login"));
        }
    }
    let launches = fake.launches();
    assert_eq!(launches.len(), 3);
    for launch in launches {
        let argv = launch["argv"].as_array().unwrap();
        assert!(argv.contains(&json!("-p")));
        assert!(argv.contains(&json!("--no-session-persistence")));
        assert!(argv.windows(2).any(|w| w == [json!("--tools"), json!("")]));
    }
}

#[tokio::test]
async fn probe_reports_identity_without_a_prompt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let identity = provider
        .probe_identity(&ClaudeCodeInstance::implicit_default())
        .await
        .unwrap();
    assert_eq!(identity.email.as_deref(), Some("fake@example.com"));
    assert_eq!(identity.subscription.as_deref(), Some("Claude Max"));
    assert_eq!(identity.models, vec!["claude-opus-5-5", "claude-sonnet-5"]);
    let usage = identity.usage;
    let windows: Vec<(&str, f32)> = usage
        .windows
        .iter()
        .map(|w| (w.name.as_str(), w.percent))
        .collect();
    assert_eq!(
        windows,
        vec![
            ("5-hour window", 42.0),
            ("7-day window", 17.0),
            ("7-day window (Fable)", 3.0)
        ]
    );
    // Cached: a second probe does not spawn again.
    provider
        .probe_identity(&ClaudeCodeInstance::implicit_default())
        .await
        .unwrap();
    assert_eq!(fake.launches().len(), 1);
}

#[tokio::test]
async fn forks_get_their_own_child() {
    let fake = Fake::new();
    let provider = fake.provider();
    run_turn(&provider, &[Message::user("text")], None).await;
    let fork = provider.fork();
    assert!(fork.handles_tools_internally());
    let mut stream = fork
        .complete(&[Message::user("text")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        if matches!(item.unwrap(), StreamEvent::MessageEnd { .. }) {
            break;
        }
    }
    assert_eq!(fake.launches().len(), 2);
    provider.shutdown().await;
}
