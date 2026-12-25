// Purpose: Check that a run tells the model of every ended dependency, and of none twice.
// Invariants: Both tasks end before the run looks again, held back by polling and not by time.
use super::*;

/// A task of `session` that ends when told to, and asks for a wake.
async fn waking_task(
    manager: &crate::background::BackgroundTaskManager,
    session: &str,
) -> (String, tokio::sync::oneshot::Sender<()>) {
    let (finish, wait) = tokio::sync::oneshot::channel();
    let work = |_| async move {
        wait.await?;
        Ok(crate::background::TaskResult::completed(Some(0)))
    };
    let task = manager.spawn_with_notify("test", None, session, true, true, work);
    (task.await.task_id, finish)
}

async fn end(
    manager: &crate::background::BackgroundTaskManager,
    (id, finish): (&str, tokio::sync::oneshot::Sender<()>),
) {
    finish.send(()).unwrap();
    let minute = std::time::Duration::from_secs(60);
    let ended = manager.wait(id, minute, false).await.unwrap();
    assert_ne!(ended.task.status, crate::bus::BackgroundTaskStatus::Running);
}

/// Answers every request, and finishes the todos of `session` at the second.
struct AnswersThenFinishes {
    session: Arc<std::sync::OnceLock<String>>,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl Provider for AnswersThenFinishes {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            let mut done = dependency_todo("both", &[]);
            done.status = "completed".into();
            crate::todo::save_todos(self.session.get().unwrap(), &[done])?;
        }
        let events = [
            StreamEvent::TextDelta("answered".into()),
            StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            },
        ];
        Ok(Box::pin(tokio_stream::iter(events.map(Ok))))
    }

    fn name(&self) -> &str {
        "answers-then-finishes"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            session: Arc::clone(&self.session),
            calls: Arc::clone(&self.calls),
        })
    }
}

/// Both tasks end while the run waits and before it looks again.
#[tokio::test]
async fn a_run_names_every_dependency_that_ended_at_the_same_moment_once() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", home);
    let _poke = jcode_env::EnvVarGuard::set("JCODE_RUN_AUTO_POKE", "1");
    let session = Arc::new(std::sync::OnceLock::new());
    let provider: Arc<dyn Provider> = Arc::new(AnswersThenFinishes {
        session: Arc::clone(&session),
        calls: Arc::default(),
    });
    let registry = Registry::new(provider.clone()).await;
    let mut agent = crate::agent::Agent::new(provider.clone(), registry);
    let id = session.get_or_init(|| agent.session_id().to_string());
    let manager = crate::background::global();
    let (a, finish_a) = waking_task(manager, id).await;
    let (b, finish_b) = waking_task(manager, id).await;
    crate::todo::save_todos(id, &[dependency_todo("both", &[&a, &b])]).unwrap();

    let mut run = std::pin::pin!(run_single_message_with_agent(
        &mut agent,
        provider,
        "go".into(),
        false,
        false
    ));
    let taken_over = async {
        for task in [&a, &b] {
            while manager.status(task).await.unwrap().wake {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
    };
    tokio::select! {
        ended = &mut run => panic!("the run must wait: {ended:?}"),
        () = taken_over => {}
    }
    // Nothing polls the run while both end.
    end(manager, (&a, finish_a)).await;
    end(manager, (&b, finish_b)).await;
    run.await.unwrap();

    let session = crate::session::Session::load(id).unwrap();
    for task in [&a, &b] {
        let named = session.messages.iter().filter(|message| {
            message.content.iter().any(|block| {
                matches!(block, crate::message::ContentBlock::Text { text, .. } if text.contains(task.as_str()))
            })
        });
        assert_eq!(named.count(), 1, "{task} of {a} and {b}");
    }
}

/// The run turned the wake of this task off to wait for it itself, then went on
/// with other work. Nobody else tells the model that it ended.
#[tokio::test]
async fn a_dependency_that_ends_during_other_work_is_named_once() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = jcode_env::EnvVarGuard::set("JCODE_HOME", temp.path());
    let _poke = jcode_env::EnvVarGuard::set("JCODE_RUN_AUTO_POKE", "1");
    let (manager, session) = (crate::background::global(), "session_other_work");
    let (task, finish) = waking_task(manager, session).await;
    let todos = [
        dependency_todo("waiting", &[&task]),
        dependency_todo("independent", &[]),
    ];
    crate::todo::save_todos(session, &todos).unwrap();
    let mut state = RunFollowUps::default();
    let first = state.after_turn(session, None).await;
    assert!(matches!(
        first,
        Some(RunAutoPokeFollowUp::Incomplete { .. })
    ));
    assert!(!manager.status(&task).await.unwrap().wake);
    end(manager, (&task, finish)).await;
    // At the turn limit no turn can read it, so it is not used up.
    let limited = state.after_turn(session, Some(1)).await;
    assert!(matches!(limited, Some(RunAutoPokeFollowUp::Stopped { .. })));
    let second = state.after_turn(session, None).await;
    assert!(
        matches!(&second, Some(RunAutoPokeFollowUp::DependencyResolved(message)) if message.contains(&task)),
        "{second:?}"
    );
    let third = state.after_turn(session, None).await;
    assert!(matches!(
        third,
        Some(RunAutoPokeFollowUp::Incomplete { .. })
    ));
}

/// The second task ends just before the run turns its wake off, so its
/// completion is already on its way to the model.
#[tokio::test]
async fn a_dependency_whose_wake_is_on_its_way_is_not_named_again() {
    use crate::bus::{Bus, BusEvent};
    let temp = tempfile::tempdir().unwrap();
    let manager = crate::background::BackgroundTaskManager::with_output_dir(temp.path().into());
    let mut tasks = [
        waking_task(&manager, "on-its-way").await,
        waking_task(&manager, "on-its-way").await,
    ];
    tasks.sort_by(|a, b| a.0.cmp(&b.0));
    let [(first, finish_first), (second, finish_second)] = tasks;
    let todos = vec![dependency_todo("both", &[&first, &second])];
    let mut events = Bus::global().subscribe();
    let mut followup = std::pin::pin!(prepare_run_todo_follow_up(
        &manager,
        "on-its-way",
        &todos,
        true
    ));
    let wakes = |id: &str| {
        let saved = std::fs::read(manager.status_path_for(id)).unwrap();
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap()["wake"] == true
    };
    // No await between the read and the poll: the run cannot be past the first.
    while wakes(&first) {
        assert!(futures::poll!(&mut followup).is_pending());
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }
    assert!(wakes(&second));
    end(&manager, (&second, finish_second)).await;
    let woke = async {
        loop {
            if let Ok(BusEvent::BackgroundTaskCompleted(task)) = events.recv().await
                && task.task_id == second
            {
                return task.wake;
            }
        }
    };
    assert!(woke.await, "the run's completion forwarder tells the model");
    let ((_, resumed), ()) = tokio::join!(followup, end(&manager, (&first, finish_first)));
    let message = resumed.unwrap();
    assert!(message.contains(&first), "{message}");
    assert!(!message.contains(&second), "{message}");
}
