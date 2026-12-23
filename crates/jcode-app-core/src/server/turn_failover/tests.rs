// Purpose: Exercise quota classification, pool membership, alias deduplication and window switching consent.
// Invariants: Reject stale or excluded routes before mutation and preserve ordinary errors without switching.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/claude_code.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests/message_turns.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn usage_limits_and_router_prompts_want_failover() {
    for marker in [
        jcode_tool_types::UnknownToolOutcome::MARKER,
        crate::network_retry::INFERENCE_NO_REPLAY,
        "hosted turn outcome unknown:",
        crate::network_retry::HOSTED_NO_REPLAY,
        crate::network_retry::HOSTED_RETRIES_EXHAUSTED,
    ] {
        assert!(!error_wants_failover(&format!(
            "{marker} HTTP 429 Too Many Requests"
        )));
    }
    assert!(error_wants_failover(
        "The usage limit has been reached (usage_limit_reached)"
    ));
    assert!(error_wants_failover("HTTP 429 Too Many Requests"));
    assert!(!error_wants_failover(
        "OpenAI API error 403 Forbidden: Unable to verify model access right now. Please retry."
    ));
    let prompt = jcode_provider_core::ProviderFailoverPrompt {
        from_provider: "openai".into(),
        from_label: "OpenAI (a)".into(),
        to_provider: "openai".into(),
        to_label: "OpenAI (b)".into(),
        target_route: Some("openai-oauth@b:gpt-6.1-sol".into()),
        reason: "usage limit".into(),
        estimated_input_chars: 0,
        estimated_input_tokens: 0,
    };
    assert!(error_wants_failover(&prompt.to_error_message()));
}

use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::{EventStream, ModelRoute, Provider};
use async_trait::async_trait;
use std::sync::Mutex as StdMutex;

/// Fails with a usage limit while on the Anthropic API key, succeeds once
/// the route switches to the OpenAI API key.
#[derive(Clone)]
struct TwoAccountProvider {
    on_openai: Arc<StdMutex<bool>>,
    calls: Arc<StdMutex<Vec<(bool, usize)>>>,
}

#[async_trait]
impl Provider for TwoAccountProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> anyhow::Result<EventStream> {
        let on_openai = *self.on_openai.lock().unwrap();
        self.calls.lock().unwrap().push((on_openai, messages.len()));
        if !on_openai {
            anyhow::bail!("HTTP 429: usage_limit_reached for this account");
        }
        let events = vec![
            Ok(StreamEvent::TextDelta("answered on backup".into())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ];
        Ok(Box::pin(futures::stream::iter(events)))
    }
    fn name(&self) -> &str {
        if *self.on_openai.lock().unwrap() {
            "OpenAI"
        } else {
            "Claude"
        }
    }
    fn model(&self) -> String {
        if *self.on_openai.lock().unwrap() {
            "gpt-6.1-sol".into()
        } else {
            "claude-opus-5-5".into()
        }
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::ApiKey)
    }
    fn set_model(&self, model: &str) -> anyhow::Result<()> {
        *self.on_openai.lock().unwrap() = model.starts_with("openai-api:");
        Ok(())
    }
    fn model_routes(&self) -> Vec<ModelRoute> {
        vec![ModelRoute {
            catalog_metadata: Default::default(),
            model: "gpt-6.1-sol".into(),
            provider: "OpenAI".into(),
            api_method: "openai-api".into(),
            available: true,
            detail: String::new(),
            cheapness: None,
            usage: None,
        }]
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn prompt_cannot_reselect_an_unpinned_api_key_via_an_alias() -> anyhow::Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    // A previous native turn test can leave an in-memory cooldown.
    crate::provider::clear_provider_unavailable_for_account("anthropic-api");
    crate::auth::account_pool::AccountPool {
        members: vec!["anthropic-api".into(), "openai-api".into()],
        ..Default::default()
    }
    .save()?;
    let provider = TwoAccountProvider {
        on_openai: Arc::default(),
        calls: Arc::default(),
    };
    let alias = "claude-api:claude-opus-5-5";
    let prompt = jcode_provider_core::ProviderFailoverPrompt {
        from_provider: "claude".into(),
        from_label: "Anthropic API".into(),
        to_provider: "claude".into(),
        to_label: "Claude API".into(),
        target_route: Some(alias.into()),
        reason: "usage limit".into(),
        estimated_input_chars: 0,
        estimated_input_tokens: 0,
    };
    for saved_method in [None, Some("openai-api")] {
        let mut session = crate::session::Session::create(None, None);
        session.route_api_method = saved_method.map(str::to_owned);
        let agent = Agent::new_with_session(
            Arc::new(provider.clone()),
            crate::tool::Registry::empty(),
            session,
            None,
        );
        assert_eq!(agent.session_route_api_method().as_deref(), saved_method);
        assert!(automatic_target_allowed(&agent, alias));
        let target = pick_failover_target(&agent, &prompt.to_error_message(), &mut HashSet::new())
            .expect("the OpenAI key is still fresh");
        assert_eq!(target.spec, "openai-api:gpt-6.1-sol");
    }
    Ok(())
}

