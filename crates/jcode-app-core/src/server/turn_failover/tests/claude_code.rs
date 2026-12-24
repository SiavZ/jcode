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
    /// Nothing, on a turn that shows its own follow-up.
    FollowUp,
    /// The same, while its process still runs a background task.
    BusyFollowUp,
}

fn running_task() -> jcode_provider_core::ProviderTask {
    jcode_provider_core::ProviderTask {
        task_id: "task".into(),
        run_id: String::new(),
        description: "long build".into(),
        kind: "local_bash".into(),
        status: "running".into(),
        output: String::new(),
    }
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
    home: Arc<StdMutex<Option<crate::provider::AccountPin>>>,
    /// Background work the CLI process of the current instance still runs.
    task: Arc<StdMutex<Option<jcode_provider_core::ProviderTask>>>,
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
    fn account_failover_home(
        &self,
        kind: crate::provider::AccountProviderKind,
    ) -> Option<crate::provider::AccountPin> {
        (kind == crate::provider::AccountProviderKind::ClaudeCode)
            .then(|| self.home.lock().unwrap().clone())
            .flatten()
    }
    fn set_account_failover_home(
        &self,
        kind: crate::provider::AccountProviderKind,
        home: Option<crate::provider::AccountPin>,
    ) {
        if kind == crate::provider::AccountProviderKind::ClaudeCode {
            *self.home.lock().unwrap() = home;
        }
    }
    /// Every account but the spent one counts as reset.
    fn return_account_home_if_reset(&self) -> Vec<crate::provider::AccountProviderKind> {
        let mut home = self.home.lock().unwrap();
        let Some(pin) = home.take_if(|pin| pin.label != self.spent) else {
            return Vec::new();
        };
        *self.instance.lock().unwrap() = pin.label;
        vec![crate::provider::AccountProviderKind::ClaudeCode]
    }
    fn is_stale_wake(&self, _: &str) -> bool {
        false
    }
    async fn native_tasks(&self) -> anyhow::Result<Vec<jcode_provider_core::ProviderTask>> {
        Ok(self.task.lock().unwrap().iter().cloned().collect())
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
    Option<Assigned>,
);

/// What a client that attaches after the turn is told about the account.
struct Assigned {
    serving: Option<String>,
    home: Option<String>,
    counted_as_user_choice: bool,
}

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
                home: Default::default(),
                task: Arc::new(StdMutex::new(
                    (before_limit == BeforeLimit::BusyFollowUp).then(running_task),
                )),
            };
            let content = match before_limit {
                BeforeLimit::FollowUp | BeforeLimit::BusyFollowUp => {
                    format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE)
                }
                _ => "hello".into(),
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
                &content,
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
            let agent = agent.lock().await;
            let history = agent.messages().to_vec();
            let assigned = crate::session_accounts::account_infos_with_pins(
                agent.provider_handle().as_ref(),
                agent.account_pins(),
            )
            .into_iter()
            .find(|account| account.provider == "claude-code")
            .map(|account| Assigned {
                serving: account.label,
                home: account.home.and_then(|home| home.label),
                counted_as_user_choice: agent.user_selected_provider_model_after(0),
            });
            let calls = provider.calls.lock().unwrap().clone();
            let pin =
                provider.resolved_account_label(crate::provider::AccountProviderKind::ClaudeCode);
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
            (result, calls, pin, events, history, assigned)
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

/// Claude Code's own follow-up goes on on the next account at once, except
/// while the switch would end a background task of the spent account.
#[test]
fn a_limited_follow_up_goes_on_on_another_claude_code_account() {
    for (ids, before_limit, asked) in [
        (["cc-spent-h", "cc-ready-h"], BeforeLimit::FollowUp, 2),
        (["cc-spent-i", "cc-ready-i"], BeforeLimit::BusyFollowUp, 1),
    ] {
        let (result, calls, ..) =
            claude_code_spent_account_turn(ids, Default::default(), before_limit);
        assert_eq!(calls, ids[..asked], "{result:?}");
        assert_eq!(result.is_ok(), asked == 2);
    }
}

/// The backup answers, but the session stays assigned to the account the user
/// chose: a client that attaches later must not save the backup as the choice.
#[test]
fn auth_never_again_a_failover_keeps_the_assigned_account() {
    let (result, _, pin, _, _, assigned) = claude_code_spent_account_turn(
        ["cc-spent-j", "cc-ready-j"],
        Default::default(),
        BeforeLimit::Nothing,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(pin.as_deref(), Some("cc-ready-j"));
    let assigned = assigned.expect("a Claude Code account row");
    assert_eq!(assigned.serving.as_deref(), Some("cc-ready-j"));
    assert_eq!(assigned.home.as_deref(), Some("cc-spent-j"));
    assert!(!assigned.counted_as_user_choice);
}

/// Once the assigned account reset, the session goes back to it, but not while
/// the backup's CLI process still runs background work: leaving would end it.
#[tokio::test]
async fn a_reset_account_is_taken_back_only_when_the_backup_is_idle() {
    let provider = ClaudeCodeInstances {
        instance: Arc::new(StdMutex::new("backup".into())),
        ids: ["default", "backup"],
        spent: "none",
        before_limit: BeforeLimit::Nothing,
        calls: Default::default(),
        home: Default::default(),
        task: Arc::new(StdMutex::new(Some(running_task()))),
    };
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
    let mut session =
        crate::session::Session::create_with_id("session_cc_return_home".into(), None, None);
    let home = crate::provider::AccountPin::new("default", None);
    session.route_api_method = Some("claude-code:backup".into());
    session
        .account_failover_home
        .insert("claude-code".into(), home.clone());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider_dyn,
        registry,
        session,
        None,
    )));
    *provider.home.lock().unwrap() = Some(home);
    for _ in 0..2 {
        let (tx, _rx) = mpsc::unbounded_channel();
        process_message_with_server_failover(Arc::clone(&agent), "hello", vec![], None, tx, true)
            .await
            .unwrap();
        *provider.task.lock().unwrap() = None;
    }
    assert_eq!(*provider.calls.lock().unwrap(), ["backup", "default"]);
    let agent = agent.lock().await;
    assert_eq!(
        agent.session_for_split().route_api_method.as_deref(),
        Some("claude-code"),
        "a restart restores the account the session is back on"
    );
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
    let (result, calls, _, events, history, _) = claude_code_spent_account_turn(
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
