// Purpose: Stage synthetic login progress, DM, expand badge and Gmail draft fixtures for visual validation through debug commands.
// Invariants: Fixtures use placeholder URLs, identities and credentials only, and commands they do not own return None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_cmds/debug_fixtures.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/debug_dm_fixture.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// └── external: serde_json [runtime]
use super::*;

impl App {
    pub(super) fn debug_fixtures(&mut self, cmd: &str) -> Option<String> {
        Some(if cmd == "login-progress-fixture" {
            self.show_openai_login_progress(
                "fixture",
                "https://example.invalid/oauth/authorize?client_id=jcode-fixture&state=fixture-not-a-secret&code_challenge=fixture",
                true,
                true,
                "Fixture only. No real browser, listener, or credentials. Full URL is available for copying here.",
            );
            self.pending_login = Some(PendingLogin::OpenAiAccount {
                expected_existing: false,
                expected_identity: None,
                replace: false,
                attempt: Default::default(),
                verifier: "fixture".to_string(),
                label: "fixture".to_string(),
                expected_state: "fixture".to_string(),
                redirect_uri: "http://localhost:1455/auth/callback".to_string(),
                device_fallback_cancelled: None,
            });
            self.follow_chat_bottom();
            serde_json::json!({"ok": true, "fixture": "login-progress"}).to_string()
        } else if cmd == "login-progress-success-fixture" {
            let replaced =
                self.finish_openai_login_progress("✓ OpenAI login complete.".to_string());
            self.pending_login = None;
            self.input.clear();
            self.cursor_pos = 0;
            self.set_status_notice("Login: openai ready (fixture)");
            serde_json::json!({"ok": replaced, "fixture": "login-progress-success"}).to_string()
        } else if cmd == "login-progress-exchange-fixture" {
            self.update_openai_login_exchange("fixture");
            self.pending_login = Some(PendingLogin::Exchanging {
                provider: "openai".to_string(),
            });
            serde_json::json!({"ok": true, "fixture": "login-progress-exchange"}).to_string()
        } else if cmd == "dm-fixture" {
            self.show_debug_dm_fixture()
        } else if cmd == "expand-badge-fixture" {
            let old_string = (0..24)
                .map(|idx| format!("old fixture line {idx}\n"))
                .collect::<String>();
            let new_string = (0..24)
                .map(|idx| format!("new fixture line {idx}\n"))
                .collect::<String>();
            self.display_messages = vec![
                DisplayMessage::user("please edit demo.txt"),
                DisplayMessage::tool(
                    "Edited demo.txt".to_string(),
                    crate::message::ToolCall {
                        id: "debug_expand_edit_1".to_string(),
                        name: "edit".to_string(),
                        input: serde_json::json!({
                            "file_path": "demo.txt",
                            "old_string": old_string,
                            "new_string": new_string,
                        }),
                        intent: None,
                        thought_signature: None,
                    },
                ),
            ];
            self.bump_display_messages_version();
            self.diff_mode = crate::config::DiffDisplayMode::Inline;
            self.scroll_offset = 0;
            self.auto_scroll_paused = false;
            self.input.clear();
            self.cursor_pos = 0;
            self.set_status_notice("Debug expand badge fixture ready");
            serde_json::json!({
                "ok": true,
                "diff_mode": format!("{:?}", self.diff_mode),
                "display_edit_tool_message_count": self.display_edit_tool_message_count,
                "input": self.input,
            })
            .to_string()
        } else if cmd == "expand-badge-state" {
            serde_json::json!({
                "diff_mode": format!("{:?}", self.diff_mode),
                "display_edit_tool_message_count": self.display_edit_tool_message_count,
                "input": self.input,
                "cursor_pos": self.cursor_pos,
                "status_notice": self.status_notice.as_ref().map(|(text, _)| text),
                "display_messages": self.display_messages.len(),
            })
            .to_string()
        } else if cmd == "gmail-draft-fixture" {
            self.display_messages = vec![
                DisplayMessage::user("Draft a launch update for the team"),
                DisplayMessage::tool(
                    "Draft created successfully.\nDraft ID: draft_visual_123\nTo: team@example.com\nSubject: Launch update\nAttachments: 1"
                        .to_string(),
                    crate::message::ToolCall {
                        id: "debug_gmail_draft_1".to_string(),
                        name: "gmail".to_string(),
                        input: serde_json::json!({
                            "action": "draft",
                            "to": "team@example.com",
                            "subject": "Launch update",
                            "body": "Hi team,\n\nThe launch is ready for final review. Please add any blocking feedback by 3 PM.\n\nChecklist:\n1. Confirm production configuration\n2. Verify the rollout dashboard\n3. Review support coverage\n4. Approve the customer announcement\n5. Confirm the rollback owner\n6. Run the final smoke test\n7. Record launch approval\n8. Notify regional teams\n9. Publish the status update\n10. Monitor the initial rollout\n11. Review early telemetry\n12. Confirm support handoff\n13. Check the incident channel\n14. Validate the public changelog\n15. Archive the launch checklist\n16. Schedule the retrospective\n17. Share the launch summary\n18. Thank the release team\n19. Capture follow-up tasks\n20. Confirm launch completion\n\nFULL DRAFT END\n\nThanks,\nJeremy",
                            "attachments": ["/tmp/launch-checklist.pdf"],
                            "intent": "Prepare launch update",
                        }),
                        intent: Some("Prepare launch update".to_string()),
                        thought_signature: None,
                    },
                ),
            ];
            self.bump_display_messages_version();
            self.scroll_offset = 0;
            self.auto_scroll_paused = false;
            self.input.clear();
            self.cursor_pos = 0;
            self.set_status_notice("Debug Gmail draft fixture ready");
            serde_json::json!({
                "ok": true,
                "display_messages": self.display_messages.len(),
            })
            .to_string()
        } else {
            return None;
        })
    }
}
