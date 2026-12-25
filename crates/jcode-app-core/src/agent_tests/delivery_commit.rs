// Purpose: Prove the copy of a queued message leaves the disk only after the transcript that holds it is synced, and never comes back after a rewind.
// Invariants: A folder that may be written and not read lets a save through and fails its sync.
use super::*;
use std::os::unix::fs::PermissionsExt;

const WAKE: SoftInterruptSource = SoftInterruptSource::BackgroundTask;

fn agent() -> Agent {
    let mut agent = Agent::new(Arc::new(NativeAutoCompactionProvider), Registry::empty());
    for text in ["one", "two"] {
        agent.add_message(
            Role::User,
            vec![ContentBlock::Text {
                text: text.into(),
                cache_control: None,
            }],
        );
    }
    agent.session.save().unwrap();
    agent
}

fn sessions(mode: u32) {
    let sessions = crate::storage::jcode_dir().unwrap().join("sessions");
    std::fs::set_permissions(sessions, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn copies(id: &str) -> usize {
    crate::soft_interrupt_store::load(id).unwrap().len()
}

/// Deliver a wake whose transcript is written and cannot be synced.
fn deliver_unsynced(agent: &mut Agent) {
    agent.queue_soft_interrupt("background: done".into(), vec![], false, WAKE);
    sessions(0o300);
    let injected = agent.inject_soft_interrupts();
    sessions(0o700);
    assert_eq!(injected.unwrap().len(), 1);
}

#[tokio::test]
async fn a_copy_stays_until_the_transcript_is_synced_and_goes_with_the_next_save() {
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = agent();
    let id = agent.session_id().to_string();
    deliver_unsynced(&mut agent);
    assert_eq!(
        copies(&id),
        1,
        "a power loss could still take the transcript"
    );
    agent.queue_soft_interrupt("later".into(), vec![], false, WAKE);
    agent.inject_soft_interrupts().unwrap();
    assert_eq!(copies(&id), 0);
}

#[tokio::test]
async fn a_rewind_drops_the_copy_of_a_delivered_message_it_removes() {
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = agent();
    let id = agent.session_id().to_string();
    deliver_unsynced(&mut agent);
    assert_eq!(copies(&id), 1);
    agent.rewind_to_message(1).unwrap();
    drop(agent);
    let provider = Arc::new(NativeAutoCompactionProvider);
    let mut agent = Agent::new(provider, Registry::empty());
    agent.restore_session(&id).unwrap();
    assert!(
        !agent.has_soft_interrupts(),
        "the rewound message runs again"
    );
    assert_eq!(copies(&id), 0);
}

/// A cloud move during a turn: the save writes nothing here and does not fail.
#[tokio::test]
async fn a_message_for_a_session_that_moved_away_keeps_its_copy() {
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = agent();
    let id = agent.session_id().to_string();
    agent.queue_soft_interrupt("background: done".into(), vec![], false, WAKE);
    crate::storage::write_session_lease(&crate::storage::SessionLease {
        session_id: id.clone(),
        epoch: 1,
        away_host: Some("cloud".into()),
        repo_root: None,
        last_sync_snapshot: None,
        last_sync_head: None,
        updated_at: "now".into(),
    })
    .unwrap();
    assert!(agent.inject_soft_interrupts().unwrap().is_empty());
    assert_eq!(agent.soft_interrupt_count(), 1);
    assert_eq!(copies(&id), 1);
    let texts = transcript_texts(&agent);
    assert!(!texts.iter().any(|text| text.contains("background: done")));
}

/// An older gateway joins two messages into one. Killed after the transcript
/// was saved and before the copies were dropped, neither may run again.
#[tokio::test]
async fn joined_messages_of_an_older_gateway_do_not_run_again() {
    let _env = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = agent();
    let id = agent.session_id().to_string();
    for text in ["first", "second"] {
        agent.queue_soft_interrupt(text.into(), vec![], false, WAKE);
    }
    let queue = agent.soft_interrupt_queue();
    let sent = std::mem::take(&mut *queue.lock().unwrap());
    let ids = sent.into_iter().filter_map(|m| m.client_id).collect();
    sessions(0o300);
    agent.record_relayed_soft_interrupt("first\n\nsecond".into(), None, ids);
    sessions(0o700);
    assert_eq!(copies(&id), 2);
    drop(agent);
    let provider = Arc::new(NativeAutoCompactionProvider);
    let mut agent = Agent::new(provider, Registry::empty());
    agent.restore_session(&id).unwrap();
    let queue = agent.soft_interrupt_queue();
    let again: Vec<_> = queue
        .lock()
        .unwrap()
        .iter()
        .map(|m| m.content.clone())
        .collect();
    assert_eq!(again, Vec::<String>::new());
    assert_eq!(copies(&id), 0);
}
