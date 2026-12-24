// Purpose: Build scroll and copy transcripts, read rendered cells and capture clipboard writes in memory.
// Invariants: Serialize render state, restore clipboard routing on drop and gate only wall clock assertions on the performance flag.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/debug_bench_scroll_content.rs
// ├── crates/jcode-tui/src/tui/app/helpers/clipboard.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/reconnect_takeover.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/status_notice.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/typing_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/info_widget.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_frame_rendering.rs
// ├── external: crossterm [test]
// ├── external: ratatui [test]
// └── external: serde_json [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/usage_cards.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_copy_selection/composer_drag.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_text_selection/remote_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_1642_panel_dismiss.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_497_copy_ctrl_c.rs
// ├── crates/jcode-tui/src/tui/app/tests/issue_832_remote_ctrl_k.rs
// ├── crates/jcode-tui/src/tui/app/tests/jump_to_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/live_api_cost.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_session_todo_mouse.rs
// ├── crates/jcode-tui/src/tui/app/tests/long_transcript_scroll_perf.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_link_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/prompt_history_cross_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/recent_history.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/history_previews.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/interrupt_delivery.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/observe_tools.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_events_reload_04/remote_debug_commands.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_viewport.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/chat_repaint.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/git_widgets.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/panel_shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/typing_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/clear_view_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/remote_prompt_keys.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/badge_partial_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/math_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/drag_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/edge_autoscroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_bottom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/selection_text.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/edit_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_draw.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_zoom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/markdown_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_close.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/panel_diff_focus.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/grouped_dm_badge.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/history_anchors.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/reasoning_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_momentum.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/scroll_notches.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/smoothness_benchmark.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/diagram_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/panel_scroll.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/side_pane_extent.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/command_navigation.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/wheel_routing.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03/model_routes_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_margin.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_registry.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_replacement.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/streaming_commit.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_reset_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/background_rows.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/pinned_layout.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_expansion.rs
// ├── crates/jcode-tui/src/tui/app/tests/todo_card/todo_hit_testing.rs
// └── crates/jcode-tui/src/tui/app/tests_input_scroll.rs
// Scroll testing with rendering verification
// ====================================================================

