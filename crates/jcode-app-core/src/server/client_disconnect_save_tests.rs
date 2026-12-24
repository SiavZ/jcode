// Purpose: Prove that the save at a disconnect holds up only the next attach of the same session.
// Invariants: The probe reads the locks from inside the agent's exit, so no timing is involved.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_disconnect_save_tests.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_disconnect_save_tests.rs
#![allow(clippy::await_holding_lock)]
use super::*;

type Connections = Arc<RwLock<HashMap<String, ClientConnectionInfo>>>;

/// What the registries allow while the agent records its end. Its exit asks the
/// provider for its name before it saves.
#[derive(Default)]
struct SaveProbe {
    armed: std::sync::OnceLock<(String, SessionAgents, Connections)>,
    /// Whether another client could attach, and whether this session's could.
    seen: std::sync::Mutex<Vec<(bool, bool)>>,
}
struct Probed(Arc<SaveProbe>);
#[async_trait]
impl Provider for Probed {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("disconnect tests must not request a provider")
    }
    fn name(&self) -> &str {
        if let Some((id, sessions, connections)) = self.0.armed.get() {
            let others = connections.try_write().is_ok();
            let own = futures::FutureExt::now_or_never(sessions.reserve(id)).is_some();
            self.0.seen.lock().unwrap().push((others, own));
        }
        "mock"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self(Arc::clone(&self.0)))
    }
}

/// A long transcript on a slow disk: only an attach of the same session may
/// wait for the save, or it would load the transcript from before it.
#[tokio::test]
async fn the_save_at_a_disconnect_holds_up_only_its_own_session() {
    let _lock = crate::storage::lock_test_env();
    let _home = Home::new();
    for stuck in [false, true] {
        let probe = Arc::new(SaveProbe::default());
        let fixture = Fixture::with_provider(true, Arc::new(Probed(Arc::clone(&probe)))).await;
        let armed = (
            fixture.id.clone(),
            Arc::clone(&fixture.sessions),
            Arc::clone(&fixture.connections),
        );
        assert!(probe.armed.set(armed).is_ok());
        let held = Arc::clone(&fixture.agent).lock_owned().await;
        let held = stuck.then_some(held);
        fixture.cleanup(false, Duration::ZERO).await;
        drop(held);
        timeout(Duration::from_secs(5), async {
            while probe.seen.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        // An attach gets this only after the save.
        drop(fixture.sessions.reserve(&fixture.id).await);
        let status = fixture
            .agent
            .lock()
            .await
            .session_for_split()
            .status
            .clone();
        assert_eq!(status, SessionStatus::Closed);
        let seen = std::mem::take(&mut *probe.seen.lock().unwrap());
        assert!(seen.iter().all(|s| *s == (true, false)), "{seen:?}");
    }
}
