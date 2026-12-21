// Purpose: Read pending debug commands and dispatch frame, message and key operations.
// Invariants: Capture a current frame for visual queries and reject script execution over the remote interface.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/debug_script.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── external: crossterm [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/debug.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// └── crates/jcode-tui/src/tui/app/remote_stall_guard_tests.rs
use super::*;

pub(in crate::tui::app) async fn check_debug_command(
    app: &mut App,
    remote: &mut RemoteConnection,
) -> Option<String> {
    let cmd_path = crate::tui::app::debug_cmd_path();
    if let Ok(cmd) = std::fs::read_to_string(&cmd_path) {
        let _ = std::fs::remove_file(&cmd_path);
        let cmd = cmd.trim();

        app.debug_trace.record("cmd", cmd.to_string());

        let response = handle_debug_command(app, cmd, remote).await;
        let _ = std::fs::write(crate::tui::app::debug_response_path(), &response);
        return Some(response);
    }
    None
}

pub(in crate::tui::app) fn debug_command_needs_current_frame(command: &str) -> bool {
    matches!(
        command.trim(),
        "frame"
            | "frame-normalized"
            | "screen"
            | "cells"
            | "screen-json"
            | "screen-json-normalized"
            | "layout"
            | "margins"
            | "widgets"
            | "info-widgets"
            | "render-stats"
            | "render-order"
            | "anomalies"
            | "theme"
    )
}

pub(in crate::tui::app) async fn handle_debug_command(
    app: &mut App,
    cmd: &str,
    remote: &mut RemoteConnection,
) -> String {
    let cmd = cmd.trim();
    if let Some(session) = cmd.strip_prefix("jarvis:on:") {
        // Check the target at dispatch, not before sending a synthetic Enter.
        // A reconnect can switch sessions or restore a draft in between.
        if session.is_empty()
            || app.remote_session_id.as_deref() != Some(session)
            || !remote.has_loaded_history()
        {
            return "ERR: Jarvis requires the specified connected session".into();
        }
        if app.is_processing
            || app.pending_turn
            || app.pending_queued_dispatch
            || app.current_message_id.is_some()
            || remote.local_tools_request.is_some()
        {
            return "ERR: session busy".into();
        }
        app.handle_jarvis_command("/jarvis on", Some(remote.jarvis_tools_configured));
        if !crate::tui::jarvis::enabled() {
            return "ERR: cannot enable Jarvis speech".into();
        }
        if let Err(error) = app.prepare_local_tools(remote).await {
            return format!("ERR: {error}");
        }
        return "OK: requested spoken replies".into();
    }
    if cmd.starts_with("message:") {
        let msg = cmd.strip_prefix("message:").unwrap_or("");
        app.input = msg.to_string();
        let result = handle_remote_key(app, KeyCode::Enter, KeyModifiers::empty(), remote).await;
        if let Err(e) = result {
            return format!("ERR: {}", e);
        }
        app.debug_trace
            .record("message", format!("submitted:{}", msg));
        return format!("OK: queued message '{}'", msg);
    }
    if cmd == "reload" {
        app.input = "/reload".to_string();
        let result = handle_remote_key(app, KeyCode::Enter, KeyModifiers::empty(), remote).await;
        if let Err(e) = result {
            return format!("ERR: {}", e);
        }
        app.debug_trace.record("reload", "triggered".to_string());
        return "OK: reload triggered".to_string();
    }
    if cmd == "state" {
        return serde_json::json!({
            "processing": app.is_processing,
            "processing_status": format!("{:?}", app.status),
            "current_message_id": app.current_message_id,
            "pending_soft_interrupts": app.pending_soft_interrupts.len(),
            "pending_soft_interrupt_requests": app.pending_soft_interrupt_requests.len(),
            "pending_queued_dispatch": app.pending_queued_dispatch,
            "remote_session_id": app.remote_session_id,
            "messages": app.messages.len(),
            "display_messages": app.display_messages.len(),
            "input": app.input,
            "cursor_pos": app.cursor_pos,
            "scroll_offset": app.scroll_offset,
            "queued_messages": app.queued_messages.len(),
            "provider_session_id": app.provider_session_id,
            "jarvis_enabled": crate::tui::jarvis::enabled(),
            "jarvis_ready": crate::tui::jarvis::enabled() && remote.jarvis_tools_configured,
            "jarvis_always_on": crate::tui::jarvis::always_on(),
            "jarvis_screen": crate::tui::jarvis::screen_enabled(),
            "provider_name": app.remote_provider_name,
            "model": app.remote_provider_model.as_deref().unwrap_or(app.provider.name()),
            "connection_type": app.connection_type,
            "remote_transport": app.remote_transport,
            "diagram_mode": format!("{:?}", app.diagram_mode),
            "diagram_focus": app.diagram_focus,
            "diagram_index": app.diagram_index,
            "diagram_scroll": [app.diagram_scroll_x, app.diagram_scroll_y],
            "diagram_pane_ratio": app.diagram_pane_ratio_target,
            "diagram_pane_enabled": app.diagram_pane_enabled,
            "diagram_pane_position": format!("{:?}", app.diagram_pane_position),
            "diagram_zoom": app.diagram_zoom,
            "diagram_count": crate::tui::mermaid::get_active_diagrams().len(),
            "remote": true,
            "server_version": app.remote_server_version,
            "server_has_update": app.remote_server_has_update,
            "version": jcode_build_meta::version(),
            "diagram_mode": format!("{:?}", app.diagram_mode),
        })
        .to_string();
    }
    if cmd.starts_with("keys:") {
        let keys_str = cmd.strip_prefix("keys:").unwrap_or("");
        let mut results = Vec::new();
        for key_spec in keys_str.split(',') {
            match parse_and_inject_key(app, key_spec.trim(), remote).await {
                Ok(desc) => {
                    app.debug_trace.record("key", desc.clone());
                    results.push(format!("OK: {}", desc));
                }
                Err(e) => results.push(format!("ERR: {}", e)),
            }
        }
        return results.join("\n");
    }
    if cmd == "submit" {
        if app.input.is_empty() {
            return "submit error: input is empty".to_string();
        }
        let result = handle_remote_key(app, KeyCode::Enter, KeyModifiers::empty(), remote).await;
        if let Err(e) = result {
            return format!("ERR: {}", e);
        }
        app.debug_trace.record("input", "submitted".to_string());
        return "OK: submitted".to_string();
    }
    if cmd.starts_with("run:") || cmd.starts_with("script:") {
        return "ERR: script/run not supported in remote debug mode".to_string();
    }
    app.handle_debug_command(cmd)
}

async fn parse_and_inject_key(
    app: &mut App,
    key_spec: &str,
    remote: &mut RemoteConnection,
) -> std::result::Result<String, String> {
    let (key_code, modifiers) = app.parse_key_spec(key_spec)?;
    handle_remote_key(app, key_code, modifiers, remote)
        .await
        .map_err(|e| e.to_string())?;
    Ok(format!("injected {:?} with {:?}", key_code, modifiers))
}
