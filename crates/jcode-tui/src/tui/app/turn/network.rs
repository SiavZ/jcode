// Purpose: Decide whether an empty stream can retry and present the network wait before resuming.
// Invariants: Never retry partial text, pending or finished tool calls or a stream that reported message end.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/turn/network.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/run_shell.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/app/spinner_ticker.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/turn/response.rs
// ├── crates/jcode-tui/src/tui/app/turn_streaming_tools.rs
// ├── external: anyhow [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/turn/network.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/events.rs
use super::*;

impl TurnResponse {
    pub(super) fn can_retry(&self, app: &App) -> bool {
        self.text_content.is_empty()
            && self.tool_calls.is_empty()
            && self.pending_tools.is_empty()
            && app.streaming.streaming_text.is_empty()
            && !self.saw_message_end
    }
}

impl App {
    pub(super) async fn wait_for_turn_network(
        &mut self,
        reason: Option<String>,
        terminal: &mut DefaultTerminal,
        renderer: &mut run_shell::StatusSpinnerRenderer,
        spinner: Option<&mut spinner_ticker::SpinnerTicker>,
    ) -> Result<()> {
        let plan = crate::network_retry::wait_plan();
        let notice = match reason {
            Some(reason) => format!(
                "Stream interrupted, likely because {reason}. Waiting to retry: {}.",
                plan.listener_summary
            ),
            None => format!(
                "Stream ended before the model response completed; this may be a network disconnect. Waiting to retry: {}.",
                plan.listener_summary
            ),
        };
        self.push_display_message(DisplayMessage::system(notice));
        self.status = ProcessingStatus::WaitingForNetwork {
            listener: plan.listener_summary,
        };
        renderer.draw_full(self, terminal)?;
        if let Some(spinner) = spinner {
            run_shell::reset_status_spinner_interval(spinner, self);
        }
        crate::network_retry::wait_until_probably_online().await;
        self.push_display_message(DisplayMessage::system(
            "Network connectivity looks restored; retrying request.".to_string(),
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_empty_unfinished_streams_retry() {
        let mut app = crate::tui::app::tests::create_test_app();
        let mut response = TurnResponse::default();
        assert!(response.can_retry(&app));
        response.text_content.push('a');
        assert!(!response.can_retry(&app));
        response.text_content.clear();
        response.saw_message_end = true;
        assert!(!response.can_retry(&app));
        response.saw_message_end = false;
        app.append_streaming_text("visible");
        assert!(!response.can_retry(&app));
    }
}
