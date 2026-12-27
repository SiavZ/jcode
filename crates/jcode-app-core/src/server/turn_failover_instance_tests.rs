// Purpose: Recheck prepared CLI targets against stored credentials, instance identity and current route selection.
// Invariants: Reject mismatched or unavailable mappings and retain provider session state only for the same account.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover_instance_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/provider_control/routes.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/claude_code.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/refresh_state.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn prepared_claude_code_switch_rechecks_identity_pool_and_saved_credentials() {
    for case in [
        "source_excluded",
        "target_excluded",
        "target_removed",
        "wrong_instance",
        "wrong_runtime",
        "wrong_model",
        "missing_selection",
        "wrong_default",
        "default_changed",
        "mapped_rejected",
        "mapped_missing",
        "mapped_live_rejected",
        "mapped_refreshable",
        "default_ready",
        "target_exhausted",
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let mapped = case.starts_with("mapped_");
        let mut config = crate::config::Config::load();
        config.provider.cross_provider_failover =
            crate::config::CrossProviderFailoverMode::Countdown;
        config.provider.claude_code.default_instance = if case.starts_with("default_") {
            "cc-recheck-target".into()
        } else {
            "default".into()
        };
        config.provider.claude_code.instances =
            ["default", "cc-recheck-source", "cc-recheck-target"]
                .into_iter()
                .map(|id| crate::config::ClaudeCodeInstanceConfig {
                    id: id.into(),
                    jcode_account: (mapped && id == "cc-recheck-target")
                        .then(|| "claude-otter".into()),
                    ..Default::default()
                })
                .collect();
        config.save().unwrap();
        if mapped {
            crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
                record_id: None,
                label: "claude-otter".into(),
                access: "prepared-account-access".into(),
                refresh: "prepared-account-refresh".into(),
                expires: i64::MAX,
                email: None,
                subscription_type: Some("max".into()),
                scopes: vec![],
            })
            .unwrap();
        }
        let provider = ClaudeCodeInstances {
            home: Default::default(),
            task: Default::default(),
            instance: Arc::new(StdMutex::new("cc-recheck-source".into())),
            ids: ["cc-recheck-source", "cc-recheck-target"],
            spent: "cc-recheck-source",
            before_limit: BeforeLimit::Nothing,
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
        let mut target =
            pick_failover_target(&agent, "429 rate limit exceeded", &mut HashSet::new())
                .expect(case);
        let mut pool = crate::auth::account_pool::AccountPool::load();
        match case {
            "source_excluded" => pool.excluded.push("claude-code:cc-recheck-source".into()),
            "target_excluded" => pool.excluded.push("claude-code:cc-recheck-target".into()),
            "target_removed" => {
                config
                    .provider
                    .claude_code
                    .instances
                    .retain(|i| i.id != "cc-recheck-target");
                config.save().unwrap();
            }
            "default_changed" => {
                config.provider.claude_code.default_instance = "cc-recheck-source".into();
                config.save().unwrap();
            }
            "missing_selection" => target.selection = None,
            "wrong_runtime" => {
                target.selection.as_mut().unwrap().runtime_key =
                    jcode_provider_core::RuntimeKey::OpenAIOAuth
            }
            "wrong_model" => target.selection.as_mut().unwrap().model = "unadvertised-model".into(),
            "wrong_instance" | "wrong_default" => {
                let selection = target.selection.as_mut().unwrap();
                let id = (case == "wrong_instance").then(|| "unconfigured-instance".to_owned());
                selection.api_method = jcode_provider_core::claude_code_api_method(id.as_deref());
                selection.runtime_key =
                    jcode_provider_core::RuntimeKey::ClaudeCode { instance: id };
            }
            "mapped_rejected"
            | "mapped_missing"
            | "mapped_live_rejected"
            | "mapped_refreshable" => {
                let mut auth = crate::auth::claude::load_auth_file().unwrap();
                if case == "mapped_missing" {
                    auth.anthropic_accounts.clear();
                } else {
                    let account = &mut auth.anthropic_accounts[0];
                    if case != "mapped_live_rejected" {
                        account.expires = 1;
                    }
                    if case != "mapped_refreshable" {
                        account.refresh = "prepared-permanently-rejected-refresh".into();
                        crate::auth::refresh_state::record_permanent_rejection(
                            "claude",
                            &account.refresh,
                            "invalid_grant",
                        )
                        .unwrap();
                    }
                }
                crate::auth::claude::save_auth_file(&auth).unwrap();
            }
            "target_exhausted" => {
                let next = crate::provider::claude_code_failover_instances(
                    "cc-recheck-target",
                    "weekly limit reached [account-usage-limit resets_at=4102444800]",
                    Some(true),
                );
                assert!(!next.iter().any(|id| id == "cc-recheck-target"));
            }
            "default_ready" => {}
            _ => unreachable!(),
        }
        pool.save().unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let result = apply_failover_target(&mut agent, &target, 1, &tx);
        if matches!(
            case,
            "mapped_live_rejected" | "mapped_refreshable" | "default_ready"
        ) {
            result.unwrap_or_else(|error| panic!("{case}: {error}"));
            assert_eq!(
                provider.instance.lock().unwrap().as_str(),
                "cc-recheck-target",
                "{case}"
            );
        } else {
            assert!(result.is_err(), "{case}");
            assert_eq!(
                provider.instance.lock().unwrap().as_str(),
                "cc-recheck-source",
                "{case}"
            );
            assert!(
                rx.try_recv().is_err(),
                "{case}: no rollback or model change may be published"
            );
        }
        assert!(
            provider.calls.lock().unwrap().is_empty(),
            "{case}: preparing never runs tools or inference"
        );
    }
}

