// Purpose: Simulate spent and ready CLI accounts including streamed text and tool side effects.
// Invariants: Honor manual pins, avoid replaying tools and roll back partial text before retrying.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover/tests/claude_code.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/server/turn_failover_instance_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude_code.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

/// What the spent account streams before it hits the limit.
#[derive(Clone, Copy, PartialEq)]
enum BeforeLimit {
    Nothing,
    /// It runs a CLI tool.
    Tool,
    /// A CLI tool still runs: its result never arrives.
    RunningTool,
    /// It owns its whole agent loop, and may not report the tools it ran.
    UnreportedTool,
    /// It streams part of a text answer.
    Text,
    /// It refuses the request, so no stream opens.
    Open,
    /// The request fails for another reason; the CLI may have worked.
    OpenFailure,
}

/// Claude Code with one CLI instance (account) per id. `spent` answers
/// every turn with the CLI's weekly usage-limit error.
#[derive(Clone)]
struct ClaudeCodeInstances {
    instance: Arc<StdMutex<String>>,
    ids: [&'static str; 2],
    spent: &'static str,
    before_limit: BeforeLimit,
    calls: Arc<StdMutex<Vec<String>>>,
}

#[async_trait]
impl Provider for ClaudeCodeInstances {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        let instance = self.instance.lock().unwrap().clone();
        self.calls.lock().unwrap().push(instance.clone());
        if instance == self.spent {
            match self.before_limit {
                BeforeLimit::Open => anyhow::bail!(
                    "Claude Code ({instance}) weekly limit reached; resets in 7h 53m. \
                     [account-usage-limit resets_at=4102444800]"
                ),
                BeforeLimit::OpenFailure => anyhow::bail!("Claude Code exited with status 1"),
                _ => {}
            }
        }
        let events = if instance == self.spent {
            let mut events: Vec<anyhow::Result<StreamEvent>> = Vec::new();
            if self.before_limit == BeforeLimit::Text {
                events.push(Ok(StreamEvent::TextDelta("partial answer, ".into())));
            }
            if matches!(
                self.before_limit,
                BeforeLimit::Tool | BeforeLimit::RunningTool
            ) {
                events.extend(
                    [
                        StreamEvent::ToolUseStart {
                            id: "toolu_commit".into(),
                            name: "Bash".into(),
                        },
                        StreamEvent::ToolInputDelta(r#"{"command":"git commit -am wip"}"#.into()),
                        StreamEvent::ToolUseEnd,
                    ]
                    .map(Ok),
                );
            }
            if self.before_limit == BeforeLimit::Tool {
                events.push(Ok(StreamEvent::ToolResult {
                    tool_use_id: "toolu_commit".into(),
                    content: "[master 1234567] wip".into(),
                    is_error: false,
                }));
            }
            events.push(Ok(StreamEvent::Error {
                message: format!(
                    "Claude Code ({instance}) weekly limit reached; resets in 7h 53m. \
                         [account-usage-limit resets_at=4102444800]"
                ),
                retry_after_secs: Some(28_380),
            }));
            events
        } else {
            vec![
                Ok(StreamEvent::TextDelta(format!("answered on {instance}"))),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ]
        };
        Ok(Box::pin(futures::stream::iter(events)))
    }
    fn name(&self) -> &str {
        "Claude Code"
    }
    /// As the real runtime answers.
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn owns_agent_loop(&self) -> bool {
        self.before_limit == BeforeLimit::UnreportedTool
    }
    fn model(&self) -> String {
        "claude-opus-5-5".into()
    }
    fn resolved_account_label(&self, kind: crate::provider::AccountProviderKind) -> Option<String> {
        (kind == crate::provider::AccountProviderKind::ClaudeCode)
            .then(|| self.instance.lock().unwrap().clone())
    }
    fn set_route_selection(&self, selection: &RouteSelection) -> anyhow::Result<()> {
        if let jcode_provider_core::RuntimeKey::ClaudeCode {
            instance: Some(instance),
        } = &selection.runtime_key
        {
            *self.instance.lock().unwrap() = instance.clone();
        }
        Ok(())
    }
    fn model_routes(&self) -> Vec<ModelRoute> {
        let settings = crate::auth::claude_code::settings();
        crate::provider::claude_code_routes_for(&settings, |_| vec!["claude-opus-5-5".into()])
            .into_iter()
            .filter(
                |route| match RouteSelection::from_model_route(route).runtime_key {
                    jcode_provider_core::RuntimeKey::ClaudeCode { instance } => self
                        .ids
                        .contains(&instance.as_deref().unwrap_or(&settings.default_instance)),
                    _ => false,
                },
            )
            .collect()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// The turn result, the instances asked, the session's final pin, the
/// events clients received, and the session history.
type SpentAccountTurn = (
    anyhow::Result<()>,
    Vec<String>,
    Option<String>,
    Vec<ServerEvent>,
    Vec<crate::session::StoredMessage>,
);

/// One ACP (server-failover) turn on a session whose route bound it to
/// Claude Code instance `ids[0]`, which is out of weekly usage.
fn claude_code_spent_account_turn(
    ids: [&'static str; 2],
    pool: crate::auth::account_pool::AccountPool,
    before_limit: BeforeLimit,
) -> SpentAccountTurn {
    let _guard = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let home = tempfile::tempdir().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", home.path());
            std::fs::write(
                home.path().join("config.toml"),
                format!(
                    "[provider.claude_code]\ndefault_instance = \"default\"\n\
                         [[provider.claude_code.instances]]\nid = \"default\"\n\
                         [[provider.claude_code.instances]]\nid = \"{}\"\n\
                         [[provider.claude_code.instances]]\nid = \"{}\"\n",
                    ids[0], ids[1]
                ),
            )
            .unwrap();
            crate::config::Config::invalidate_cache();
            pool.save().unwrap();

            let provider = ClaudeCodeInstances {
                instance: Arc::new(StdMutex::new(ids[0].to_string())),
                ids,
                spent: ids[0],
                before_limit,
                calls: Arc::new(StdMutex::new(Vec::new())),
            };
            let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
            let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
            let session =
                crate::session::Session::create_with_id(format!("session_{}", ids[0]), None, None);
            let agent = Arc::new(Mutex::new(Agent::new_with_session(
                provider_dyn,
                registry,
                session,
                None,
            )));
            let (tx, mut rx) = mpsc::unbounded_channel();
            let result = process_message_with_server_failover(
                Arc::clone(&agent),
                "hello",
                Vec::new(),
                None,
                tx,
                true,
            )
            .await;
            let mut events = Vec::new();
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
            let history = agent.lock().await.messages().to_vec();
            let calls = provider.calls.lock().unwrap().clone();
            let pin =
                provider.resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode);
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
            (result, calls, pin, events, history)
        })
}

/// The Claude Code account a session's route bound it to ran out of
/// weekly usage. The same session retries the turn on another account.
#[test]
fn auth_never_again_claude_code_usage_limit_fails_over_to_another_account() {
    let (result, calls, pin, ..) = claude_code_spent_account_turn(
        ["cc-spent-a", "cc-ready-a"],
        Default::default(),
        BeforeLimit::Nothing,
    );
    assert!(
        result.is_ok(),
        "turn should succeed after failover: {result:?}"
    );
    assert_eq!(calls, vec!["cc-spent-a", "cc-ready-a"]);
    assert_eq!(pin.as_deref(), Some("cc-ready-a"));
}

/// The CLI refuses the request itself, so nothing ran: the other account takes
/// the turn. Any other failure to open may follow work and is not replayed.
#[test]
fn auth_never_again_claude_code_limit_at_request_open_fails_over_to_another_account() {
    let (result, calls, pin, ..) = claude_code_spent_account_turn(
        ["cc-spent-f", "cc-ready-f"],
        Default::default(),
        BeforeLimit::Open,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, vec!["cc-spent-f", "cc-ready-f"]);
    assert_eq!(pin.as_deref(), Some("cc-ready-f"));

    let (result, calls, ..) = claude_code_spent_account_turn(
        ["cc-spent-g", "cc-ready-g"],
        Default::default(),
        BeforeLimit::OpenFailure,
    );
    let error = crate::util::format_error_chain(&result.expect_err("no failover"));
    assert!(
        error.contains(crate::network_retry::INFERENCE_NO_REPLAY),
        "{error}"
    );
    assert_eq!(calls, vec!["cc-spent-g"]);
}

/// An account taken out of the automatic pool is a manual choice: the
/// turn keeps its error, and the error names that account.
#[test]
fn auth_never_again_claude_code_manual_account_keeps_its_named_error() {
    let pool = crate::auth::account_pool::AccountPool {
        excluded: vec!["claude-code:cc-spent-b".into()],
        ..Default::default()
    };
    let (result, calls, pin, ..) =
        claude_code_spent_account_turn(["cc-spent-b", "cc-ready-b"], pool, BeforeLimit::Nothing);
    let error = crate::util::format_error_chain(&result.expect_err("no failover"));
    assert!(
        error.contains("Claude Code (cc-spent-b) weekly limit reached"),
        "{error}"
    );
    assert_eq!(calls, vec!["cc-spent-b"]);
    assert_eq!(pin.as_deref(), Some("cc-spent-b"));
}

/// The CLI already ran a tool (a `git commit`) when its next API call hit
/// the weekly limit. Nothing of that stream was saved, so a retry on
/// another account would replay the prompt and run the tool again.
#[test]
fn auth_never_again_claude_code_limit_after_a_tool_ran_is_not_replayed() {
    let (result, calls, pin, ..) = claude_code_spent_account_turn(
        ["cc-spent-c", "cc-ready-c"],
        Default::default(),
        BeforeLimit::Tool,
    );
    let error = crate::util::format_error_chain(&result.expect_err("no failover"));
    assert!(
        error.contains("Claude Code (cc-spent-c) weekly limit reached"),
        "{error}"
    );
    assert_eq!(calls, vec!["cc-spent-c"], "the prompt is not replayed");
    assert_eq!(pin.as_deref(), Some("cc-spent-c"));
}

/// The same when nothing proves the tool finished: one that still ran at the
/// limit, or one that an agent with its own loop never reported.
#[test]
fn auth_never_again_claude_code_limit_after_unfinished_or_unreported_work_is_not_replayed() {
    for before_limit in [BeforeLimit::RunningTool, BeforeLimit::UnreportedTool] {
        let (result, calls, ..) = claude_code_spent_account_turn(
            ["cc-spent-e", "cc-ready-e"],
            Default::default(),
            before_limit,
        );
        assert!(result.is_err());
        assert_eq!(calls, vec!["cc-spent-e"], "the prompt is not replayed");
    }
}

/// The spent account streamed part of an answer before the limit. The
/// new account replays the turn from the top, so clients are told to
/// drop the partial text first, and history keeps only the new answer.
#[test]
fn auth_never_again_claude_code_partial_reply_is_rolled_back_on_failover() {
    let (result, calls, _, events, history) = claude_code_spent_account_turn(
        ["cc-spent-d", "cc-ready-d"],
        Default::default(),
        BeforeLimit::Text,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(calls, vec!["cc-spent-d", "cc-ready-d"]);

    // What a client shows: deltas append, a rollback clears.
    let mut shown = String::new();
    let mut order = Vec::new();
    for event in &events {
        match event {
            ServerEvent::TextDelta { text } => {
                shown.push_str(text);
                order.push(text.clone());
            }
            ServerEvent::RetryRollback { .. } => {
                shown.clear();
                order.push("<rollback>".into());
            }
            _ => {}
        }
    }
    assert_eq!(
        order,
        vec!["partial answer, ", "<rollback>", "answered on cc-ready-d"],
        "the rollback comes between the partial text and the replay"
    );
    assert_eq!(shown, "answered on cc-ready-d");

    let texts: Vec<String> = history
        .iter()
        .filter(|message| message.role == crate::message::Role::Assistant)
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            crate::message::ContentBlock::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        texts,
        vec!["answered on cc-ready-d"],
        "the partial text is never saved"
    );
}

#[path = "../../turn_failover_instance_tests.rs"]
mod prepared;
