// Purpose: Build isolated mock-provider clients and exercise focus, recovery and memory snapshots.
// Invariants: Respect an existing test home and keep shared history fixtures available to sibling suites.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-protocol/src/protocol_memory.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/latency.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote_effort_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/auth_mapping.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/history_bootstrap.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/korean_input.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/prepared_command.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/recall_cancellation.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/submission.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/terminal_events.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::reconnect;
use super::{
    RemoteRunState, auth_provider_hint_for_login_provider, handle_post_connect,
    handle_server_event, process_remote_followups,
};
use crate::protocol::{
    MemoryActivitySnapshot, MemoryPipelineSnapshot, MemoryStateSnapshot, MemoryStepStatusSnapshot,
    ServerEvent,
};
use crate::provider::Provider;
use crate::tui::info_widget::{MemoryState, StepStatus};
use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};
use std::sync::Arc;

#[path = "remote_tests/korean_input.rs"]
mod korean_input;

#[path = "remote_tests/client_reload_safety.rs"]
mod client_reload_safety;

struct MockProvider;

#[async_trait::async_trait]
impl Provider for MockProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        Err(anyhow::anyhow!(
            "Mock provider should not be used for streaming completions in remote app tests"
        ))
    }

    fn name(&self) -> &str {
        "mock"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

fn create_test_app() -> crate::tui::app::App {
    ensure_test_jcode_home_if_unset();
    // Reset the process-wide ambient cache to isolate redraw assertions.
    crate::tui::app::helpers::clear_ambient_info_cache_for_tests();
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = crate::tui::app::App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;
    app
}

/// Point JCODE_HOME at a per-process temp dir when the environment does not
/// already pin one, so tests never read the developer's real `~/.jcode`
/// state (e.g. a populated ambient queue turns `has_notification()` on and
/// breaks the unfocused-redraw assertions). Mirrors the helper of the same
/// name used by the main app test suite.
fn ensure_test_jcode_home_if_unset() {
    use std::sync::OnceLock;

    static TEST_HOME: OnceLock<std::path::PathBuf> = OnceLock::new();

    if jcode_env::var_os("JCODE_HOME").is_some() {
        return;
    }

    let path = TEST_HOME.get_or_init(|| {
        let path = std::env::temp_dir().join(format!("jcode-test-home-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&path);
        path
    });
    crate::env::set_var("JCODE_HOME", path);
}

#[test]
fn idle_donut_pauses_while_unfocused() {
    let mut app = create_test_app();

    // Whether the donut runs while focused depends on the machine's perf tier
    // and `display.idle_animation` config, so we do not assert the focused case
    // absolutely. We only assert the invariant that matters for the swarm CPU
    // regression: it must never run while the terminal is unfocused.
    let redraw = app.set_client_focused(false);
    assert!(
        !redraw,
        "losing focus should not request an immediate redraw"
    );
    assert!(!app.client_focused());
    assert!(
        !crate::tui::idle_donut_active(&app),
        "idle animation must pause while the terminal is unfocused"
    );

    // Regaining focus requests a differential redraw so the window catches up
    // without clearing and retransmitting every terminal cell.
    app.force_full_redraw = false;
    let redraw = app.set_client_focused(true);
    assert!(redraw, "regaining focus should request a redraw");
    assert!(app.client_focused());
    assert!(
        !app.force_full_redraw,
        "focus changes must not force an expensive full-terminal repaint"
    );
}

#[test]
fn unfocused_redraw_warranted_tracks_live_activity() {
    let mut app = create_test_app();
    // `unfocused_redraw_warranted` is only consulted while unfocused, and the
    // decorative donut is force-disabled when unfocused, so evaluate it in that
    // state to mirror the run loop.
    app.set_client_focused(false);

    // Idle empty session: no live output to paint while unfocused.
    assert!(
        !app.unfocused_redraw_warranted(),
        "an idle unfocused session has nothing changing worth a full-rate redraw"
    );

    // A streaming/processing session keeps painting even while unfocused so a
    // visible-but-unfocused window in a tiling WM still shows live progress.
    app.is_processing = true;
    assert!(
        app.unfocused_redraw_warranted(),
        "a processing session should keep redrawing while unfocused"
    );
}

#[test]
fn client_interaction_restores_focus_so_scroll_redraws_at_full_rate() {
    // Regression for the intermittent "can't scroll" bug. If a FocusGained is
    // dropped (flaky under tiling WMs / multiplexers) the window can get stuck
    // as "unfocused idle", which the run loop throttles to ~1 Hz. Any terminal
    // input (key/mouse/scroll) is only delivered to the focused window, so it
    // must restore the focused state and full-rate redraws immediately.
    let mut app = create_test_app();

    // Simulate a stuck-unfocused window (FocusLost seen, FocusGained dropped).
    app.set_client_focused(false);
    assert!(!app.client_focused());
    assert!(
        !app.unfocused_redraw_warranted(),
        "an idle unfocused session is throttled to ~1 Hz redraws"
    );

    // A mouse-wheel / key event arrives: the terminal only routes input to the
    // focused window, so interacting proves focus and must restore it.
    app.note_client_interaction();
    assert!(
        app.client_focused(),
        "interaction must restore focus so scrolling repaints at full rate"
    );
}

include!("remote_tests/auth_mapping.rs");

#[test]
fn dead_server_respawn_waits_for_repeated_failures_and_throttles() {
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let mut state = RemoteRunState {
        reconnect_attempts: 2,
        ..Default::default()
    };
    assert!(!reconnect::should_respawn_dead_server(&state, false, now));

    state.reconnect_attempts = 3;
    assert!(reconnect::should_respawn_dead_server(&state, false, now));
    assert!(
        !reconnect::should_respawn_dead_server(&state, true, now),
        "SSH clients must not spawn a local server"
    );

    state.server_reload_in_progress = true;
    assert!(!reconnect::should_respawn_dead_server(&state, false, now));
    state.server_reload_in_progress = false;

    state.initial_server_start = true;
    assert!(
        !reconnect::should_respawn_dead_server(&state, false, now),
        "a server we just started gets its startup window first"
    );
    state.initial_server_start = false;

    state.last_dead_server_respawn = Some(now);
    assert!(!reconnect::should_respawn_dead_server(
        &state,
        false,
        now + Duration::from_secs(10)
    ));
    assert!(reconnect::should_respawn_dead_server(
        &state,
        false,
        now + Duration::from_secs(61)
    ));
}

#[test]
fn long_disconnect_redraws_slowly() {
    use std::time::Duration;
    let short = reconnect::disconnected_redraw_period(false, Some(Duration::from_secs(5)));
    let long = reconnect::disconnected_redraw_period(false, Some(Duration::from_secs(120)));
    assert_eq!(short, Duration::from_secs(1));
    assert!(long >= Duration::from_secs(5), "issue #1887: {long:?}");
}

#[test]
fn reload_handoff_inactive_without_flag_or_marker() {
    // `reload_handoff_active` falls back to the on-disk reload marker in the
    // runtime dir. Point the runtime dir at an empty tempdir so a real
    // `jcode.reload` left by a live self-dev reload on this machine cannot
    // leak into the assertion.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("create temp dir");
    let prev_runtime = jcode_env::var_os("JCODE_RUNTIME_DIR");
    crate::env::set_var("JCODE_RUNTIME_DIR", temp.path());

    let inactive = !reconnect::reload_handoff_active(&RemoteRunState::default());

    if let Some(prev_runtime) = prev_runtime {
        crate::env::set_var("JCODE_RUNTIME_DIR", prev_runtime);
    } else {
        crate::env::remove_var("JCODE_RUNTIME_DIR");
    }

    assert!(inactive);
}

#[test]
fn reload_wait_status_message_uses_waiting_language() {
    let _env = crate::storage::lock_test_env();
    let mut app = create_test_app();
    app.resume_session_id = Some("session_fox_1732840000".to_string());
    let state = RemoteRunState {
        disconnect_start: Some(std::time::Instant::now() - std::time::Duration::from_secs(65)),
        ..Default::default()
    };

    let message = reconnect::reload_wait_status_message(&app, &state, "server reload in progress");

    let retry = reconnect::reconnect_status_message(&app, &state, "connection lost");
    for status in [&message, &retry] {
        assert!(status.contains("1m "), "{status}");
        assert!(status.ends_with("resume: jcode --resume fox"), "{status}");
    }
    assert!(message.contains("waiting for handoff"));
    assert!(!message.contains("retrying"));
}

fn startup_history(session_id: &str) -> ServerEvent {
    ServerEvent::History {
        id: 1,
        session_id: session_id.to_string(),
        messages: vec![],
        messages_base_count: None,
        images_unchanged: false,
        images: vec![],
        provider_name: None,
        provider_model: None,
        subagent_model: None,
        gateway_route: None,
        agent_model_overrides: Default::default(),
        autoreview_enabled: None,
        autojudge_enabled: None,
        available_models: vec![],
        available_model_routes: vec![],
        mcp_servers: vec![],
        skills: vec![],
        total_tokens: None,
        token_usage_totals: None,
        all_sessions: vec![],
        client_count: Some(1),
        is_canary: Some(false),
        reload_recovery: None,
        server_version: None,
        server_name: None,
        server_icon: None,
        server_has_update: Some(false),
        was_interrupted: None,
        connection_type: None,
        status_detail: None,
        upstream_provider: None,
        provider_oauth_email: None,
        provider_oauth_account_label: None,
        resolved_credential: None,
        reasoning_effort: None,
        service_tier: None,
        account_labels: Vec::new(),
        available_service_tiers: None,
        compaction_mode: crate::config::CompactionMode::Reactive,
        activity: None,
        side_panel: crate::side_panel::SidePanelSnapshot::default(),
        applets: Default::default(),
    }
}

#[test]
fn handle_server_event_applies_remote_memory_activity_snapshot() {
    crate::memory::clear_activity();

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let _guard = rt.enter();
    let mut app = create_test_app();
    app.memory_enabled = true;
    let mut remote = crate::tui::backend::RemoteConnection::dummy();

    handle_server_event(
        &mut app,
        ServerEvent::MemoryActivity {
            activity: MemoryActivitySnapshot {
                state: MemoryStateSnapshot::SidecarChecking { count: 3 },
                state_age_ms: 180,
                pipeline: Some(MemoryPipelineSnapshot {
                    search: MemoryStepStatusSnapshot::Done,
                    search_result: None,
                    verify: MemoryStepStatusSnapshot::Running,
                    verify_result: None,
                    verify_progress: Some((1, 3)),
                    inject: MemoryStepStatusSnapshot::Pending,
                    inject_result: None,
                    maintain: MemoryStepStatusSnapshot::Pending,
                    maintain_result: None,
                }),
            },
        },
        &mut remote,
    );

    let activity = crate::memory::get_activity().expect("memory activity should be populated");
    assert_eq!(activity.state, MemoryState::SidecarChecking { count: 3 });
    let pipeline = activity.pipeline.expect("pipeline should be restored");
    assert_eq!(pipeline.search, StepStatus::Done);
    assert_eq!(pipeline.verify, StepStatus::Running);
    assert_eq!(pipeline.verify_progress, Some((1, 3)));
    assert!(activity.state_since.elapsed().as_millis() >= 100);

    crate::memory::clear_activity();
}

include!("remote_effort_tests.rs");

/// The dispatcher must be a no-op when no level was staged (routes without a
/// reasoning ladder switch without a level step).
#[test]
fn forward_pending_reasoning_effort_is_noop_without_staged_effort() {
    let mut app = create_test_app();
    app.is_remote = true;
    assert!(app.pending_reasoning_effort.is_none());

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    rt.block_on(async {
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        super::forward_pending_reasoning_effort(&mut app, &mut remote).await;
    });

    assert!(app.remote_reasoning_effort.is_none());
    assert!(app.pending_reasoning_effort.is_none());
}

include!("remote_tests/prepared_command.rs");

include!("remote_tests/swarm_delivery.rs");

include!("remote_tests/recall_cancellation.rs");

#[path = "remote_tests/history_bootstrap.rs"]
mod history_bootstrap;

#[path = "remote_tests_additional_tests.rs"]
mod additional_reload_handoff_active_when_server_flag_is_set;

#[path = "remote_tests/submission.rs"]
mod submission;

#[path = "remote_tests/history.rs"]
mod history;

#[path = "remote_tests/reload.rs"]
mod reload;