#[tokio::test]
async fn auth_never_again_reapplying_claude_route_preserves_only_the_same_session() {
    for (instance, model, expected) in [
        ("first", "claude-opus-5-5", Some("native-session")),
        ("second", "claude-opus-5-5", None),
        ("first", "claude-sonnet-5-5", Some("native-session")),
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = ClaudeCodeInstances {
            home: Default::default(),
            task: Default::default(),
            instance: Arc::new(StdMutex::new("first".into())),
            ids: ["first", "second"],
            spent: "second",
            before_limit: BeforeLimit::Nothing,
            calls: Arc::new(StdMutex::new(Vec::new())),
        };
        let mut saved =
            crate::session::Session::create_with_id("session_acp_reapply".into(), None, None);
        saved.model = Some("claude-opus-5-5".into());
        saved.route_api_method = Some("claude-code:first".into());
        saved.provider_key = saved.route_api_method.clone();
        saved.provider_session_id = Some("native-session".into());
        saved.save_prepared().unwrap();

        let mut agent = Agent::new(Arc::new(provider), crate::tool::Registry::empty());
        agent.restore_session(&saved.id).unwrap();
        let agent = Arc::new(Mutex::new(agent));
        let (tx, mut rx) = mpsc::unbounded_channel();

        let selection = RouteSelection {
            model: model.into(),
            runtime_key: jcode_provider_core::RuntimeKey::ClaudeCode {
                instance: Some(instance.into()),
            },
            api_method: format!("claude-code:{instance}"),
            provider_label: "Claude Code".into(),
            detail: String::new(),
        };
        crate::server::provider_control::handle_set_route(1, selection, false, &agent, &tx).await;
        assert!(matches!(
            rx.try_recv().unwrap(),
            ServerEvent::ModelChanged { error: None, .. }
        ));
        assert_eq!(
            agent
                .lock()
                .await
                .session_for_history()
                .provider_session_id
                .as_deref(),
            expected,
            "{instance} {model}"
        );
    }
}

