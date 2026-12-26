// Purpose: Verify queued soft interrupts, wakes and notifications are drained, typed and delivered as transcript content and events with the right provenance.
// Invariants: Stale wakes drop at drain, images become image blocks, client ids keep queue order and a cancelled turn leaves its interrupt queued.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/interrupt_delivery.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn tool_output_to_content_blocks_preserves_labeled_images() {
    let output = ToolOutput::new("Image ready").with_labeled_image(
        "image/png",
        "ZmFrZQ==",
        "screenshots/example.png",
    );

    let blocks = tool_output_to_content_blocks("call_1".to_string(), output);
    assert_eq!(blocks.len(), 3);

    match &blocks[0] {
        ContentBlock::ToolResult {
            tool_use_id,
            content,
            is_error,
        } => {
            assert_eq!(tool_use_id, "call_1");
            assert_eq!(content, "Image ready");
            assert_eq!(*is_error, None);
        }
        other => panic!("expected tool result, got {other:?}"),
    }

    match &blocks[1] {
        ContentBlock::Image { media_type, data } => {
            assert_eq!(media_type, "image/png");
            assert_eq!(data, "ZmFrZQ==");
        }
        other => panic!("expected image block, got {other:?}"),
    }

    match &blocks[2] {
        ContentBlock::Text { text, .. } => {
            assert!(text.contains("screenshots/example.png"));
            assert!(text.contains("preceding tool result"));
        }
        other => panic!("expected trailing label text, got {other:?}"),
    }
}

/// A queued wake this provider cannot adopt (here: not Claude Code) is
/// dropped at drain, never read as a prompt; other notices stay.
#[tokio::test]
async fn queued_stale_wake_is_dropped_at_drain() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);
    let wake = format!(
        "{} (wake abc123)",
        jcode_message_types::PROVIDER_WAKE_MESSAGE
    );
    for (text, source) in [
        (wake.as_str(), SoftInterruptSource::BackgroundTask),
        ("task finished", SoftInterruptSource::BackgroundTask),
        (wake.as_str(), SoftInterruptSource::User),
    ] {
        agent.queue_soft_interrupt(text.to_string(), Vec::new(), false, source);
    }
    let injected: Vec<String> = agent
        .inject_soft_interrupts()
        .unwrap()
        .into_iter()
        .map(|injected| injected.content)
        .collect();
    assert_eq!(injected, vec!["task finished".to_string(), wake]);
}

#[tokio::test]
async fn queued_soft_interrupt_images_are_injected_as_image_blocks() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);

    agent.queue_soft_interrupt(
        "look at this".to_string(),
        vec![("image/png".to_string(), "ZmFrZQ==".to_string())],
        false,
        SoftInterruptSource::User,
    );
    let injected = agent.inject_soft_interrupts().unwrap();

    assert_eq!(injected.len(), 1);
    let message = agent
        .session
        .messages
        .last()
        .expect("soft interrupt should append a user message");
    assert!(matches!(
        &message.content[0],
        ContentBlock::Image { media_type, data }
            if media_type == "image/png" && data == "ZmFrZQ=="
    ));
    assert!(matches!(
        &message.content[1],
        ContentBlock::Text { text, .. } if text == "look at this"
    ));
}

#[tokio::test]
async fn injected_soft_interrupts_report_client_ids_per_group_in_queue_order() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);

    let user = SoftInterruptSource::User;
    agent.queue_soft_interrupt_with_id("one".into(), vec![], false, user, Some("f1".into()));
    agent.queue_soft_interrupt_with_id("anon".into(), vec![], false, user, None);
    agent.queue_soft_interrupt_with_id("two".into(), vec![], false, user, Some("f2".into()));
    agent.queue_soft_interrupt(
        "[Background Task Completed]".into(),
        vec![],
        false,
        SoftInterruptSource::BackgroundTask,
    );
    agent.queue_soft_interrupt_with_id("three".into(), vec![], false, user, Some("f3".into()));

    let injected = agent.inject_soft_interrupts().unwrap();
    let events = Agent::build_soft_interrupt_events(injected, "D", None);
    let summary: Vec<(String, Vec<String>)> = events
        .into_iter()
        .map(|event| match event {
            ServerEvent::SoftInterruptInjected {
                content,
                client_ids,
                ..
            } => (content, client_ids),
            other => panic!("unexpected event {other:?}"),
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("one".to_string(), vec!["f1".into()]),
            ("anon".to_string(), vec![]),
            ("two".to_string(), vec!["f2".into()]),
            ("[Background Task Completed]".to_string(), vec![]),
            ("three".to_string(), vec!["f3".into()]),
        ]
    );
}