/// Extract plain text from a TestBackend buffer after rendering.
fn buffer_to_text(terminal: &ratatui::Terminal<ratatui::backend::TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let width = buf.area.width as usize;
    let height = buf.area.height as usize;
    let mut lines = Vec::with_capacity(height);
    for y in 0..height {
        let mut line = String::with_capacity(width);
        for x in 0..width {
            let cell = &buf[(x as u16, y as u16)];
            line.push_str(cell.symbol());
        }
        lines.push(line.trim_end().to_string());
    }
    // Trim trailing empty lines
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// Create a test app pre-populated with scrollable content (text + mermaid diagrams).
fn create_scroll_test_app(
    width: u16,
    height: u16,
    diagrams: usize,
    padding: usize,
) -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    crate::tui::mermaid::clear_active_diagrams();
    crate::tui::mermaid::clear_streaming_preview_diagram();

    let mut app = create_test_app();
    // These fixtures measure transcript wrapping at exact terminal widths;
    // the info dock would take part of that width.
    crate::tui::info_widget::set_dock_disabled_for_test(true);
    if diagrams == 0 {
        // Process-global diagrams can be registered by sibling tests after the
        // clear above. Keep text-only geometry deterministic at the App level.
        app.diagram_mode = crate::config::DiagramDisplayMode::None;
        app.diagram_pane_enabled = false;
    }
    let content = App::build_scroll_test_content(diagrams, padding, None);
    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "Scroll test".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
        DisplayMessage {
            role: "assistant".to_string(),
            content,
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    // Set deterministic session name for snapshot stability
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(width, height);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

fn create_copy_test_app() -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "Show me some code".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
        DisplayMessage {
            role: "assistant".to_string(),
            content: "```rust\nfn main() {\n    println!(\"hello\");\n}\n```".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(100, 30);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

fn create_blockquote_copy_test_app() -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage {
            role: "user".to_string(),
            content: "Quote something".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
        DisplayMessage {
            role: "assistant".to_string(),
            content: "As they say:\n\n> the quick brown fox\n> jumps over the lazy dog\n\nDone."
                .to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        },
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(100, 30);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

fn create_error_copy_test_app() -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("Show me the last error"),
        DisplayMessage::error("permission denied while opening ~/.jcode/config.toml"),
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(100, 30);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

fn create_tool_error_copy_test_app() -> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("Run the command"),
        DisplayMessage::tool(
            "Error: permission denied",
            crate::message::ToolCall {
                id: "tool_1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "cat /root/secret"}),
                intent: None,
                thought_signature: None,
            },
        ),
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(100, 30);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

fn create_tool_failed_output_copy_test_app()
-> (App, ratatui::Terminal<ratatui::backend::TestBackend>) {
    let mut app = create_test_app();
    app.display_messages = vec![
        DisplayMessage::user("Run the command"),
        DisplayMessage::tool(
            "cat: /root/secret: Permission denied\n\nExit code: 1",
            crate::message::ToolCall {
                id: "tool_1".to_string(),
                name: "bash".to_string(),
                input: serde_json::json!({"command": "cat /root/secret"}),
                intent: None,
                thought_signature: None,
            },
        ),
    ];
    app.bump_display_messages_version();
    app.scroll_offset = 0;
    app.auto_scroll_paused = false;
    app.is_processing = false;
    app.streaming.streaming_text.clear();
    app.status = ProcessingStatus::Idle;
    app.session.short_name = Some("test".to_string());

    let backend = ratatui::backend::TestBackend::new(100, 30);
    let terminal = ratatui::Terminal::new(backend).expect("failed to create test terminal");
    (app, terminal)
}

/// Get the configured scroll up key binding (code, modifiers).
fn scroll_up_key(app: &App) -> (KeyCode, KeyModifiers) {
    (
        app.scroll_keys.up.code.clone(),
        app.scroll_keys.up.modifiers,
    )
}

/// Get the configured scroll down key binding (code, modifiers).
fn scroll_down_key(app: &App) -> (KeyCode, KeyModifiers) {
    (
        app.scroll_keys.down.code.clone(),
        app.scroll_keys.down.modifiers,
    )
}

/// Get the configured scroll up fallback key, or primary scroll up key.
fn scroll_up_fallback_key(app: &App) -> (KeyCode, KeyModifiers) {
    app.scroll_keys
        .up_fallback
        .as_ref()
        .map(|binding| (binding.code.clone(), binding.modifiers))
        .unwrap_or_else(|| scroll_up_key(app))
}

/// Get the configured scroll down fallback key, or primary scroll down key.
fn scroll_down_fallback_key(app: &App) -> (KeyCode, KeyModifiers) {
    app.scroll_keys
        .down_fallback
        .as_ref()
        .map(|binding| (binding.code.clone(), binding.modifiers))
        .unwrap_or_else(|| scroll_down_key(app))
}

/// Get the configured prompt-up key binding (code, modifiers).
fn prompt_up_key(app: &App) -> (KeyCode, KeyModifiers) {
    (
        app.scroll_keys.prompt_up.code.clone(),
        app.scroll_keys.prompt_up.modifiers,
    )
}

/// Delegates to the single shared render-state lock so scroll/render tests
/// serialize against viewport-snapshot tests too, not just each other (#593).
fn scroll_render_test_lock() -> crate::tui::ui::RenderStateTestGuard {
    crate::tui::ui::render_state_test_lock()
}

/// RAII guard that routes clipboard writes into an in-process sink for the
/// duration of a test.
///
/// Copy tests assert shortcut wiring, not that the host has a working
/// clipboard. On a headless runner every real clipboard path fails correctly
/// (no Wayland socket, no X11 display, non-terminal stdout), so without this
/// the tests report "Failed to copy" for an environment reason (refs #596).
struct CapturedClipboard;

impl CapturedClipboard {
    fn new() -> Self {
        crate::tui::app::helpers::capture_clipboard_for_tests();
        Self
    }

    /// The text most recently copied while this guard was active.
    fn text(&self) -> Option<String> {
        crate::tui::app::helpers::captured_clipboard_for_tests()
    }
}

impl Drop for CapturedClipboard {
    fn drop(&mut self) {
        crate::tui::app::helpers::stop_capturing_clipboard_for_tests();
    }
}

/// Whether wall-clock performance budgets should be asserted rather than merely
/// reported.
///
/// Latency budgets (e.g. a 60fps frame budget) measure the host scheduler as
/// much as jcode. On a loaded developer machine or a shared CI runner they fail
/// for reasons unrelated to the code under test, which trains everyone to
/// ignore the suite. Correctness assertions stay always-on; opt into the timing
/// ones with `JCODE_TEST_PERF_ASSERTIONS=1` on an idle machine (refs #592).
fn perf_assertions_enabled() -> bool {
    jcode_env::var("JCODE_TEST_PERF_ASSERTIONS")
        .is_ok_and(|value| matches!(value.trim(), "1" | "true" | "yes"))
}

/// Assert a wall-clock performance budget only when [`perf_assertions_enabled`],
/// otherwise report the breach so the signal survives without failing the run.
#[track_caller]
fn assert_perf_budget(within_budget: bool, message: impl FnOnce() -> String) {
    if perf_assertions_enabled() {
        assert!(within_budget, "{}", message());
    } else if !within_budget {
        eprintln!(
            "note: perf budget exceeded ({}); set JCODE_TEST_PERF_ASSERTIONS=1 \
             on an idle machine to enforce it",
            message()
        );
    }
}

/// Render app to TestBackend and return the buffer text.
fn render_and_snap(
    app: &App,
    terminal: &mut ratatui::Terminal<ratatui::backend::TestBackend>,
) -> String {
    terminal
        .draw(|f| crate::tui::ui::draw(f, app))
        .expect("draw failed");
    buffer_to_text(terminal)
}

/// Real App: files the agent edited through transcript tool calls (relative
/// and absolute, edit and apply_patch) resolve against the session working
/// directory and are the ones the Changes widget marks.
#[cfg(test)]
#[path = "part_01/git_widgets.rs"]
mod git_widgets;
#[path = "part_01/status_notice.rs"]
mod status_notice;

#[path = "part_01/chat_repaint.rs"]
mod chat_repaint;
#[path = "part_01/panel_shortcuts.rs"]
mod panel_shortcuts;
#[path = "part_01/reconnect_takeover.rs"]
mod reconnect_takeover;
#[path = "part_01/typing_scroll.rs"]
mod typing_scroll;
