// Purpose: Verify session tool policy registrations follow agent drop and clear, and Gmail tools are exposed by default but can be disabled.
// Invariants: Dropping an agent keeps its restrictive policy fail closed, a stale drop never removes a successor policy, and clear moves the registration.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/tool_policy.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn agent_drop_retains_its_restrictive_session_tool_policy() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let session = Session::create(None, None);
    let session_id = session.id.clone();
    let agent = Agent::new_with_session(
        provider,
        Registry::empty(),
        session,
        Some(HashSet::from(["bash".to_string()])),
    );

    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&session_id, "bash"),
        Some(true)
    );
    drop(agent);
    // Fail closed: the ownerless entry keeps restricting the session.
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&session_id, "bash"),
        Some(true)
    );
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&session_id, "read"),
        Some(false),
        "dropping the Agent must not lift its restriction"
    );
}

#[test]
fn stale_agent_drop_preserves_successor_session_tool_policy() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let first_session = Session::create(None, None);
    let session_id = first_session.id.clone();
    let first = Agent::new_with_session(
        provider.clone(),
        Registry::empty(),
        first_session,
        Some(HashSet::from(["bash".to_string()])),
    );
    let mut successor_session = Session::create(None, None);
    successor_session.id.clone_from(&session_id);
    let successor = Agent::new_with_session(
        provider,
        Registry::empty(),
        successor_session,
        Some(HashSet::from(["read".to_string()])),
    );

    let before = crate::tool::policy::session_tool_policy_revision_for_test(&session_id);
    drop(first);

    assert_eq!(
        crate::tool::policy::session_tool_policy_revision_for_test(&session_id),
        before,
        "a stale Agent must not touch its successor's registration"
    );
    // The successor attenuates the inherited grant: {bash} ∩ {read} is empty.
    for tool in ["read", "bash"] {
        assert_eq!(
            crate::tool::session_tool_policy_allows_tool_for_test(&session_id, tool),
            Some(false),
            "successor ceiling must be the attenuated intersection"
        );
    }
    drop(successor);
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&session_id, "read"),
        Some(false)
    );
}

#[test]
fn agent_clear_moves_tool_policy_registration_to_new_session() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let session = Session::create(None, None);
    let previous_session_id = session.id.clone();
    let mut agent = Agent::new_with_session(
        provider,
        Registry::empty(),
        session,
        Some(HashSet::from(["bash".to_string()])),
    );

    agent.clear();
    let new_session_id = agent.session.id.clone();

    assert_ne!(previous_session_id, new_session_id);
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&previous_session_id, "bash"),
        Some(true),
        "the former ID keeps its restriction after the move"
    );
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&previous_session_id, "read"),
        Some(false)
    );
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&new_session_id, "bash"),
        Some(true),
        "the new session must retain the Agent's configured policy"
    );
    drop(agent);
    assert_eq!(
        crate::tool::session_tool_policy_allows_tool_for_test(&new_session_id, "read"),
        Some(false)
    );
}