#[tokio::test]
async fn file_activity_interrupt_keeps_typed_identity_without_model_prefix() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);
    let content = "moss edited src/parser.rs +3-1: fix parser";
    agent.queue_soft_interrupt(
        content.into(),
        vec![],
        false,
        SoftInterruptSource::FileActivity,
    );
    let injected = agent.inject_soft_interrupts().unwrap();
    let stored = agent.session.messages.last().unwrap();
    assert_eq!(
        stored.display_role,
        Some(crate::session::StoredDisplayRole::FileActivity)
    );
    assert!(matches!(&stored.content[0], ContentBlock::Text { text, .. } if text == content));
    let events = Agent::build_soft_interrupt_events(injected, "D", None);
    assert!(
        matches!(&events[0], ServerEvent::SoftInterruptInjected { content: text, display_role: Some(role), .. }
        if text == content && role == "file_activity")
    );
}

#[tokio::test]
async fn jarvis_voice_provenance_survives_history_without_marking_typed_lookalikes() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);
    let content = r#"{"trigger":"hello","background_transcript":[]}"#;
    for source in [SoftInterruptSource::JarvisUser, SoftInterruptSource::User] {
        agent.queue_soft_interrupt(content.into(), vec![], false, source);
    }
    let events =
        Agent::build_soft_interrupt_events(agent.inject_soft_interrupts().unwrap(), "D", None);
    assert_eq!(events.len(), 2);
    for (event, expected) in events.iter().zip([Some("jarvis_user"), None]) {
        assert!(
            matches!(event, ServerEvent::SoftInterruptInjected { content: text, display_role, .. }
            if text == content && display_role.as_deref() == expected)
        );
    }
    let stored = &agent.session.messages[agent.session.messages.len() - 2..];
    for msg in stored {
        assert!(matches!(msg.role, Role::User));
        assert!(matches!(&msg.content[0], ContentBlock::Text { text, .. } if text == content));
    }
    let restored = serde_json::from_slice(&serde_json::to_vec(&agent.session).unwrap()).unwrap();
    let history = crate::session::render_messages(&restored);
    let rows: Vec<_> = history
        .iter()
        .filter(|row| row.content == content)
        .map(|row| row.role.as_str())
        .collect();
    assert_eq!(rows, ["jarvis_user", "user"]);
}

#[tokio::test]
async fn adjacent_notifications_each_emit_a_delivery_event() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _guard = crate::storage::lock_test_env();
    let mut agent = Agent::new(provider, registry);
    for source in [
        SoftInterruptSource::System,
        SoftInterruptSource::BackgroundTask,
    ] {
        for content in ["first notice", "second notice"] {
            agent.queue_soft_interrupt(content.into(), vec![], false, source);
        }
    }
    let injected = agent.inject_soft_interrupts().unwrap();
    let events = Agent::build_soft_interrupt_events(injected, "D", None);
    assert_eq!(events.len(), 4);
    for (event, expected) in events.iter().zip([
        "first notice",
        "second notice",
        "first notice",
        "second notice",
    ]) {
        assert!(
            matches!(event, ServerEvent::SoftInterruptInjected { content, .. } if content == expected)
        );
    }
}

#[tokio::test]
async fn interrupt_signal_fire_before_notified_does_not_hang() {
    // Regression test: fire() called BEFORE notified().await must not hang.
    // The old code called notify_waiters() which drops the notification if
    // nobody is waiting yet. The flag is still set so the fast path catches it,
    // but only if the future is created before the flag check.
    let sig = InterruptSignal::new();
    sig.fire(); // fire before anyone is waiting
    tokio::time::timeout(std::time::Duration::from_millis(100), sig.notified())
        .await
        .expect("notified() hung when signal was already set before call");
}

#[tokio::test]
async fn interrupt_signal_fire_concurrent_with_notified() {
    // Regression test for the race window: fire() is called concurrently while
    // notified() is being set up. The fix (create future before flag check) ensures
    // the notify_waiters() in fire() wakes the registered future.
    let sig = Arc::new(InterruptSignal::new());
    let sig2 = Arc::clone(&sig);

    // Spawn a task that fires after a tiny delay, giving the main task time to
    // enter notified() but before it reaches notified().await.
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        sig2.fire();
    });

    tokio::time::timeout(std::time::Duration::from_millis(500), sig.notified())
        .await
        .expect("notified() hung during concurrent fire()");
}

#[tokio::test]
async fn interrupt_signal_is_set_false_initially() {
    let sig = InterruptSignal::new();
    assert!(!sig.is_set());
}

#[tokio::test]
async fn interrupt_signal_is_set_true_after_fire() {
    let sig = InterruptSignal::new();
    sig.fire();
    assert!(sig.is_set());
}

#[tokio::test]
async fn interrupt_signal_reset_clears_flag() {
    let sig = InterruptSignal::new();
    sig.fire();
    assert!(sig.is_set());
    sig.reset();
    assert!(!sig.is_set());
}

