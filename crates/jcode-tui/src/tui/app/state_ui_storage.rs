// Purpose: Normalize stored swarm messages, compact tool rows and identify spawned session prompts.
// Invariants: Keep tool card inputs available after repeated compaction and recognize only known startup prefixes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_storage.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_tool_input.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tools.rs
// └── external: serde_json [test]
use super::*;

#[path = "state_ui_storage_tool_input.rs"]
mod tool_input;
use tool_input::compact_tool_input_for_display;

pub(crate) fn compact_display_message_tool_data(message: &mut DisplayMessage) {
    let Some(tool) = message.tool_data.as_mut() else {
        return;
    };
    tool.input = compact_tool_input_for_display(tool.name.as_str(), &tool.input);
}

pub(crate) fn compact_display_messages_for_storage(messages: &mut [DisplayMessage]) {
    // Local startup, reload snapshots, and paged history bypass the remote
    // History event handler. Normalize here too so persisted model-facing DMs
    // cannot return as full, pink system messages after a restore.
    super::remote_notifications::normalize_swarm_delivery_messages(messages);
    for message in messages {
        compact_display_message_tool_data(message);
    }
}

pub(super) fn infer_spawned_session_startup_hints(
    message: &str,
) -> Option<(String, (String, String))> {
    let label = if message.starts_with("You are the automatic reviewer for parent session `") {
        "Autoreview"
    } else if message.starts_with("You are the automatic judge for parent session `") {
        "Autojudge"
    } else if message.starts_with("You are the one-shot reviewer for parent session `") {
        "Review"
    } else if message.starts_with("You are the one-shot judge for parent session `") {
        "Judge"
    } else {
        return None;
    };

    let parent_session_id = message.split('`').nth(1).unwrap_or("parent");
    let body = if label == "Autojudge" {
        format!(
            "🔍 {} session started for parent `{}`.\n\nThis session is analysis-only: it will inspect the recent work, send exactly one DM back telling the parent either to `CONTINUE:` with specific next steps or `STOP:` because the work is complete, and then stop. It should not continue the work or modify repo state.\n\nJudge sessions use a user-visible mirror of the parent conversation: user prompts, visible assistant replies, and shallow tool-call summaries - not the parent's full hidden tool context.",
            label, parent_session_id
        )
    } else {
        format!(
            "🔍 {} session started for parent `{}`.\n\nThis session is analysis-only: it will inspect the recent work, send exactly one DM back to the parent session, and stop. It should not continue the work or modify repo state.\n\nJudge sessions use a user-visible mirror of the parent conversation: user prompts, visible assistant replies, and shallow tool-call summaries - not the parent's full hidden tool context.",
            label, parent_session_id
        )
    };

    Some((format!("{} starting", label), (label.to_string(), body)))
}

