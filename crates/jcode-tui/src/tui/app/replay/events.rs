// Purpose: Apply recorded user, tool, memory, swarm and server events and expose saved display facts.
// Invariants: Use the active replay turn for completion and advance elapsed time from simulated timestamps.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/replay_export/todos.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/backend.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay/tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_live.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// └── crates/jcode-tui/src/tui/app/tui_state_widget.rs
use super::*;
impl App {
    /// Attach exporter-supplied facts to an offline replay.
    pub fn set_replay_facts(&mut self, facts: ReplayFacts) {
        self.replay_facts = Some(facts);
    }

    pub(in crate::tui::app) fn replay_facts(&self) -> Option<&ReplayFacts> {
        self.replay_facts.as_ref()
    }
}

pub(in crate::tui::app) fn apply_replay_event(
    app: &mut App,
    remote: &mut impl RemoteEventState,
    replay_event: &ReplayEvent,
    replay_turn_id: &mut u64,
    replay_processing_started_ms: Option<f64>,
) {
    match replay_event {
        ReplayEvent::UserMessage { text } => {
            app.push_display_message(DisplayMessage {
                role: "user".to_string(),
                content: text.clone(),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
        }
        ReplayEvent::StartProcessing => {
            *replay_turn_id += 1;
            app.current_message_id = Some(*replay_turn_id);
            app.is_processing = true;
            app.processing_started = Some(Instant::now());
            app.status = ProcessingStatus::Thinking(Instant::now());
            app.streaming.streaming_tps_start = None;
            app.streaming.streaming_tps_elapsed = Duration::ZERO;
            app.streaming.streaming_tps_collect_output = false;
            app.streaming.streaming_total_output_tokens = 0;
            app.streaming.streaming_tps_observed_output_tokens = 0;
            app.streaming.streaming_tps_observed_elapsed = Duration::ZERO;
            app.replay_processing_started_ms = replay_processing_started_ms;
        }
        ReplayEvent::MemoryInjection {
            summary,
            content,
            count: _,
        } => {
            let display = DisplayMessage::memory(summary.clone(), content.clone());
            app.push_display_message(display);
        }
        ReplayEvent::DisplayMessage {
            role,
            title,
            content,
        } => {
            if role == "todos" {
                app.restore_replay_todos_json(content);
            }
            if role == "swarm" {
                app.swarm_enabled = true;
            }
            app.push_display_message(DisplayMessage {
                role: role.clone(),
                content: content.clone(),
                tool_calls: vec![],
                duration_secs: None,
                title: title.clone(),
                tool_data: None,
            });
        }
        ReplayEvent::SwarmStatus { members } => {
            app.swarm_enabled = true;
            app.remote_swarm_members = members.clone();
        }
        ReplayEvent::SwarmPlan {
            swarm_id,
            version,
            items,
        } => {
            app.swarm_enabled = true;
            app.swarm_plan_swarm_id = Some(swarm_id.clone());
            app.swarm_plan_version = Some(*version);
            app.swarm_plan_items = items.clone();
        }
        ReplayEvent::Server(server_event) => {
            if let crate::protocol::ServerEvent::ToolDone {
                name,
                output,
                error,
                ..
            } = server_event
                && name == "todo"
                && error.is_none()
            {
                app.restore_replay_todos_json(output);
            }
            if let crate::protocol::ServerEvent::TextDelta { text } = server_event {
                if !text.is_empty() {
                    app.append_streaming_text(text);
                    if matches!(app.status, ProcessingStatus::Thinking(_)) {
                        app.status = ProcessingStatus::Streaming;
                    }
                    app.last_stream_activity = Some(Instant::now());
                }
            } else if let crate::protocol::ServerEvent::Done { .. } = server_event {
                // The timeline numbers Done per finished reply, while
                // StartProcessing advances per assistant message (tool rounds
                // included). Settle the turn replay actually started, or the
                // terminal is ignored as unrelated and the final reply is lost.
                let done = crate::protocol::ServerEvent::Done {
                    id: app.current_message_id.unwrap_or(*replay_turn_id),
                };
                app.handle_server_event(done, remote);
            } else {
                app.handle_server_event(server_event.clone(), remote);
            }
        }
    }
}

pub(in crate::tui::app) fn update_replay_elapsed_override(app: &mut App, sim_time_ms: f64) {
    if let Some(start_ms) = app.replay_processing_started_ms {
        let elapsed_ms = (sim_time_ms - start_ms).max(0.0);
        app.replay_elapsed_override = Some(Duration::from_millis(elapsed_ms as u64));
    } else {
        app.replay_elapsed_override = None;
    }
}
