// Purpose: Exercise parked wakes and account recovery with a scripted provider and a live-turn fixture.
// Invariants: Account for wall-clock reset countdowns under paused Tokio time and retain the last report when a wake is dropped.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/live_turn.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume/tickets.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_race_tests.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_tests/scheduled.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/usage_limit_resume.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/usage_limit_resume_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_race_tests.rs
// └── crates/jcode-app-core/src/server/usage_limit_resume_tests/scheduled.rs
//! Server-initiated turns that hit a subscription usage limit wait for the
//! reset and resume instead of failing (scheduled tasks, swarm DM wakes,
//! swarm worker tasks).

use super::usage_limit_resume;
use crate::agent::Agent;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::protocol::ServerEvent;
use crate::provider::{EventStream, Provider};
use crate::server::SwarmMember;
use crate::tool::Registry;
use anyhow::Result;
use async_trait::async_trait;
use jcode_provider_core::usage_limit_resume::with_usage_limit_reset;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock, broadcast, mpsc};

/// Fails the first `limited_calls` requests with the Anthropic fail-fast
/// usage-limit error (reset `reset_in` away), then streams a reply.
#[derive(Clone)]
struct UsageLimitedProvider {
    name: &'static str,
    limited_calls: usize,
    reset_in: Option<Duration>,
    calls: Arc<AtomicUsize>,
    call_times: Arc<StdMutex<Vec<(tokio::time::Instant, Instant)>>>,
}

impl UsageLimitedProvider {
    fn new(limited_calls: usize, reset_in: Option<Duration>) -> Self {
        Self {
            name: "Claude",
            limited_calls,
            reset_in,
            calls: Arc::new(AtomicUsize::new(0)),
            call_times: Arc::new(StdMutex::new(Vec::new())),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn gaps(&self) -> Vec<Duration> {
        let times = self.call_times.lock().unwrap();
        // Every fixture consumer pauses Tokio time, but typed reset deadlines
        // use SystemTime. Real processing between provider calls consumes part
        // of the reset countdown without advancing the paused Tokio clock.
        // Thus elapsed = virtual advancement + real elapsed. In particular,
        // (reset - real processing before planning) + jitter + real elapsed
        // must still be at least reset + jitter. Keep the original lower bound,
        // rather than adding tolerance or changing production resume timing.
        times
            .windows(2)
            .map(|pair| (pair[1].0 - pair[0].0) + (pair[1].1 - pair[0].1))
            .collect()
    }
}

fn usage_limit_error(reset_in: Option<Duration>) -> anyhow::Error {
    // Same shape as the Anthropic runtime's fail-fast error: the text names
    // the reset the typed tag carries (or none when it is unknown).
    let detail = match reset_in {
        Some(reset) => format!(
            " Usage limit reached for this Claude account; resets in {}m (2026-09-30 13:30 UTC).",
            reset.as_secs().div_ceil(60).max(1)
        ),
        None => " Usage limit reached for this Claude account.".to_string(),
    };
    with_usage_limit_reset(
        anyhow::anyhow!(
            "Anthropic API error (429 Too Many Requests): {{\"type\":\"error\",\"error\":{{\"type\":\"rate_limit_error\",\"message\":\"This request would exceed your account's rate limit. Please try again later.\"}}}}{detail}"
        ),
        reset_in,
    )
}

#[tokio::test(start_paused = true)]
async fn fixture_gap_includes_real_time_consumed_by_reset_countdown() {
    let provider = UsageLimitedProvider::new(0, None);
    let virtual_start = tokio::time::Instant::now();
    let wall_start = Instant::now();
    provider.call_times.lock().unwrap().extend([
        (virtual_start, wall_start),
        (
            virtual_start + Duration::from_millis(124_997),
            wall_start + Duration::from_millis(3),
        ),
    ]);
    assert_eq!(provider.gaps(), vec![Duration::from_secs(125)]);
}

#[tokio::test(start_paused = true)]
async fn fixture_gap_compensation_still_rejects_early_resume() {
    let provider = UsageLimitedProvider::new(0, None);
    let virtual_start = tokio::time::Instant::now();
    let wall_start = Instant::now();
    provider.call_times.lock().unwrap().extend([
        (virtual_start, wall_start),
        (
            virtual_start + Duration::from_millis(124_996),
            wall_start + Duration::from_millis(3),
        ),
    ]);
    assert!(provider.gaps()[0] < Duration::from_secs(125));
}

#[async_trait]
impl Provider for UsageLimitedProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.call_times
            .lock()
            .unwrap()
            .push((tokio::time::Instant::now(), Instant::now()));
        if call < self.limited_calls {
            // Like the Anthropic runtime: the stream ends with the error.
            let error = usage_limit_error(self.reset_in);
            return Ok(Box::pin(futures::stream::iter(vec![Err(error)])));
        }
        Ok(Box::pin(futures::stream::iter(vec![
            Ok(StreamEvent::TextDelta("resumed and finished".to_string())),
            Ok(StreamEvent::MessageEnd { stop_reason: None }),
        ])))
    }