/// Park the limited follow-up as a live session does, and end the background
/// task of the spent account's process while it waits.
pub(super) async fn park_until_task_ends(
    agent: &Arc<Mutex<Agent>>,
    provider: &ClaudeCodeInstances,
    error: anyhow::Error,
    tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    use crate::server::usage_limit_resume::{self, ResumeOutcome};
    let held = Arc::clone(agent).lock_owned().await;
    let lease = held.claim_server_turn()?;
    let session_id = held.session_id().to_string();
    let swarm = crate::server::live_turn::LiveTurnSwarmContext::new(
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &tokio::sync::broadcast::channel(8).0,
    );
    let task = Arc::clone(&provider.task);
    let calls = Arc::clone(&provider.calls);
    let ends = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        assert_eq!(
            calls.lock().unwrap().len(),
            1,
            "it stays while the task runs"
        );
        *task.lock().unwrap() = None;
    });
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        usage_limit_resume::resume_turn_after_usage_limit_with_publication(
            Arc::clone(agent),
            Some(held),
            &session_id,
            error,
            None,
            &tx,
            &swarm,
            &usage_limit_resume::no_wait_hook,
            None,
            Some(&lease),
        ),
    )
    .await;
    ends.await?;
    match outcome {
        Ok(ResumeOutcome::Completed { .. }) => Ok(()),
        Ok(_) => anyhow::bail!("the parked follow-up did not complete"),
        Err(_) => anyhow::bail!("the parked follow-up still waits for the reset"),
    }
}

/// A follow-up that stayed for a background task moves once that task ended.
/// The spent account is asked first, so what its process does is not cut off.
#[test]
fn a_parked_follow_up_moves_when_the_background_task_ends() {
    for (ids, after_prompt) in [
        (["cc-spent-h", "cc-ready-h"], false),
        (["cc-spent-l", "cc-ready-l"], true),
    ] {
        let parked = BeforeLimit::ParkedFollowUp { after_prompt };
        let (result, calls, pin, ..) =
            claude_code_spent_account_turn(ids, Default::default(), parked);
        assert_eq!(calls, [ids[0], ids[0], ids[1]], "{result:?}");
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(pin.as_deref(), Some(ids[1]));
    }
}

/// Looking for another account asks nothing of the spent one, so it says
/// nothing new about its limit. The refusal marks it, also while the follow-up
/// stays for a background task, and that mark ends with the reset it named.
#[tokio::test]
async fn looking_for_another_account_marks_nothing_as_spent() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let ids = ["cc-look-spent", "cc-look-full"];
    let mut config = crate::config::Config::load();
    config.provider.cross_provider_failover = crate::config::CrossProviderFailoverMode::Countdown;
    config.provider.claude_code.instances = ["default", ids[0], ids[1]]
        .map(|id| crate::config::ClaudeCodeInstanceConfig {
            id: id.into(),
            ..Default::default()
        })
        .into();
    config.save().unwrap();
    let limit = |at: i64| format!("weekly limit reached [account-usage-limit resets_at={at}]");
    let others =
        |reason: &str| crate::provider::claude_code_failover_instances(ids[1], reason, Some(true));
    // The other account has no room, so every look finds nothing.
    let spent = || !others("").iter().any(|id| id == ids[0]);
    others(&limit(4102444800));
    assert!(!spent());

    let provider = ClaudeCodeInstances {
        home: Default::default(),
        task: Arc::new(StdMutex::new(Some(running_task()))),
        instance: Arc::new(StdMutex::new(ids[0].into())),
        ids,
        spent: ids[0],
        before_limit: BeforeLimit::BusyFollowUp,
        calls: Default::default(),
    };
    let mut session = crate::session::Session::create(None, None);
    session.add_message(
        crate::message::Role::User,
        vec![crate::message::ContentBlock::Text {
            text: format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE),
            cache_control: None,
        }],
    );
    let (calls, task) = (Arc::clone(&provider.calls), Arc::clone(&provider.task));
    let registry = crate::tool::Registry::empty();
    let agent = Agent::new_with_session(Arc::new(provider), registry, session, None);
    let agent = Arc::new(Mutex::new(agent));

    let resets_at = chrono::Utc::now().timestamp() + 5;
    let mut held = agent.lock().await;
    let lease = held.claim_server_turn().unwrap();
    let error = retry_turn_with_server_failover(
        &mut held,
        &lease,
        Err(anyhow::anyhow!(limit(resets_at))),
        None,
        mpsc::unbounded_channel().0,
    )
    .await
    .expect_err("it stays for the task");
    drop(held);
    let marked = spent();

    let file = crate::storage::jcode_dir().unwrap();
    let marks = || std::fs::read(file.join("account_exhaustion.json")).unwrap();
    let saved = marks();
    let looks = wait_until_follow_up_can_move(&agent, &error, Some(&lease));
    tokio::pin!(looks);
    let second = std::time::Duration::from_secs(1);
    // The first look finds the task running, the later ones find it ended.
    assert!(tokio::time::timeout(second / 2, &mut looks).await.is_err());
    *task.lock().unwrap() = None;
    assert!(tokio::time::timeout(second * 2, &mut looks).await.is_err());
    let rewritten = marks() != saved;
    assert!(tokio::time::timeout(second * 5, &mut looks).await.is_err());
    assert!(chrono::Utc::now().timestamp() > resets_at);
    assert_eq!(
        (marked, rewritten, spent()),
        (true, false, false),
        "(marked by the refusal, marked again by a look, spent after its reset)"
    );
    assert!(calls.lock().unwrap().is_empty());
}

