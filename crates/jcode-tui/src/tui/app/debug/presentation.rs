// Purpose: Handle /debug-visual, /screenshot-mode, /screenshot and /record commands that toggle capture modes and save keystroke recordings.
// Invariants: Unknown arguments print usage without changing state, and /record stop writes the recording under the config directory recordings folder.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug/presentation.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/debug_cmds.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/screenshot.rs
// ├── crates/jcode-tui/src/tui/test_harness.rs
// ├── crates/jcode-tui/src/tui/visual_debug.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

pub(in crate::tui::app) fn handle_debug_command(app: &mut App, trimmed: &str) -> bool {
    if trimmed == "/debug-fixture gmail-draft" {
        app.handle_debug_command("gmail-draft-fixture");
        return true;
    }

    if trimmed == "/debug-visual" || trimmed == "/debug-visual on" {
        use crate::tui::visual_debug;
        visual_debug::enable();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Visual debugging enabled. Frames are being captured.\n\
                     Use `/debug-visual dump` to write captured frames to file.\n\
                     Use `/debug-visual off` to disable."
                .to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        app.set_status_notice("Visual debug: ON");
        return true;
    }

    if trimmed == "/debug-visual off" {
        use crate::tui::visual_debug;
        visual_debug::disable();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Visual debugging disabled.".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        app.set_status_notice("Visual debug: OFF");
        return true;
    }

    if trimmed == "/debug-visual dump" {
        use crate::tui::visual_debug;
        match visual_debug::dump_to_file() {
            Ok(path) => {
                app.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!(
                        "Visual debug dump written to:\n`{}`\n\n\
                         This file contains frame captures with:\n\
                         - Layout computations\n\
                         - State snapshots\n\
                         - Rendered text content\n\
                         - Any detected anomalies",
                        path.display()
                    ),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }
            Err(e) => {
                app.push_display_message(DisplayMessage {
                    role: "error".to_string(),
                    content: format!("Failed to write visual debug dump: {}", e),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }
        }
        return true;
    }

    if trimmed.starts_with("/debug-visual ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: `/debug-visual` (on), `/debug-visual off`, `/debug-visual dump`".to_string(),
        ));
        return true;
    }

    if trimmed == "/screenshot-mode" || trimmed == "/screenshot-mode on" {
        use crate::tui::screenshot;
        screenshot::enable();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Screenshot mode enabled.\n\n\
                     Run the watcher in another terminal:\n\
                     ```bash\n\
                     ./scripts/screenshot_watcher.sh\n\
                     ```\n\n\
                     Use `/screenshot <state>` to trigger a capture.\n\
                     Use `/screenshot-mode off` to disable."
                .to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/screenshot-mode off" {
        use crate::tui::screenshot;
        screenshot::disable();
        screenshot::clear_all_signals();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "Screenshot mode disabled.".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed.starts_with("/screenshot ") {
        use crate::tui::screenshot;
        let state_name = trimmed.strip_prefix("/screenshot ").unwrap_or("").trim();
        if !state_name.is_empty() {
            screenshot::signal_ready(
                state_name,
                serde_json::json!({
                    "manual_trigger": true,
                }),
            );
            app.push_display_message(DisplayMessage {
                role: "system".to_string(),
                content: format!("Screenshot signal sent: {}", state_name),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
        }
        return true;
    }

    if trimmed == "/record" || trimmed == "/record start" {
        use crate::tui::test_harness;
        test_harness::start_recording();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "🎬 Recording started.\n\n\
                     All your keystrokes are now being recorded.\n\
                     Use `/record stop` to stop and save.\n\
                     Use `/record cancel` to discard."
                .to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/record stop" {
        use crate::tui::test_harness;
        test_harness::stop_recording();
        let json = test_harness::get_recorded_events_json();
        let event_count = json.matches("\"type\"").count();

        let recording_dir = jcode_env::config_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("jcode")
            .join("recordings");
        let _ = std::fs::create_dir_all(&recording_dir);

        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let filename = format!("recording_{}.json", timestamp);
        let filepath = recording_dir.join(&filename);

        if let Ok(mut file) = std::fs::File::create(&filepath) {
            use std::io::Write;
            let _ = file.write_all(json.as_bytes());
        }

        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: format!(
                "🎬 Recording stopped.\n\n\
                 **Events recorded:** {}\n\
                 **Saved to:** `{}`\n\n\
                 To replay as video, run:\n\
                 ```bash\n\
                 ./scripts/replay_recording.sh {}\n\
                 ```",
                event_count,
                filepath.display(),
                filepath.display()
            ),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed == "/record cancel" {
        use crate::tui::test_harness;
        test_harness::stop_recording();
        app.push_display_message(DisplayMessage {
            role: "system".to_string(),
            content: "🎬 Recording cancelled.".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: None,
        });
        return true;
    }

    if trimmed.starts_with("/record ") {
        app.push_display_message(DisplayMessage::error(
            "Usage: `/record` (start), `/record stop`, `/record cancel`".to_string(),
        ));
        return true;
    }

    false
}