    fn name(&self) -> &str {
        self.name
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    // Runs wakes like a Claude Code session, though not named one: as if the
    // session switched provider while its wake turn waited.
    fn is_stale_wake(&self, _text: &str) -> bool {
        false
    }
}

/// A parked wake the resume drops did no work, so the worker keeps the report
/// of its last real turn.
#[tokio::test(start_paused = true)]
async fn dropped_parked_wake_keeps_the_last_report() {
    let provider = UsageLimitedProvider::new(1, Some(Duration::from_secs(2)));
    let mut fx = Fixture::new(&provider).await;
    let earlier = Some("earlier report".to_string());
    fx.members
        .write()
        .await
        .get_mut(&fx.session_id)
        .unwrap()
        .latest_completion_report = earlier.clone();
    let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
    assert!(
        super::live_turn::run_live_turn_if_idle(
            &fx.session_id,
            &wake,
            None,
            &fx.sessions,
            fx.ctx()
        )
        .await
    );
    assert!(matches!(
        fx.next_terminal().await,
        ServerEvent::Error {
            server_resumes: true,
            ..
        }
    ));
    let event = fx.next_terminal().await;
    assert!(matches!(event, ServerEvent::Done { .. }), "{event:?}");
    fx.wait_status("ready").await;
    assert_eq!(provider.calls(), 1, "the wake never resumed");
    let report = fx.members.read().await[&fx.session_id]
        .latest_completion_report
        .clone();
    assert_eq!(report, earlier);
}

#[tokio::test]
async fn usage_limit_recovery_resumes_server_turn_without_waiting_for_the_old_reset() {
    let mut provider = UsageLimitedProvider::new(1, Some(Duration::from_secs(5 * 3600)));
    provider.name = "claude-code";
    // The fixture owns the auth sandbox, so build it before touching config.
    let mut fx = Fixture::new(&provider).await;
    // Its own account: probes of one label are at least five minutes apart.
    std::fs::write(
        crate::storage::jcode_dir().unwrap().join("config.toml"),
        "[provider.claude_code]\ndefault_instance = 'recovery'\n[[provider.claude_code.instances]]\nid = 'recovery'\n",
    )
    .unwrap();
    crate::config::invalidate_config_cache();
    let probed = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let probe_seen = probed.clone();
    let probe_release = release.clone();
    crate::usage::register_claude_code_usage_probe(move |_| {
        let probed = probe_seen.clone();
        let release = probe_release.clone();
        async move {
            probed.notify_one();
            release.notified().await;
            Ok(crate::usage::ClaudeCodeUsageProbe {
                windows: vec![crate::usage::ClaudeCodeUsageWindow {
                    name: "5-hour window".into(),
                    percent: 0.0,
                    resets_at: None,
                }],
                ..Default::default()
            })
        }
    });
    fx.start_scheduled_turn().await;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), fx.next_terminal())
            .await
            .unwrap(),
        ServerEvent::Error {
            server_resumes: true,
            ..
        }
    ));
    tokio::time::timeout(Duration::from_secs(5), probed.notified())
        .await
        .unwrap();
    assert_eq!(
        provider.calls(),
        1,
        "usage checks must not open another turn"
    );
    release.notify_one();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), fx.next_terminal())
            .await
            .unwrap(),
        ServerEvent::Done { id: 0 }
    ));
    assert_eq!(provider.calls(), 2);
    assert!(provider.gaps()[0] < Duration::from_secs(60));
    assert_eq!(scheduled_messages(&*fx.agent.lock().await), 1);
    assert!(!usage_limit_resume::has_pending_resume(&fx.session_id));
    crate::usage::register_claude_code_usage_probe(|_| async { anyhow::bail!("no test probe") });
    crate::config::invalidate_config_cache();
}

struct Fixture {
    session_id: String,
    agent: Arc<Mutex<Agent>>,
    sessions: super::SessionAgents,
    members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: Arc<RwLock<VecDeque<super::SwarmEvent>>>,
    event_counter: Arc<AtomicU64>,
    swarm_event_tx: broadcast::Sender<super::SwarmEvent>,
    events: mpsc::UnboundedReceiver<ServerEvent>,
    // Agents persist under JCODE_HOME. Declared last so the agent drops first.
    _sandbox: crate::auth::test_sandbox::AuthTestSandbox,
}

