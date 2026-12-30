// Purpose: Retain historical plan events, diagram guards and transcript assertions for the retired inline graph suite.
// Invariants: Leave this suite unregistered and preserve the separate active no-inline plan and reset tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/navigation_diagram_fit.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui_messages.rs
// └── external: ratatui [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_events.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// └── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// Tests for the SwarmPlan -> inline chat plan-graph pipeline and the
// plan-scope notification quieting (status line only, no chat card).
//
// Mermaid enablement is consulted through
// `crate::tui::markdown::mermaid_rendering_enabled()`, which supports a
// scoped thread-local test override
// (`with_mermaid_rendering_override`). Tests here must NOT mutate the
// process-global JCODE_ENABLE_MERMAID env var: doing so races every other
// test thread that consults the same gate (e.g. the side-panel
// placeholder-mode tests in ui_pinned_tests.rs).

fn swarm_plan_graph_item(id: &str, content: &str) -> crate::plan::PlanItem {
    crate::plan::PlanItem {
        content: content.to_string(),
        status: "running".to_string(),
        priority: "high".to_string(),
        id: id.to_string(),
        subsystem: None,
        file_scope: Vec::new(),
        blocked_by: Vec::new(),
        assigned_to: Some("worker-fox".to_string()),
    }
}

fn swarm_plan_event(
    version: u64,
    items: Vec<crate::plan::PlanItem>,
) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::SwarmPlan {
        swarm_id: "test-swarm".to_string(),
        version,
        items,
        participants: vec!["session_a".to_string()],
        reason: None,
        summary: None,
    }
}

fn plan_graph_titles(app: &App) -> Vec<String> {
    app.display_messages()
        .iter()
        .filter(|m| {
            m.role == "swarm"
                && m.title
                    .as_deref()
                    .is_some_and(|t| t.starts_with("Plan graph · "))
        })
        .filter_map(|m| m.title.clone())
        .collect()
}