#[test]
fn applying_failover_rechecks_source_membership_before_switching() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut pool = crate::auth::account_pool::AccountPool {
        members: vec!["anthropic-api".into(), "openai-api".into()],
        ..Default::default()
    };
    pool.save().unwrap();
    let provider = TwoAccountProvider {
        on_openai: Arc::new(StdMutex::new(false)),
        calls: Arc::new(StdMutex::new(Vec::new())),
    };
    let mut agent = Agent::new_with_session(
        Arc::new(provider.clone()),
        crate::tool::Registry::empty(),
        crate::session::Session::create(None, None),
        None,
    );
    let target = pick_failover_target(&agent, "HTTP 429 Too Many Requests", &mut HashSet::new())
        .expect("both accounts are initially enrolled");
    pool.excluded.push("anthropic-api".into());
    pool.save().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let error = apply_failover_target(&mut agent, &target, 1, &tx).unwrap_err();
    assert!(error.to_string().contains("source account"));
    assert!(!*provider.on_openai.lock().unwrap());
    assert!(
        rx.try_recv().is_err(),
        "a canceled switch emits no model change"
    );
}

/// A window that turned same-provider account failover off never moves
/// to another account of the same provider automatically, even when the
/// provider router names that exact target.
#[test]
fn window_policy_off_blocks_same_provider_server_failover() {
    let _guard = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let home = tempfile::tempdir().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", home.path());
            crate::config::Config::invalidate_cache();
            crate::auth::account_pool::AccountPool {
                members: vec!["anthropic-api".into(), "openai-api".into()],
                ..Default::default()
            }
            .save()
            .unwrap();
            let provider_dyn: Arc<dyn Provider> = Arc::new(TwoAccountProvider {
                on_openai: Arc::new(StdMutex::new(true)),
                calls: Arc::new(StdMutex::new(Vec::new())),
            });
            let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
            let mut session =
                crate::session::Session::create_with_id("session_policy".into(), None, None);
            session.account_failover = Some(false);
            let mut agent = Agent::new_with_session(provider_dyn, registry, session, None);
            let same = "openai-api:gpt-5.4";
            let prompt = |target: &str| {
                jcode_provider_core::ProviderFailoverPrompt {
                    from_provider: "openai".into(),
                    from_label: "OpenAI API key".into(),
                    to_provider: "openai".into(),
                    to_label: "OpenAI".into(),
                    target_route: Some(target.into()),
                    reason: "usage limit".into(),
                    estimated_input_chars: 0,
                    estimated_input_tokens: 0,
                }
                .to_error_message()
            };
            // The named same-provider target is skipped. (Cross-provider
            // targets keep their own consent; see the jcode-base test.)
            let blocked =
                pick_failover_target(&agent, &prompt(same), &mut HashSet::new()).map(|t| t.spec);
            let policy_blocked = !window_allows_failover_to(&agent, same);
            let (tx, _rx) = mpsc::unbounded_channel();
            let forced = apply_failover_target(
                &mut agent,
                &FailoverTarget {
                    selection: None,
                    spec: same.into(),
                    label: "OpenAI".into(),
                },
                1,
                &tx,
            );
            agent.set_account_failover(Some(true)).unwrap();
            // The picker also skips the failing source account (openai-api here),
            // so check the window policy itself once consent is back on.
            let allowed = window_allows_failover_to(&agent, same);
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();

            assert_eq!(blocked, None);
            assert!(policy_blocked, "the window policy itself blocks the switch");
            assert!(forced.is_err(), "apply rechecks the window policy");
            assert!(allowed, "consent re-enables same-provider failover");
        });
}

#[test]
fn prepared_switch_rechecks_source_membership_before_mutation() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    crate::config::Config::invalidate_cache();
    let provider = TwoAccountProvider {
        on_openai: Arc::new(StdMutex::new(false)),
        calls: Arc::new(StdMutex::new(Vec::new())),
    };
    let mut agent = Agent::new(Arc::new(provider.clone()), crate::tool::Registry::empty());
    // This could have been prepared while both accounts were enrolled.
    let target = FailoverTarget {
        selection: None,
        spec: "openai-api:gpt-6.1-sol".into(),
        label: "backup".into(),
    };
    crate::auth::account_pool::AccountPool {
        members: vec!["anthropic-api".into(), "openai-api".into()],
        excluded: vec!["anthropic-api".into()],
        ..Default::default()
    }
    .save()
    .unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let error = apply_failover_target(&mut agent, &target, 1, &tx).unwrap_err();
    assert!(error.to_string().contains("source account"), "{error}");
    assert!(!*provider.on_openai.lock().unwrap());
    assert!(rx.try_recv().is_err(), "no model change may be published");
    crate::config::Config::invalidate_cache();
}

#[test]
fn context_and_generic_errors_do_not_switch_accounts() {
    // Context overflows are handled by compaction, not account switching.
    assert!(!error_wants_failover("context length exceeded"));
    assert!(!error_wants_failover("stream closed unexpectedly"));
}

mod claude_code;
mod message_turns;
