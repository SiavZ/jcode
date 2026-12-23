// Purpose: Exercise user and server turns, stale wakes and disabled server routing with a two-account provider.
// Invariants: Reuse the original request exactly once and keep the original failure when routing is disabled.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover/tests/message_turns.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/turn_failover/tests.rs
// ├── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn usage_limit_switches_pool_account_and_retries_same_turn() {
    let _guard = crate::storage::lock_test_env();
    // Serialize process-wide environment outside the asynchronous runtime.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let home = tempfile::tempdir().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", home.path());
            crate::config::Config::invalidate_cache();
            let pool = crate::auth::account_pool::AccountPool {
                members: vec!["anthropic-api".into(), "openai-api".into()],
                ..Default::default()
            };
            pool.save().unwrap();

            let provider = TwoAccountProvider {
                on_openai: Arc::new(StdMutex::new(false)),
                calls: Arc::new(StdMutex::new(Vec::new())),
            };
            let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
            let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
            let session = crate::session::Session::create_with_id(
                "session_server_failover".into(),
                None,
                None,
            );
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
            let calls = provider.calls.lock().unwrap().clone();
            let user_messages = agent
                .lock()
                .await
                .messages()
                .iter()
                .filter(|message| {
                    message.role == crate::message::Role::User
                        && message.content.iter().any(|block| {
                            matches!(block, crate::message::ContentBlock::Text { text, .. }
                                if text.contains("hello"))
                        })
                })
                .count();
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();

            assert!(
                result.is_ok(),
                "turn should succeed after failover: {result:?}"
            );
            assert_eq!(
                calls.iter().map(|(openai, _)| *openai).collect::<Vec<_>>(),
                vec![false, true],
                "one failed request on the source, one retry on the target"
            );
            assert_eq!(calls[0].1, calls[1].1, "retry must resend the same history");
            assert_eq!(user_messages, 1, "the user message must not be duplicated");
            assert!(events.iter().any(|event| matches!(
                event,
                ServerEvent::ModelChanged { model, error: None, .. } if model == "gpt-6.1-sol"
            )));
            assert!(events.iter().any(|event| matches!(
                event,
                ServerEvent::ConnectionPhase { phase } if phase.starts_with("retrying on")
            )));
        });
}

/// The provider can change after a forwarded wake's turn was claimed;
/// the check under the lock that runs the turn still ends it.
#[test]
fn stale_wake_ends_at_turn_execution() {
    let _guard = crate::storage::lock_test_env();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let home = tempfile::tempdir().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", home.path());
            let provider = TwoAccountProvider {
                on_openai: Arc::new(StdMutex::new(true)),
                calls: Arc::new(StdMutex::new(Vec::new())),
            };
            let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
            let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
            let agent = Arc::new(Mutex::new(Agent::new(provider_dyn, registry)));
            let before = agent.lock().await.messages().len();
            let (tx, _rx) = mpsc::unbounded_channel();
            let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
            let result = process_message_with_server_failover(
                Arc::clone(&agent),
                &wake,
                Vec::new(),
                None,
                tx,
                false,
            )
            .await;
            let calls = provider.calls.lock().unwrap().len();
            let messages = agent.lock().await.messages().len();
            let no_reply = agent.lock().await.last_turn_no_reply();
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            assert!(result.is_ok(), "{result:?}");
            assert_eq!(
                (calls, messages, no_reply),
                (0, before, true),
                "no model call, no wake row"
            );
        });
}

#[test]
fn server_initiated_turns_always_use_account_router() {
    let _guard = crate::storage::lock_test_env();
    // Serialize process-wide environment outside the asynchronous runtime.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let home = tempfile::tempdir().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", home.path());
            crate::config::Config::invalidate_cache();
            let pool = crate::auth::account_pool::AccountPool {
                members: vec!["anthropic-api".into(), "openai-api".into()],
                ..Default::default()
            };
            pool.save().unwrap();

            // A provider wake is no request another account can answer.
            let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
            let mut outcomes = Vec::new();
            for content in ["swarm task", wake.as_str()] {
                let provider = TwoAccountProvider {
                    on_openai: Arc::new(StdMutex::new(false)),
                    calls: Arc::new(StdMutex::new(Vec::new())),
                };
                let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
                let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
                let session = crate::session::Session::create_with_id(
                    "session_swarm_failover".into(),
                    None,
                    None,
                );
                let agent = Arc::new(Mutex::new(Agent::new_with_session(
                    provider_dyn,
                    registry,
                    session,
                    None,
                )));
                let (tx, _rx) = mpsc::unbounded_channel();
                let result = process_server_initiated_message(
                    Arc::clone(&agent),
                    content,
                    Vec::new(),
                    None,
                    tx,
                )
                .await;
                let calls = provider.calls.lock().unwrap().clone();
                outcomes.push((
                    result.is_ok(),
                    calls.iter().map(|(openai, _)| *openai).collect::<Vec<_>>(),
                ));
            }
            match prev_home {
                Some(value) => crate::env::set_var("JCODE_HOME", value),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();

            assert_eq!(
                outcomes,
                vec![(true, vec![false, true]), (false, vec![false])],
                "a worker turn fails over; a provider wake does not"
            );
        });
}

#[test]
fn disabled_clients_keep_the_original_error() {
    let _guard = crate::storage::lock_test_env();
    // Serialize process-wide environment outside the asynchronous runtime.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let provider = TwoAccountProvider {
                on_openai: Arc::new(StdMutex::new(false)),
                calls: Arc::new(StdMutex::new(Vec::new())),
            };
            let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
            let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
            let agent = Arc::new(Mutex::new(Agent::new(provider_dyn, registry)));
            let (tx, _rx) = mpsc::unbounded_channel();
            let result =
                process_message_with_server_failover(agent, "hello", Vec::new(), None, tx, false)
                    .await;
            assert!(result.is_err());
            assert_eq!(provider.calls.lock().unwrap().len(), 1);
        });
}