/// The refused follow-up stayed for a background task that ends before the wait
/// first looks. It still moves to the ready account. One that did not stay for
/// work is left to the reset, or the wait would only wake it in a loop.
#[tokio::test]
async fn a_task_that_ends_before_the_wait_looks_still_frees_the_follow_up() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let ids = ["cc-gap-spent", "cc-gap-ready"];
    let mut config = crate::config::Config::load();
    config.provider.cross_provider_failover = crate::config::CrossProviderFailoverMode::Countdown;
    config.provider.claude_code.instances = ["default", ids[0], ids[1]]
        .map(|id| crate::config::ClaudeCodeInstanceConfig {
            id: id.into(),
            ..Default::default()
        })
        .into();
    config.save().unwrap();
    for stayed in [true, false] {
        let task = Arc::new(StdMutex::new(Some(running_task())));
        let provider = ClaudeCodeInstances {
            home: Default::default(),
            task: Arc::clone(&task),
            instance: Arc::new(StdMutex::new(ids[0].into())),
            ids,
            spent: ids[0],
            before_limit: BeforeLimit::BusyFollowUp,
            calls: Default::default(),
        };
        let mut session = crate::session::Session::create(None, None);
        let text = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
        let wake = crate::message::ContentBlock::Text {
            text,
            cache_control: None,
        };
        session.add_message(crate::message::Role::User, vec![wake]);
        let registry = crate::tool::Registry::empty();
        let agent = Agent::new_with_session(Arc::new(provider), registry, session, None);
        let agent = Arc::new(Mutex::new(agent));
        let mut held = agent.lock().await;
        let lease = held.claim_server_turn().unwrap();
        let limit = "weekly limit reached [account-usage-limit resets_at=4102444800]";
        let mut error = anyhow::anyhow!(limit);
        if stayed {
            let events = mpsc::unbounded_channel().0;
            error = retry_turn_with_server_failover(&mut held, &lease, Err(error), None, events)
                .await
                .expect_err("it stays for the task");
        }
        drop(held);
        *task.lock().unwrap() = None;
        let looks = wait_until_follow_up_can_move(&agent, &error, Some(&lease));
        let moved = tokio::time::timeout(std::time::Duration::from_secs(4), looks).await;
        assert_eq!(moved.is_ok(), stayed, "stayed for the task: {stayed}");
    }
}