#[tokio::test]
async fn gmail_is_exposed_by_default_and_can_be_explicitly_disabled() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_tools = jcode_env::var_os("JCODE_TOOLS");
    let prev_disabled_tools = jcode_env::var_os("JCODE_DISABLED_TOOLS");
    let prev_tool_profile = jcode_env::var_os("JCODE_TOOL_PROFILE");
    let prev_disable_base_tools = jcode_env::var_os("JCODE_DISABLE_BASE_TOOLS");
    let temp_home = tempfile::TempDir::new().expect("temp home");

    crate::env::set_var("JCODE_HOME", temp_home.path());
    crate::env::remove_var("JCODE_TOOLS");
    crate::env::remove_var("JCODE_DISABLED_TOOLS");
    crate::env::remove_var("JCODE_TOOL_PROFILE");
    crate::env::remove_var("JCODE_DISABLE_BASE_TOOLS");
    crate::config::Config::invalidate_cache();

    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    let definitions = agent.tool_definitions().await;
    let tool_names = agent.tool_names().await;
    let tool_name = "gmail";

    assert!(
        tool_names.iter().any(|name| name == "jcode_docs"),
        "jcode_docs must be model-visible in regular sessions"
    );
    assert!(
        !tool_names.iter().any(|name| name == "selfdev"),
        "selfdev must not be model-visible in regular sessions"
    );

    assert!(
        definitions
            .iter()
            .any(|definition| definition.name == tool_name),
        "{tool_name} must be sent in model-visible tool definitions by default"
    );
    assert!(
        tool_names.iter().any(|name| name == tool_name),
        "{tool_name} must be listed as model-visible by default"
    );
    agent
        .validate_tool_allowed(tool_name)
        .expect("gmail must be executable by default");

    agent
        .validate_tool_allowed("jcode_docs")
        .expect("jcode_docs must be executable in regular sessions");
    agent.set_canary("docs-tool-regression");
    let definitions = agent.tool_definitions().await;
    assert!(definitions.iter().any(|tool| tool.name == "selfdev"));
    assert!(
        !definitions.iter().any(|tool| tool.name == "jcode_docs"),
        "jcode_docs must not be model-visible in self-dev sessions"
    );
    assert!(
        !agent
            .tool_definitions()
            .await
            .iter()
            .any(|tool| tool.name == "jcode_docs"),
        "cached provider definitions must also exclude bundled docs"
    );
    assert!(
        !agent
            .tool_names()
            .await
            .iter()
            .any(|name| name == "jcode_docs"),
        "debug tool introspection must agree with provider definitions"
    );
    assert!(
        agent
            .execute_tool("jcode_docs", serde_json::json!({"action": "list"}))
            .await
            .is_err(),
        "direct execution must reject bundled docs in self-dev mode"
    );
    assert!(
        agent
            .validate_tool_allowed("jcode_docs")
            .expect_err("jcode_docs must not be executable in self-dev sessions")
            .to_string()
            .contains("disabled in self-development mode")
    );
    agent.session.is_canary = false;
    agent.unlock_tools();
    assert!(
        agent
            .tool_definitions()
            .await
            .iter()
            .any(|tool| tool.name == "jcode_docs"),
        "jcode_docs must remain available after leaving self-dev mode"
    );
    agent
        .validate_tool_allowed("jcode_docs")
        .expect("jcode_docs must be executable again outside self-dev mode");

    crate::env::set_var("JCODE_DISABLED_TOOLS", tool_name);
    crate::config::Config::invalidate_cache();

    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    let definitions = agent.tool_definitions().await;
    let tool_names = agent.tool_names().await;

    assert!(
        !definitions
            .iter()
            .any(|definition| definition.name == tool_name),
        "explicitly disabled {tool_name} must not be sent in model-visible tool definitions"
    );
    assert!(
        !tool_names.iter().any(|name| name == tool_name),
        "explicitly disabled {tool_name} must not be listed as model-visible"
    );
    let err = agent
        .validate_tool_allowed(tool_name)
        .expect_err("explicitly disabled gmail must not be executable");
    assert!(err.to_string().contains("disabled"));

    if let Some(previous) = prev_home {
        crate::env::set_var("JCODE_HOME", previous);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    if let Some(previous) = prev_tools {
        crate::env::set_var("JCODE_TOOLS", previous);
    } else {
        crate::env::remove_var("JCODE_TOOLS");
    }
    if let Some(previous) = prev_disabled_tools {
        crate::env::set_var("JCODE_DISABLED_TOOLS", previous);
    } else {
        crate::env::remove_var("JCODE_DISABLED_TOOLS");
    }
    if let Some(previous) = prev_tool_profile {
        crate::env::set_var("JCODE_TOOL_PROFILE", previous);
    } else {
        crate::env::remove_var("JCODE_TOOL_PROFILE");
    }
    if let Some(previous) = prev_disable_base_tools {
        crate::env::set_var("JCODE_DISABLE_BASE_TOOLS", previous);
    } else {
        crate::env::remove_var("JCODE_DISABLE_BASE_TOOLS");
    }
    crate::config::Config::invalidate_cache();
}
