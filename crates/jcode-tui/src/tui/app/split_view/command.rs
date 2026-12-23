// Purpose: Parse /splitview and /split-view and report the resulting display mode.
// Invariants: Only switch the panel for toggle, on and off and keep the status query read-only.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/split_view/command.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/split_view/panel.rs
// └── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/split_view/command.rs
// └── crates/jcode-tui/src/tui/app/split_view.rs
use super::*;

pub(in crate::tui::app) fn handle_split_view_command(app: &mut App, trimmed: &str) -> bool {
    if !trimmed.starts_with("/splitview") && !trimmed.starts_with("/split-view") {
        return false;
    }

    let arg = trimmed
        .strip_prefix("/splitview")
        .or_else(|| trimmed.strip_prefix("/split-view"))
        .unwrap_or("")
        .trim();

    match arg {
        "" => {
            let enabled = !app.split_view_enabled();
            app.set_split_view_enabled(enabled, true);
            if enabled {
                app.set_status_notice("Split view: ON");
                app.push_display_message(crate::tui::DisplayMessage::system(
                    "Split view enabled. The side panel now mirrors this chat with its own scroll position."
                        .to_string(),
                ));
            } else {
                app.set_status_notice("Split view: OFF");
                app.push_display_message(crate::tui::DisplayMessage::system(
                    "Split view disabled.".to_string(),
                ));
            }
        }
        "on" => {
            app.set_split_view_enabled(true, true);
            app.set_status_notice("Split view: ON");
            app.push_display_message(crate::tui::DisplayMessage::system(
                "Split view enabled. The side panel now mirrors this chat with its own scroll position."
                    .to_string(),
            ));
        }
        "off" => {
            app.set_split_view_enabled(false, false);
            app.set_status_notice("Split view: OFF");
            app.push_display_message(crate::tui::DisplayMessage::system(
                "Split view disabled.".to_string(),
            ));
        }
        "status" => {
            app.push_display_message(crate::tui::DisplayMessage::system(
                split_view_status_message(app),
            ));
        }
        _ => {
            app.push_display_message(crate::tui::DisplayMessage::error(
                "Usage: `/splitview [on|off|status]`".to_string(),
            ));
        }
    }

    true
}
