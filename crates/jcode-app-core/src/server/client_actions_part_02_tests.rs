// Purpose: Exercise busy, corrupt and missing parents, inherited environments, swarm activation and stale client IDs.
// Invariants: Never substitute a different live parent or hide corrupt storage, and attribute rename events to the agent.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// ├── crates/jcode-app-core/src/server/client_settings.rs
// ├── crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/instruction_sources.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]

#[tokio::test]
async fn split_busy_session_uses_persisted_state_without_waiting_for_agent() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let agent = new_split_test_agent().await;
    let mut busy = agent.lock().await;
    let mut parent = busy.session_for_split().clone();
    parent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "persisted request".into(),
            cache_control: None,
        }],
    );
    parent.save().expect("save pre-turn snapshot");
    busy.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "unsaved streaming output".into(),
            cache_control: None,
        }],
    );
    let (tx, mut rx) = mpsc::unbounded_channel();

    timeout(
        Duration::from_millis(100),
        handle_split(18, &parent.id, &agent, &tx, None),
    )
    .await
    .expect("split must not wait on the held streaming Agent lock");
    let child = split_response(&mut rx, 18);
    assert_eq!(child.messages.len(), parent.messages.len() + 1);
    assert_eq!(
        child.messages[0].content_preview(),
        parent.messages[0].content_preview()
    );
    assert!(
        !child
            .messages
            .iter()
            .any(|m| m.content_preview().contains("unsaved streaming output"))
    );
    assert!(
        child
            .messages
            .last()
            .unwrap()
            .content_preview()
            .contains("forked")
    );
    assert!(
        agent.try_lock().is_err(),
        "parent lock is still owned by the busy turn"
    );
    drop(busy);
}

#[tokio::test]
async fn split_busy_unsaved_session_returns_error_without_waiting() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let agent = new_split_test_agent().await;
    let busy = agent.lock().await;
    let parent_id = busy.session_id().to_owned();
    assert!(!crate::session::session_exists(&parent_id));
    let (tx, mut rx) = mpsc::unbounded_channel();
    timeout(
        Duration::from_millis(100),
        handle_split(19, &parent_id, &agent, &tx, None),
    )
    .await
    .expect("missing snapshot must not block a busy session");
    assert!(matches!(
        rx.try_recv(),
        Ok(ServerEvent::Error { id: 19, .. })
    ));
    assert!(rx.try_recv().is_err());
    drop(busy);
}

#[test]
fn split_missing_parent_never_uses_another_live_session() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let other = crate::session::Session::create(None, None);
    assert!(clone_split_session("session_missing_parent", Some(&other)).is_err());
}

#[test]
fn transfer_preserves_system_prompt_including_empty_override() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    for prompt in [None, Some(""), Some("custom system prompt")] {
        let mut parent = crate::session::Session::create(None, None);
        parent.system_prompt = prompt.map(str::to_string);
        parent.agent_profile = Some(crate::agent_profile::AgentProfile {
            name: "writer".into(),
            instructions: "transfer profile snapshot".into(),
            instruction_sources: vec![crate::instruction_sources::InstructionSourceSnapshot {
                id: "session:system_prompt".into(),
                kind: crate::instruction_sources::InstructionSourceKind::SessionSystemPrompt,
                label: "Stored session instructions (additive)".into(),
                path: None,
                content: "transfer extra snapshot".into(),
                priority: 2,
            }],
        });
        crate::todo::save_todos(
            &parent.id,
            &[crate::todo::TodoItem {
                id: "validate".into(),
                content: "Validate source build".into(),
                status: "pending".into(),
                requires_user_auth: None,
                waiting_reason: None,
                waiting_on: vec!["source-build".into()],
                ..Default::default()
            }],
        )
        .unwrap();
        let (child_id, _) = create_transfer_child_session(&parent.id, &parent, None)
            .expect("create transfer session");
        let child = crate::session::Session::load(&child_id).expect("load transfer session");
        assert_eq!(child.system_prompt, parent.system_prompt);
        assert_eq!(child.agent_profile, parent.agent_profile);
        let child_todos = crate::todo::load_todos(&child_id).unwrap();
        assert_eq!(child_todos.len(), 1);
        assert!(child_todos[0].waiting_on.is_empty());
        assert_eq!(
            crate::todo::load_todos(&parent.id).unwrap()[0].waiting_on,
            ["source-build"]
        );
    }
}

#[test]
fn split_corrupt_persisted_parent_is_not_hidden_by_live_fallback() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let mut parent = crate::session::Session::create(None, Some("persisted parent".into()));
    parent.save().expect("create snapshot");
    let path = crate::session::session_path(&parent.id).unwrap();
    std::fs::write(&path, b"invalid session JSON").unwrap();
    assert!(clone_split_session(&parent.id, Some(&parent)).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"invalid session JSON");
}

