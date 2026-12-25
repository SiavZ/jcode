// Purpose: Verify rewind failures, concurrent compaction and queued human steering leave the gate, summaries and file edits in a consistent state.
// Invariants: A failed rewind reset keeps the gate closed, rewind waits for the compaction lock and drops the future summary, and prior edits survive steering boundaries.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/rewind/recovery.rs
// ├── crates/jcode-app-core/src/agent_tests/rewind.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/file_history.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[tokio::test]
async fn rewind_reset_failure_keeps_gate_closed_on_next_turn() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            match self.0.take() {
                Some(home) => crate::env::set_var("JCODE_HOME", home),
                None => crate::env::remove_var("JCODE_HOME"),
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let mut agent = Agent::new(Arc::new(FailingConversationReset), Registry::empty());
    let checkpoint = agent
        .session
        .create_rewind_checkpoint("removed future")
        .unwrap();
    let retained_ids: Vec<_> = agent
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect();
    let input_id = agent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "removed future".into(),
            cache_control: None,
        }],
    );
    agent
        .session
        .bind_rewind_checkpoint(&checkpoint.id, &input_id)
        .unwrap();
    agent.session.save().unwrap();
    let error = agent
        .rewind_checkpoint(
            &checkpoint.id,
            jcode_session_types::RewindMode::ConversationOnly,
        )
        .await
        .unwrap_err();
    assert!(error.contains("reset unavailable"));
    assert!(agent.provider_conversation_reset_pending);
    assert_eq!(
        agent
            .session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        retained_ids
    );
    let error = agent.run_turn(false).await.unwrap_err();
    assert!(error.to_string().contains("reset unavailable"));
    assert!(agent.provider_conversation_reset_pending);
}

#[tokio::test]
async fn rewind_waits_for_compaction_lock_and_discards_future_summary() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            if let Some(home) = self.0.take() {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    let checkpoint = agent
        .session
        .create_rewind_checkpoint("discard me")
        .unwrap();
    let retained_message_count = checkpoint.message_index;
    let retained_ids: Vec<_> = agent
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect();
    let input_id = agent.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "discard me".into(),
            cache_control: None,
        }],
    );
    agent
        .session
        .bind_rewind_checkpoint(&checkpoint.id, &input_id)
        .unwrap();
    agent.session.save().unwrap();
    let state = crate::session::StoredCompactionState {
        summary_text: "future summary must disappear".into(),
        openai_encrypted_content: Some("future native reasoning".into()),
        covers_up_to_turn: 1,
        original_turn_count: 1,
        compacted_count: 1,
    };
    let compaction = agent.registry.compaction();
    compaction
        .write()
        .await
        .restore_persisted_stored_state_with(&state, &agent.session.messages);
    agent.session.compaction = Some(state.into());
    let reader = compaction.read().await;
    assert!(reader.persisted_state().is_some());
    let mut rewind = Box::pin(agent.rewind_checkpoint(
        &checkpoint.id,
        jcode_session_types::RewindMode::ConversationOnly,
    ));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), &mut rewind)
            .await
            .is_err(),
        "rewind must await the held compaction reader rather than skip reset"
    );
    assert!(reader.persisted_state().is_some());
    drop(rewind);
    assert!(
        agent.provider_conversation_reset_pending,
        "aborting at the manager lock must preserve the retry gate"
    );
    assert_eq!(
        agent.session.messages.len(),
        retained_message_count,
        "durable conversation rewind already committed"
    );
    assert_eq!(
        agent
            .session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        retained_ids
    );
    drop(reader);
    agent.ensure_provider_conversation_reset().await.unwrap();
    assert!(!agent.provider_conversation_reset_pending);
    assert!(compaction.read().await.persisted_state().is_none());
    assert!(agent.session.compaction.is_none());
    assert!(agent.rewind_checkpoints().unwrap().is_empty());
}

#[tokio::test]
async fn queued_human_steering_captures_separate_boundaries_and_keeps_prior_edits() {
    let _env = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    struct RestoreHome(Option<std::ffi::OsString>);
    impl Drop for RestoreHome {
        fn drop(&mut self) {
            if let Some(home) = self.0.take() {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
            crate::config::Config::invalidate_cache();
        }
    }
    let _restore = RestoreHome(jcode_env::var_os("JCODE_HOME"));
    crate::env::set_var("JCODE_HOME", home.path());
    crate::config::Config::invalidate_cache();
    let mut agent = Agent::new(Arc::new(BoundSavedAccountProvider), Registry::empty());
    let path = home.path().join("tracked");
    std::fs::write(&path, b"original").unwrap();
    agent
        .append_user_context_message("initial work", vec![])
        .unwrap();
    crate::file_history::tracked_write(agent.session_id(), &path, b"wanted first edit")
        .await
        .unwrap();
    let image = ("image/png".to_string(), "aHVtYW4=".to_string());
    agent.queue_soft_interrupt_with_id(
        "steer".into(),
        vec![image.clone()],
        false,
        SoftInterruptSource::User,
        Some("human-one".into()),
    );
    agent.queue_soft_interrupt_with_id(
        "steer".into(),
        vec![],
        false,
        SoftInterruptSource::User,
        Some("human-two".into()),
    );
    agent.queue_soft_interrupt(
        "peer notification".into(),
        vec![],
        false,
        SoftInterruptSource::System,
    );
    let injected = agent.inject_soft_interrupts().unwrap();
    assert_eq!(injected.len(), 3);
    assert_eq!(injected[0].client_ids, vec!["human-one"]);
    assert_eq!(injected[1].client_ids, vec!["human-two"]);
    let targets = agent.rewind_checkpoints().unwrap();
    assert_eq!(
        targets.len(),
        3,
        "initial prompt and each human steering input, no synthetic peer"
    );
    assert_eq!(targets[1].prompt, "steer");
    assert_eq!(targets[2].prompt, "steer");
    assert_ne!(targets[1].id, targets[2].id);
    crate::file_history::tracked_write(agent.session_id(), &path, b"unwanted later edit")
        .await
        .unwrap();
    let result = agent
        .rewind_checkpoint(
            &targets[1].id,
            jcode_session_types::RewindMode::ConversationAndFiles,
        )
        .await
        .unwrap();
    assert_eq!(result.prompt, "steer");
    assert_eq!(result.images, vec![image]);
    assert_eq!(std::fs::read(path).unwrap(), b"wanted first edit");
    let remaining = agent.rewind_checkpoints().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].prompt, "initial work");
}