impl Fixture {
    async fn new(provider: &UsageLimitedProvider) -> Self {
        Self::with_provider(Arc::new(provider.clone())).await
    }

    async fn with_provider(provider: Arc<dyn Provider>) -> Self {
        let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let registry = Registry::new(provider.clone()).await;
        let agent = Arc::new(Mutex::new(Agent::new(provider, registry)));
        let session_id = agent.lock().await.session_id().to_string();
        let (event_tx, events) = mpsc::unbounded_channel();
        let member = SwarmMember {
            session_id: session_id.clone(),
            event_tx,
            event_txs: HashMap::new(),
            working_dir: None,
            swarm_id: None,
            swarm_enabled: false,
            status: "ready".to_string(),
            detail: None,
            friendly_name: Some("otter".to_string()),
            report_back_to_session_id: None,
            latest_completion_report: None,
            role: "agent".to_string(),
            joined_at: Instant::now(),
            last_status_change: Instant::now(),
            is_headless: false,
            output_tail: None,
            todo_progress: None,
            todo_items: Vec::new(),
            runtime: crate::protocol::SwarmMemberRuntime::default(),
            task_label: None,
        };
        Self {
            sessions: Arc::new(super::session_manager::SessionManager::from_agents(
                HashMap::from([(session_id.clone(), agent.clone())]),
            )),
            members: Arc::new(RwLock::new(HashMap::from([(session_id.clone(), member)]))),
            swarms_by_id: Arc::new(RwLock::new(HashMap::new())),
            event_history: Arc::new(RwLock::new(VecDeque::new())),
            event_counter: Arc::new(AtomicU64::new(0)),
            swarm_event_tx: broadcast::channel(64).0,
            session_id,
            agent,
            events,
            _sandbox: sandbox,
        }
    }

    fn ctx(&self) -> super::live_turn::LiveTurnSwarmContext {
        super::live_turn::LiveTurnSwarmContext::new(
            &self.members,
            &self.swarms_by_id,
            &self.event_history,
            &self.event_counter,
            &self.swarm_event_tx,
        )
    }

    async fn start_scheduled_turn(&self) {
        let started = super::live_turn::run_live_turn_if_idle(
            &self.session_id,
            "[scheduled task] summarize the build log",
            None,
            &self.sessions,
            self.ctx(),
        )
        .await;
        assert!(
            started,
            "idle live session should accept the scheduled turn"
        );
    }

    async fn status(&self) -> (String, Option<String>) {
        let members = self.members.read().await;
        let member = members.get(&self.session_id).unwrap();
        (member.status.clone(), member.detail.clone())
    }

    /// Next terminal event (Done or Error) for the server-initiated turn.
    /// Paused time auto-advances, so the 2 h bound costs nothing in real time
    /// but turns a missing event into a failure instead of a hang.
    async fn next_terminal(&mut self) -> ServerEvent {
        tokio::time::timeout(Duration::from_secs(3 * 3600), async {
            loop {
                let event = self.events.recv().await.expect("member event stream open");
                let event = match event {
                    ServerEvent::TurnEvent { event, .. } => *event,
                    event => event,
                };
                match event {
                    event @ (ServerEvent::Done { .. } | ServerEvent::Error { .. }) => {
                        return event;
                    }
                    _ => continue,
                }
            }
        })
        .await
        .expect("no further Done/Error event for the server-initiated turn")
    }

    async fn wait_status(&self, wanted: &str) {
        for _ in yields() {
            if self.status().await.0 == wanted {
                return;
            }
            tokio::task::yield_now().await;
        }
        panic!(
            "member never reached {wanted}, last status {:?}",
            self.status().await
        );
    }
}

/// Turns of a loop that yields until something happened, for two minutes of real
/// time. The clock of these tests is paused, and a turn also waits for work on
/// other threads, so a count of yields can run out first on a busy machine.
pub(in crate::server) fn yields() -> impl Iterator<Item = ()> {
    let started = Instant::now();
    (0u32..).map_while(move |turn| {
        if turn > 1_000 {
            std::thread::sleep(Duration::from_micros(100));
        }
        (started.elapsed().as_secs() < 120).then_some(())
    })
}

fn scheduled_messages(agent: &Agent) -> usize {
    agent
        .messages()
        .iter()
        .filter(|message| {
            message.content.iter().any(|block| {
                matches!(block, crate::message::ContentBlock::Text { text, .. } if text.contains("scheduled task"))
            })
        })
        .count()
}

#[path = "usage_limit_resume_race_tests.rs"]
mod race_tests;
mod scheduled;