#[tokio::test]
async fn interrupt_signal_notified_completes_after_fire() {
    let sig = Arc::new(InterruptSignal::new());
    let sig2 = Arc::clone(&sig);

    let handle = tokio::spawn(async move {
        sig2.notified().await;
    });

    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    sig.fire();

    tokio::time::timeout(std::time::Duration::from_millis(200), handle)
        .await
        .expect("notified() task timed out after fire()")
        .expect("task panicked");
}

/// Esc after a queued follow-up: a cancelled turn must not swallow the
/// follow-up into history. It stays queued so the next turn can send it.
#[tokio::test]
async fn cancelled_turn_leaves_soft_interrupt_queued() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    agent.queue_soft_interrupt(
        "do this instead".to_string(),
        Vec::new(),
        false,
        SoftInterruptSource::User,
    );

    agent.request_graceful_shutdown();
    assert!(agent.inject_soft_interrupts().unwrap().is_empty());
    assert_eq!(agent.soft_interrupt_count(), 1, "still queued after cancel");

    agent.graceful_shutdown_signal().reset();
    assert_eq!(agent.inject_soft_interrupts().unwrap().len(), 1);
    assert_eq!(agent.soft_interrupt_count(), 0);
}

fn stored_file(agent: &Agent) -> std::path::PathBuf {
    let home = crate::storage::jcode_dir().unwrap();
    home.join(format!(
        "pending-soft-interrupts/{}.json",
        agent.session_id()
    ))
}

/// What a turn could not save stays queued and on disk, and is not announced.
#[cfg(unix)]
#[tokio::test]
async fn a_queued_message_stays_on_disk_until_its_transcript_is_saved() {
    use std::os::unix::fs::PermissionsExt;
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = Agent::new(provider.clone(), registry.clone());
    agent.session.save().unwrap();
    let id = agent.session_id().to_string();
    let done = "background: tests pass";
    let source = SoftInterruptSource::BackgroundTask;
    agent.queue_soft_interrupt(done.into(), Vec::new(), false, source);
    let sessions = crate::storage::jcode_dir().unwrap().join("sessions");
    let allow = |mode| std::fs::set_permissions(&sessions, std::fs::Permissions::from_mode(mode));
    allow(0o000).unwrap();
    let ended = agent.inject_soft_interrupts();
    allow(0o700).unwrap();
    let Err(error) = ended else {
        panic!("the turn must end");
    };
    assert!(crate::session::SessionSaveError::is(&error), "{error:#}");
    let queue = agent.soft_interrupt_queue();
    assert_eq!(queue.lock().unwrap()[0].content, done, "put back");
    assert!(!transcript_texts(&agent).iter().any(|t| t.contains(done)));
    assert!(stored_file(&agent).exists(), "nothing else holds it");

    // The daemon ends without a clean close.
    drop(agent);
    let mut agent = Agent::new(provider, registry);
    agent.restore_session(&id).unwrap();
    let _ = agent.inject_soft_interrupts();
    let texts = agent.session.messages.iter().map(|m| m.content_preview());
    assert_eq!(texts.filter(|text| text.contains(done)).count(), 1);
    assert!(!stored_file(&agent).exists());
}

/// A file of an older version has no delivery ids: text alone does not say
/// which of two pictures the transcript already holds.
#[tokio::test]
async fn an_older_queue_file_tells_two_pictures_with_one_caption_apart() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = Agent::new(provider, registry);
    let entry = |data: &str| {
        serde_json::json!({"content": "inspect", "images": [["image/png", data]],
            "urgent": false, "source": "user", "queued_at": 1, "held": true})
    };
    let file = stored_file(&agent);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, serde_json::json!([entry("QQ==")]).to_string()).unwrap();
    assert_eq!(agent.restore_persisted_soft_interrupts(), 1);
    let _ = agent.inject_soft_interrupts();

    let rest = serde_json::json!([entry("Qg==")]).to_string();
    std::fs::write(&file, rest).unwrap();
    assert_eq!(agent.restore_persisted_soft_interrupts(), 1);
    let queue = agent.soft_interrupt_queue();
    assert_eq!(queue.lock().unwrap()[0].images[0].1, "Qg==");
}

/// A rewind drops the queue, so a restart must not bring it back from the disk.
#[tokio::test]
async fn a_rewind_drops_the_disk_copy_of_what_was_queued() {
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = Agent::new(provider, registry);
    for text in ["one", "two"] {
        let user = SoftInterruptSource::User;
        agent.queue_soft_interrupt(text.into(), Vec::new(), false, user);
        agent.inject_soft_interrupts().unwrap();
    }
    let wake = SoftInterruptSource::BackgroundTask;
    agent.queue_soft_interrupt("background: done".into(), Vec::new(), false, wake);
    assert!(stored_file(&agent).exists());
    agent.rewind_to_message(1).unwrap();
    assert!(!agent.has_soft_interrupts());
    assert!(!stored_file(&agent).exists());
}
