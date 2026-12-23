// Purpose: Exercise context-limit notices, working-directory moves, response capabilities and observed account persistence.
// Invariants: Retain the first active session origin and refresh locked tools only for a relevant capability change.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests_additional_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[tokio::test]
async fn context_limit_recovery_announces_measured_token_counts() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeCompactionStreamProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    for idx in 0..40 {
        agent.add_message(
            if idx % 2 == 0 {
                Role::User
            } else {
                Role::Assistant
            },
            vec![ContentBlock::Text {
                text: format!("message {idx} {}", "x".repeat(4_000)),
                cache_control: None,
            }],
        );
    }

    let transcript = serde_json::to_value(&agent.session.messages).unwrap();
    agent.provider_session_id = Some("stale-resume".into());
    agent.session.provider_session_id = agent.provider_session_id.clone();
    assert!(!agent.try_auto_compact_after_context_limit("HTTP 429: token limit exceeded", &[]));
    assert!(
        !agent.try_auto_compact_after_context_limit("HTTP 413: body length limit exceeded", &[])
    );
    assert_eq!(agent.provider_session_id.as_deref(), Some("stale-resume"));
    assert!(agent.try_auto_compact_after_context_limit("context_length_exceeded", &[]));
    assert_eq!(
        serde_json::to_value(&agent.session.messages).unwrap(),
        transcript
    );
    assert!(agent.provider_session_id.is_none());
    assert!(agent.session.provider_session_id.is_none());
    match agent.take_recovery_compaction_event() {
        ServerEvent::Compaction {
            trigger,
            pre_tokens,
            post_tokens,
            tokens_saved,
            messages_dropped,
            ..
        } => {
            assert_eq!(trigger, "auto_recovery");
            let pre = pre_tokens.expect("recovery must report a pre-compaction count");
            let post = post_tokens.expect("recovery must report a post-compaction count");
            assert!(
                post < pre,
                "recovery should shrink the context ({pre} -> {post})"
            );
            assert_eq!(tokens_saved, Some(pre - post));
            assert!(messages_dropped.is_some_and(|count| count > 0));
        }
        other => panic!("expected compaction event, got {other:?}"),
    }
}

#[tokio::test]
async fn working_directory_moves_preserve_first_active_session_origin() {
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    agent.session.messages.clear();
    agent.session.working_dir = Some("/daemon".into());
    agent.set_working_dir("/projects/start");
    assert_eq!(
        agent.session.original_working_dir, None,
        "initial subscription is not a move"
    );
    agent.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "hello".into(),
            cache_control: None,
        }],
    );
    agent.set_working_dir("/projects/second");
    agent.set_working_dir_for_pending_context(Some("/projects/third".into()));
    assert_eq!(
        agent.session.original_working_dir.as_deref(),
        Some("/projects/start")
    );
    assert_eq!(agent.working_dir(), Some("/projects/third"));
    agent.set_working_dir("/projects/start");
    assert_eq!(
        agent.session.original_working_dir.as_deref(),
        Some("/projects/start")
    );
}

#[tokio::test]
async fn user_response_capability_updates_locked_tool_surface() {
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    assert!(
        !agent
            .tool_definitions()
            .await
            .iter()
            .any(|d| d.name == "user_response")
    );
    assert!(agent.locked_tools.is_some());
    assert!(!agent.tool_names().await.iter().any(|n| n == "applet"));
    agent.set_desktop_response_capability(true).await;
    assert!(agent.locked_tools.is_none());
    assert!(agent.tool_names().await.iter().any(|n| n == "applet"));
    assert!(
        agent
            .tool_definitions()
            .await
            .iter()
            .any(|d| d.name == "user_response")
    );
    agent.set_desktop_response_capability(true).await;
    assert!(
        agent.locked_tools.is_some(),
        "unchanged capability preserves the cache"
    );
    agent.set_desktop_response_capability(false).await;
    assert!(agent.locked_tools.is_none());
    assert!(!agent.tool_names().await.iter().any(|n| n == "applet"));
    assert!(
        !agent
            .tool_definitions()
            .await
            .iter()
            .any(|d| d.name == "user_response")
    );
}

#[tokio::test]
async fn saved_account_observed_binding_is_persisted() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let provider: Arc<dyn Provider> = Arc::new(BoundSavedAccountProvider);
    let mut agent = Agent::new(provider, Registry::empty());
    agent.session.route_api_method = None;
    agent.session.save_prepared().unwrap();
    agent.sync_bound_account_route();
    assert_eq!(
        agent.session.route_api_method.as_deref(),
        Some("openai-oauth@work")
    );
    let saved = crate::session::Session::load(&agent.session.id).unwrap();
    assert_eq!(saved.route_api_method.as_deref(), Some("openai-oauth@work"));
    assert_eq!(saved.provider_key.as_deref(), Some("openai-oauth"));
    agent.sync_bound_account_route();
    assert_eq!(agent.session.route_api_method, saved.route_api_method);
    crate::provider::clear_openai_provider_unavailability_for_account_label(Some("work"));
    crate::provider::clear_openai_provider_unavailability_for_account_label(Some("personal"));
    agent.record_failed_account_route("429 rate limit reached");
    assert!(
        crate::provider::provider_unavailability_detail_for_account_label("openai", Some("work"))
            .is_some()
    );
    assert!(
        crate::provider::provider_unavailability_detail_for_account_label(
            "openai",
            Some("personal")
        )
        .is_none()
    );
    crate::provider::clear_openai_provider_unavailability_for_account_label(Some("work"));
    // The persisted route follows the window's account: failover, return
    // home and /accounts switch move it, so a stale label must not block turns.
    agent.session.route_api_method = Some("openai-oauth@personal".to_string());
    agent.sync_bound_account_route();
    assert_eq!(
        agent.session.route_api_method.as_deref(),
        Some("openai-oauth@work")
    );
    assert!(agent.ensure_session_lease().is_ok());
}