fn rendered_lines_to_text(lines: &[ratatui::text::Line<'static>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Restores the process-global markdown diagram-mode override on drop.
struct DiagramModeOverrideGuard {
    prev: Option<crate::config::DiagramDisplayMode>,
}

impl DiagramModeOverrideGuard {
    fn pinned() -> Self {
        let prev = crate::tui::markdown::get_diagram_mode_override();
        crate::tui::markdown::set_diagram_mode_override(Some(
            crate::config::DiagramDisplayMode::Pinned,
        ));
        Self { prev }
    }

    fn margin() -> Self {
        let prev = crate::tui::markdown::get_diagram_mode_override();
        crate::tui::markdown::set_diagram_mode_override(Some(
            crate::config::DiagramDisplayMode::Margin,
        ));
        Self { prev }
    }
}

impl Drop for DiagramModeOverrideGuard {
    fn drop(&mut self) {
        crate::tui::markdown::set_diagram_mode_override(self.prev);
    }
}

fn history_event_for_session_with_messages(
    session_id: &str,
    messages: Vec<crate::protocol::HistoryMessage>,
) -> crate::protocol::ServerEvent {
    let mut event = history_event_for_session(session_id);
    if let crate::protocol::ServerEvent::History {
        messages: event_messages,
        ..
    } = &mut event
    {
        *event_messages = messages;
    }
    event
}

fn user_history_message(content: &str) -> crate::protocol::HistoryMessage {
    crate::protocol::HistoryMessage {
        response_stats: None,
        role: "user".to_string(),
        content: content.to_string(),
        tool_calls: None,
        tool_data: None,
    }
}

fn history_event_for_session(session_id: &str) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::History {
        messages_base_count: None,
        images_unchanged: false,
        id: 1,
        session_id: session_id.to_string(),
        messages: vec![],
        images: vec![],
        provider_name: Some("claude".to_string()),
        provider_model: Some("claude-sonnet-4-20250514".to_string()),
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
        client_count: None,
        is_canary: None,
        reload_recovery: None,
        server_version: None,
        server_name: None,
        server_icon: None,
        server_has_update: None,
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
    }
}

include!("swarm_plan_reset_tests.rs");

// ---------------------------------------------------------------------------
// wiring-audit.transcript-clear-diagram-leak: the session-switch audit only
// covered the remote History `session_changed` path (server_events.rs ~1637),
// which is the ONLY transcript-clear path that resets swarm_plan_items /
// swarm_plan_version / swarm_plan_swarm_id. The other transcript-clear paths
// go through `clear_display_messages` (state_ui_messages.rs), which touches
// neither the process-global ACTIVE_DIAGRAMS registry (mermaid_active.rs)
// nor the swarm plan snapshot fields. Whether each path also clears the
// registry is a deliberate per-path decision:
//
// FULL-DISCARD paths now re-scope the registry (clear_active_diagrams),
// because the entire transcript is gone for good and nothing cached can
// re-present it, so every registered diagram is orphaned:
//   1. local `/clear` -> reset_current_session (commands.rs ->
//      commands_review.rs) - creates a brand-new empty session
//   4. remote `/clear` (remote/key_handling.rs) - server session is cleared
//
// PARTIAL-RETENTION / RESTORABLE paths deliberately KEEP the registry,
// because body-cache prefix/exact reuse (ui_prepare.rs build_body_from_base)
// skips re-rendering retained or restored messages, so their diagrams would
// never re-register if the registry were cleared here. Diagrams from removed
// messages leak until ACTIVE_DIAGRAMS_MAX eviction - a pinned tradeoff:
//   2. local `/rewind N` (commands.rs) and `/rewind undo` (commands.rs)
//   3. local session recovery (conversation_state.rs)
//   (`/cls` is the view-only clear `clear_view_keep_context`, which DOES
//   clear the registry: the user asked for an empty view, so the pinned
//   diagram pane empties with it. Ctrl+L / Cmd+L are terminal-style: they
//   append a blank spacer and touch neither the transcript nor the registry.
//   On
//   reconnect a restored transcript may reuse cached bodies without
//   re-registering its diagrams - an accepted cosmetic tradeoff; new renders
//   re-register normally.)
//   (session-changing History: see
//   test_session_change_history_leaks_previous_session_active_diagram -
//   switching BACK to the previous session reuses its cached body without
//   re-rendering, so clearing on switch would blank the pane)
// ---------------------------------------------------------------------------

/// Seeds one plan-graph message via a SwarmPlan event and renders it through
/// the real swarm-message markdown path so its diagram registers in
/// ACTIVE_DIAGRAMS exactly like a transcript render would. Returns the
/// registered diagram hash.
fn seed_rendered_plan_graph(
    app: &mut App,
    remote: &mut crate::tui::backend::RemoteConnection,
) -> u64 {
    crate::tui::mermaid::clear_active_diagrams();
    app.handle_server_event(
        swarm_plan_event(1, vec![swarm_plan_graph_item("haiku-1", "write a haiku")]),
        remote,
    );
    let plan_msg = app
        .display_messages()
        .iter()
        .rev()
        .find(|m| m.role == "swarm")
        .expect("plan graph message")
        .clone();
    let _ =
        crate::tui::ui::render_swarm_message(&plan_msg, 80, crate::config::DiffDisplayMode::Inline);
    assert_eq!(
        crate::tui::mermaid::active_diagram_count(),
        1,
        "seed: plan render registers exactly one active diagram"
    );
    assert!(
        !app.swarm_plan_items.is_empty(),
        "seed: plan snapshot applied"
    );
    crate::tui::mermaid::get_active_diagrams()[0].hash
}

/// Shared post-clear assertions: the plan-graph transcript message is gone,
/// but the ACTIVE_DIAGRAMS registry still holds the orphaned diagram (the
/// pinned pane keeps showing it) and the swarm plan snapshot fields survive
/// untouched.
fn assert_transcript_clear_leaks_diagram_and_plan_state(
    app: &mut App,
    stale_hash: u64,
    path: &str,
) {
    assert!(
        plan_graph_titles(app).is_empty(),
        "{path}: transcript wiped, no plan-graph message remains"
    );
    let diagrams = crate::tui::mermaid::get_active_diagrams();
    assert_eq!(
        diagrams.len(),
        1,
        "{path}: LEAK CONFIRMED - ACTIVE_DIAGRAMS still holds the cleared transcript's diagram"
    );
    assert_eq!(
        diagrams[0].hash, stale_hash,
        "{path}: the surviving entry is exactly the stale plan graph"
    );
    assert!(
        !app.swarm_plan_items.is_empty(),
        "{path}: STALE STATE CONFIRMED - swarm_plan_items persist after the transcript is wiped"
    );
    assert_eq!(
        app.swarm_plan_version,
        Some(1),
        "{path}: stale swarm_plan_version persists"
    );
    assert_eq!(
        app.swarm_plan_swarm_id.as_deref(),
        Some("test-swarm"),
        "{path}: stale swarm_plan_swarm_id persists"
    );
    // The pinned pane still anchors on the orphaned diagram even though no
    // transcript message backs it anymore.
    app.diagram_index = 0;
    app.sync_diagram_fit_context();
    assert_eq!(
        app.last_visible_diagram_hash,
        Some(stale_hash),
        "{path}: pinned pane still shows the orphaned plan graph"
    );
}

/// Shared post-clear assertions for the FULL-DISCARD paths: the transcript
/// and the diagram registry are both wiped (no orphaned diagram can be shown
/// by the pinned pane or the Margin info widget), while the swarm plan
/// snapshot fields are reset with the discarded session.
fn assert_full_discard_clears_diagrams_and_plan_state(app: &mut App, path: &str) {
    assert!(
        plan_graph_titles(app).is_empty(),
        "{path}: transcript wiped, no plan-graph message remains"
    );
    assert!(
        crate::tui::mermaid::get_active_diagrams().is_empty(),
        "{path}: FIX - full transcript discard re-scopes ACTIVE_DIAGRAMS \
         (no orphaned diagram survives)"
    );
    assert!(
        app.swarm_plan_items.is_empty(),
        "{path}: plan items cleared"
    );
    assert_eq!(app.swarm_plan_version, None, "{path}: plan version cleared");
    assert_eq!(app.swarm_plan_swarm_id, None, "{path}: swarm id cleared");
    // With an empty registry the pinned pane has nothing to anchor on.
    app.diagram_index = 0;
    app.sync_diagram_fit_context();
    assert_eq!(
        app.last_visible_diagram_hash, None,
        "{path}: pinned pane no longer anchors on a discarded diagram"
    );
}

/// `commit_pending_streaming_assistant_message` early-returns when the live
/// buffer is empty (tool-only boundary). The buffer can become empty *after*
/// a preview was rendered only via `replace_streaming_text` (remote
/// TextReplace, server_events.rs:644, and debug snapshot restore,
/// debug.rs:539), which does not touch the preview slot. The commit boundary
/// is the mirror point: an empty buffer means any surviving preview is stale,
/// so the early return must clear the slot instead of leaking it
/// (input.rs commit_pending_streaming_assistant_message).
#[path = "swarm_plan_graph_inline/streaming_commit.rs"]
mod streaming_commit;

#[path = "swarm_plan_graph_inline/plan_clear.rs"]
mod plan_clear;
#[path = "swarm_plan_graph_inline/plan_events.rs"]
mod plan_events;
#[path = "swarm_plan_graph_inline/plan_margin.rs"]
mod plan_margin;
#[path = "swarm_plan_graph_inline/plan_preview.rs"]
mod plan_preview;
#[path = "swarm_plan_graph_inline/plan_registry.rs"]
mod plan_registry;
#[path = "swarm_plan_graph_inline/plan_replacement.rs"]
mod plan_replacement;