#[test]
fn split_and_transfer_inherit_independent_ephemeral_environment() {
    let _guard = crate::storage::lock_test_env();
    let _home = SplitTestHome::new();
    let mut parent = crate::session::Session::create(None, None);
    parent.save().unwrap();
    let original = HashMap::from([("LIFECYCLE_SECRET".into(), "private-test-value".into())]);
    crate::session_env::set_session_env(&parent.id, original.clone()).unwrap();
    let (split_id, _) = clone_split_session(&parent.id, Some(&parent)).unwrap();
    let (transfer_id, _) = create_transfer_child_session(&parent.id, &parent, None).unwrap();
    crate::session_env::set_session_env(&parent.id, HashMap::new()).unwrap();
    for child_id in [&split_id, &transfer_id] {
        assert_eq!(crate::session_env::session_env(child_id), original);
        let persisted =
            std::fs::read_to_string(crate::session::session_path(child_id).unwrap()).unwrap();
        assert!(!persisted.contains("LIFECYCLE_SECRET"));
        assert!(!persisted.contains("private-test-value"));
        crate::session_env::remove_session_env(child_id);
        let _loaded = crate::session::Session::load(child_id).unwrap();
        assert!(crate::session_env::session_env(child_id).is_empty());
    }
}

#[tokio::test]
async fn enabling_swarm_does_not_auto_elect_coordinator() {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let (member_event_tx, _member_event_rx) = mpsc::unbounded_channel();
    let now = Instant::now();
    let session_id = "session_test_swarm_toggle";
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        session_id.to_string(),
        crate::server::SwarmMember {
            session_id: session_id.to_string(),
            event_tx: member_event_tx,
            event_txs: HashMap::new(),
            working_dir: Some(PathBuf::from("/tmp/jcode-passive-swarm")),
            swarm_id: None,
            swarm_enabled: false,
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: Some("duck".to_string()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: now,
            last_status_change: now,
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
    )])));
    let swarms_by_id = Arc::new(RwLock::new(HashMap::<String, HashSet<String>>::new()));
    let swarm_coordinators = Arc::new(RwLock::new(HashMap::<String, String>::new()));
    let channel_subscriptions = Arc::new(RwLock::new(HashMap::<
        String,
        HashMap<String, HashSet<String>>,
    >::new()));
    let channel_subscriptions_by_session = Arc::new(RwLock::new(HashMap::<
        String,
        HashMap<String, HashSet<String>>,
    >::new()));
    let swarm_plans = Arc::new(RwLock::new(HashMap::new()));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();
    let mut swarm_enabled = false;

    handle_set_feature(
        42,
        FeatureToggle::Swarm,
        true,
        &agent,
        session_id,
        &Some("duck".to_string()),
        &mut swarm_enabled,
        &swarm_members,
        &swarms_by_id,
        &swarm_coordinators,
        &channel_subscriptions,
        &channel_subscriptions_by_session,
        &swarm_plans,
        &client_event_tx,
    )
    .await;

    assert!(swarm_enabled);
    assert!(swarm_coordinators.read().await.is_empty());
    assert_eq!(
        swarm_members
            .read()
            .await
            .get(session_id)
            .and_then(|member| member.swarm_id.clone()),
        // Root sessions own a session-scoped swarm rather than one derived
        // from the working directory (83dbc36dc).
        crate::server::util::swarm_id_for_session(session_id)
    );
    assert_eq!(
        swarm_members
            .read()
            .await
            .get(session_id)
            .map(|member| member.role.as_str()),
        Some("agent")
    );

    let events: Vec<_> = std::iter::from_fn(|| client_event_rx.try_recv().ok())
        .map(unwrap_test_turn_event)
        .collect();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ServerEvent::Done { id: 42 }))
    );
    assert!(events.iter().all(|event| {
        !matches!(
            event,
            ServerEvent::Notification { message, .. }
                if message == "You are the coordinator for this swarm."
        )
    }));
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn rename_session_event_uses_agent_session_id_even_when_client_id_is_stale() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider.clone()).await;
    let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
    let agent_session_id = agent.lock().await.session_id().to_string();
    let stale_client_session_id = "session_stale_client_id";
    let (member_event_tx, mut member_event_rx) = mpsc::unbounded_channel();
    let now = Instant::now();
    let swarm_members = Arc::new(RwLock::new(HashMap::from([(
        stale_client_session_id.to_string(),
        SwarmMember {
            session_id: stale_client_session_id.to_string(),
            event_tx: member_event_tx,
            event_txs: HashMap::new(),
            working_dir: None,
            swarm_id: None,
            swarm_enabled: false,
            status: "ready".to_string(),
            detail: None,
            task_label: None,
            friendly_name: Some("stale".to_string()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: now,
            last_status_change: now,
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
        },
    )])));
    let (client_event_tx, mut client_event_rx) = mpsc::unbounded_channel();

    handle_rename_session(
        99,
        Some("Release planning".to_string()),
        &agent,
        stale_client_session_id,
        &swarm_members,
        &client_event_tx,
    )
    .await;

    let rename_event = timeout(Duration::from_secs(2), member_event_rx.recv())
        .await
        .expect("rename event should arrive")
        .expect("member event channel should stay open");
    match rename_event {
        ServerEvent::SessionRenamed {
            session_id,
            title,
            display_title,
        } => {
            assert_eq!(session_id, agent_session_id);
            assert_eq!(title.as_deref(), Some("Release planning"));
            assert_eq!(display_title, "Release planning");
        }
        other => panic!("expected SessionRenamed, got {other:?}"),
    }

    let client_events: Vec<_> = std::iter::from_fn(|| client_event_rx.try_recv().ok())
        .map(unwrap_test_turn_event)
        .collect();
    assert!(
        client_events
            .iter()
            .any(|event| matches!(event, ServerEvent::Done { id } if *id == 99))
    );
    let loaded = crate::session::Session::load(&agent_session_id).expect("renamed session saved");
    assert_eq!(loaded.custom_title.as_deref(), Some("Release planning"));

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}