#[path = "state_ui_storage_recovery.rs"]
mod recovery;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_diagnostics_survive_display_compaction_without_retaining_payloads() {
        use serde_json::json;
        let edit = json!({"file_path":"a.rs", "edits":[
            {"old_string":"private", "replace_all":false},
            {"new_string":"private", "replace_all":null}
        ]});
        let mut message = tool_message("edit", edit.clone());
        message.content = "Error: invalid type: null, expected a boolean".into();
        compact_display_message_tool_data(&mut message);
        compact_display_messages_for_storage(std::slice::from_mut(&mut message));
        let _guard = crate::tui::ui::render_state_test_lock();
        let rows =
            crate::tui::ui::render_tool_message(&message, 100, crate::config::DiffDisplayMode::Off);
        assert!(rows.iter().any(|row| {
            row.to_string()
                .contains("Edit 2: replace_all must be true or false, not null")
        }));
        let batch = json!({"tool_calls":[
            {"tool":"edit", "parameters":edit},
            {"tool":"schedule", "action":"create", "relevant_files":null},
            {"tool":"schedule", "relevant_files":["private"]},
            {"tool":"edit", "replace_all":null},
            {"tool":"edit"}
        ]});
        let compact = compact_tool_input_for_display("batch", &batch);
        assert_eq!(compact_tool_input_for_display("batch", &compact), compact);
        assert!(!compact.to_string().contains("private"));
        let calls = &compact["tool_calls"];
        assert_eq!(calls[0]["edits"], json!([null, {"replace_all":null}]));
        assert_eq!(calls[1].get("relevant_files"), Some(&json!(null)));
        assert!(calls[2].get("relevant_files").is_none());
        assert_eq!(calls[3].get("replace_all"), Some(&json!(null)));
        assert!(calls[4].get("replace_all").is_none());
    }

    #[test]
    fn compacted_shell_aliases_retain_hints_but_not_unfinished_commands() {
        let input = serde_json::json!({"tool_calls":[
            {"name":"functions.shell_exec", "args":{"command":"rg clue"}},
            {"tool":"Bash", "command":format!("rg {} && false", "x".repeat(200))}
        ]});
        let compact = compact_tool_input_for_display("functions.batch", &input);
        assert_eq!(
            compact_tool_input_for_display("functions.batch", &compact),
            compact
        );
        let calls = &compact["tool_calls"];
        let hint = |i: usize| {
            jcode_tui_tool_display::failure_reason_for_call("bash", &calls[i], "Exit code: 1")
        };
        assert_eq!(hint(0).as_deref(), Some("no matches · exit 1"));
        assert_eq!(hint(1).as_deref(), Some("exit 1"));
        assert!(calls[1]["command"].as_str().unwrap().len() <= 160);
    }

    #[test]
    fn codemode_source_survives_compaction_without_reappearing_inline() {
        let _guard = crate::tui::ui::render_state_test_lock();
        let code = "const value = 1\n  return value";
        let mut message = tool_message(
            "codemode",
            serde_json::json!({
                "code": code, "intent": "Inspect project", "accept_large_output": false,
            }),
        );
        compact_display_message_tool_data(&mut message);
        compact_display_messages_for_storage(std::slice::from_mut(&mut message));
        let tool = message.tool_data.as_ref().unwrap();
        assert_eq!(tool.input, serde_json::json!({"code": code}));
        assert_eq!(tool.intent.as_deref(), Some("Inspect project"));
        let lines =
            crate::tui::ui::render_tool_message(&message, 100, crate::config::DiffDisplayMode::Off);
        let text = lines
            .iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("codemode"), "{text}");
        assert!(text.contains("Inspect project"), "{text}");
        assert!(!text.contains("const value = 1"), "{text}");
        assert!(!text.contains("return value"), "{text}");
    }

    fn tool_message(name: &str, input: serde_json::Value) -> DisplayMessage {
        DisplayMessage {
            role: "tool".to_string(),
            content: "output".to_string(),
            tool_calls: vec![],
            duration_secs: None,
            title: None,
            tool_data: Some(crate::message::ToolCall {
                id: "call-1".to_string(),
                name: name.to_string(),
                input: input.clone(),
                intent: crate::message::ToolCall::intent_from_input(&input),
                thought_signature: None,
            }),
        }
    }

    #[test]
    fn compaction_keeps_webfetch_url_for_transcript_summary() {
        let mut message = tool_message(
            "webfetch",
            serde_json::json!({
                "url": "https://example.com/docs/api",
                "format": "markdown",
                "timeout": 30
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(
            tool.input.get("url").and_then(|v| v.as_str()),
            Some("https://example.com/docs/api")
        );
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("example.com"),
            "summary should surface the fetched URL: {summary:?}"
        );
    }

    #[test]
    fn compaction_keeps_websearch_query_for_transcript_summary() {
        let mut message = tool_message(
            "websearch",
            serde_json::json!({ "query": "rust async traits", "num_results": 5 }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(
            tool.input.get("query").and_then(|v| v.as_str()),
            Some("rust async traits")
        );
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("rust async traits"),
            "summary should surface the search query: {summary:?}"
        );
    }

    #[test]
    fn compaction_preserves_model_provided_intent() {
        let mut message = tool_message(
            "webfetch",
            serde_json::json!({
                "intent": "Check release notes",
                "url": "https://example.com/releases"
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(tool.intent.as_deref(), Some("Check release notes"));
    }

    #[test]
    fn compaction_preserves_flat_and_nested_batch_subcall_intents() {
        let mut message = tool_message(
            "batch",
            serde_json::json!({
                "tool_calls": [
                    {
                        "tool": "read",
                        "intent": "Inspect flat batch input",
                        "file_path": "src/flat.rs"
                    },
                    {
                        "tool": "read",
                        "parameters": {
                            "intent": "Inspect nested batch input",
                            "file_path": "src/nested.rs"
                        }
                    },
                    {
                        "tool": "read",
                        "file_path": "src/no-intent.rs"
                    }
                ]
            }),
        );

        compact_display_message_tool_data(&mut message);
        let calls = message
            .tool_data
            .expect("tool data")
            .input
            .get("tool_calls")
            .and_then(|value| value.as_array())
            .cloned()
            .expect("batch calls");

        assert_eq!(calls[0]["intent"], "Inspect flat batch input");
        assert_eq!(calls[1]["intent"], "Inspect nested batch input");
        assert!(calls[2].get("intent").is_none());
        assert_eq!(calls[0]["file_path"], "src/flat.rs");
        assert_eq!(calls[1]["file_path"], "src/nested.rs");
    }

    #[test]
    fn compaction_keeps_swarm_action_and_intent_for_transcript_summary() {
        let mut message = tool_message(
            "swarm",
            serde_json::json!({
                "intent": "Spin up a parser-fix worker",
                "action": "spawn",
                "prompt": "Fix the parser bug in crates/parser and add tests",
                "spawn_mode": "inline"
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(tool.intent.as_deref(), Some("Spin up a parser-fix worker"));
        assert_eq!(
            tool.input.get("action").and_then(|v| v.as_str()),
            Some("spawn")
        );
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("spawn"),
            "summary should surface the swarm action: {summary:?}"
        );
        assert!(
            summary.contains("Fix the parser bug"),
            "summary should keep the spawn prompt: {summary:?}"
        );
    }

    #[test]
    fn compaction_keeps_swarm_dm_target_for_transcript_summary() {
        let mut message = tool_message(
            "swarm",
            serde_json::json!({
                "action": "dm",
                "to_session": "worker-1",
                "message": "status update please",
                "delivery": "notify"
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("dm") && summary.contains("worker-1"),
            "summary should keep the dm target: {summary:?}"
        );
    }

    #[test]
    fn compaction_keeps_gmail_action_and_intent_for_transcript_summary() {
        let mut message = tool_message(
            "gmail",
            serde_json::json!({
                "intent": "Check unread mail",
                "action": "search",
                "query": "is:unread",
                "max_results": 10
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(tool.intent.as_deref(), Some("Check unread mail"));
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("search") && summary.contains("is:unread"),
            "summary should keep the gmail action and query: {summary:?}"
        );
    }

    #[test]
    fn compaction_keeps_gmail_draft_body_and_attachments_for_draft_card() {
        let mut message = tool_message(
            "gmail",
            serde_json::json!({
                "action": "draft",
                "to": "someone@example.com",
                "subject": "Hello",
                "body": "Dear someone,\n\nThis is the body.\n",
                "attachments": ["/tmp/lease.pdf"]
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(
            tool.input.get("body").and_then(|v| v.as_str()),
            Some("Dear someone,\n\nThis is the body.\n"),
            "draft body must survive compaction so the draft card doesn't render '(empty body)'"
        );
        assert_eq!(
            tool.input
                .get("attachments")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            Some(1),
            "attachments must survive compaction"
        );
    }

    #[test]
    fn compaction_keeps_browser_action_and_intent_for_transcript_summary() {
        let mut message = tool_message(
            "browser",
            serde_json::json!({
                "intent": "Open docs page",
                "action": "open",
                "url": "https://example.com/docs",
                "new_tab": true
            }),
        );
        compact_display_message_tool_data(&mut message);
        let tool = message.tool_data.expect("tool data");
        assert_eq!(tool.intent.as_deref(), Some("Open docs page"));
        let summary = crate::tui::ui::tools_ui::get_tool_summary(&tool);
        assert!(
            summary.contains("open") && summary.contains("example.com"),
            "summary should keep the browser action and url: {summary:?}"
        );
    }
}
