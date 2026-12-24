// Purpose: Prove startup recovery of a headless worker also runs what waited for it on disk.
// Invariants: A provider wait still holds the worker, and each message runs once over several daemons.
use super::*;
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};

const NOTE: &str = "peer: the schema changed";

/// How many stored user messages hold the note.
fn delivered(id: &str) -> usize {
    let session = Session::load(id).unwrap();
    let user = session.messages.iter().filter(|m| m.role == Role::User);
    user.filter(|m| m.content_preview().contains(NOTE)).count()
}

/// A2-7: no client attaches here, so nothing but the recovery loads the file.
#[tokio::test(start_paused = true)]
async fn startup_recovery_delivers_the_queue_of_a_headless_worker_once() -> Result<()> {
    let _lock = crate::storage::lock_test_env();
    for waiting in [true, false] {
        let root = tempfile::tempdir()?;
        let _env = IsolatedEnv::new(root.path());
        let status = if waiting { "rate_limited" } else { "running" };
        let id = seed(status, waiting, false)?;
        let note = SoftInterruptMessage {
            content: NOTE.into(),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::PeerMessage,
            client_id: None,
        };
        crate::soft_interrupt_store::append(&id, note)?;
        let provider = Arc::new(RecordingProvider::default());
        let server = Server::new(provider.clone());
        server.recover_headless_sessions_on_startup().await;
        if waiting {
            wait_status(&server, &id, "rate_limited").await;
            settle().await;
            assert_eq!(provider.calls(), 0, "the wait holds the worker");
            assert_eq!(crate::soft_interrupt_store::load(&id)?.len(), 1);
            tokio::time::advance(Duration::from_secs(7210)).await;
        }
        for _ in 0..200 {
            settle().await;
            tokio::time::advance(Duration::from_millis(50)).await;
        }
        assert_eq!(delivered(&id), 1, "waiting: {waiting}");
        assert!(crate::soft_interrupt_store::load(&id)?.is_empty());
        let calls = provider.calls();
        let restarted = Server::new(provider.clone());
        restarted.recover_headless_sessions_on_startup().await;
        settle().await;
        assert_eq!((provider.calls(), delivered(&id)), (calls, 1));
    }
    Ok(())
}
