// Purpose: Select the fields needed to render stored tool and nested batch cards.
// Invariants: Drop null fields, bound preview strings and retain code, draft bodies and subcall intent.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/state_ui_storage_tool_input.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-tui-tool-display/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_tools/batch.rs
// ├── crates/jcode-tui/src/tui/ui_tools/patch_summary.rs
// └── external: serde_json [runtime]
pub(super) fn compact_tool_input_for_display(
    name: &str,
    input: &serde_json::Value,
) -> serde_json::Value {
    let obj = |pairs: Vec<(&str, serde_json::Value)>| {
        let mut map = serde_json::Map::new();
        for (key, value) in pairs {
            if !value.is_null() {
                map.insert(key.to_string(), value);
            }
        }
        serde_json::Value::Object(map)
    };

    let mut compact = match crate::tui::ui::tools_ui::canonical_tool_name(name) {
        // Unlike an optional technical summary, the source is the codemode
        // card's body. Keep it on insertion and subsequent snapshot compaction
        // so completed calls and restored history render the same preview.
        "codemode" => obj(vec![(
            "code",
            input
                .get("code")
                .filter(|value| value.is_string())
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )]),
        "bash" => obj(vec![(
            "command",
            input
                .get("command")
                .and_then(|v| v.as_str())
                .map(|s| {
                    const LIMIT: usize = 160;
                    let command = if s.len() > LIMIT {
                        format!("{}…", crate::util::truncate_str(s, LIMIT - '…'.len_utf8()))
                    } else {
                        s.to_string()
                    };
                    serde_json::Value::String(command)
                })
                .unwrap_or(serde_json::Value::Null),
        )]),
        "read" => obj(vec![
            (
                "file_path",
                input
                    .get("file_path")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "start_line",
                input
                    .get("start_line")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "end_line",
                input
                    .get("end_line")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "offset",
                input
                    .get("offset")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "limit",
                input
                    .get("limit")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "write" | "edit" | "multiedit" => obj(vec![(
            "file_path",
            input
                .get("file_path")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )]),
        "patch" | "apply_patch" => {
            let file_path = input.get("file_path").cloned().or_else(|| {
                input
                    .get("patch_text")
                    .and_then(|v| v.as_str())
                    .and_then(|patch_text| {
                        match crate::tui::ui::tools_ui::edit_render_name(name, input) {
                            "apply_patch" => {
                                crate::tui::ui::tools_ui::extract_apply_patch_primary_file(
                                    patch_text,
                                )
                            }
                            "patch" => {
                                crate::tui::ui::tools_ui::extract_unified_patch_primary_file(
                                    patch_text,
                                )
                            }
                            _ => None,
                        }
                    })
                    .map(serde_json::Value::String)
            });
            obj(vec![(
                "file_path",
                file_path.unwrap_or(serde_json::Value::Null),
            )])
        }
        "glob" => obj(vec![(
            "pattern",
            input
                .get("pattern")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )]),
        // Web/search tools: keep the URL/query so the transcript row still
        // shows what was fetched or searched after storage compaction.
        "webfetch" => obj(vec![(
            "url",
            input
                .get("url")
                .and_then(|v| v.as_str())
                .map(|s| serde_json::Value::String(crate::util::truncate_str(s, 200).to_string()))
                .unwrap_or(serde_json::Value::Null),
        )]),
        "websearch" | "web_search" | "codesearch" | "session_search" | "conversation_search" => {
            obj(vec![(
                "query",
                input
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 200).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            )])
        }
        "open" => obj(vec![
            (
                "action",
                input
                    .get("action")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "target",
                input
                    .get("target")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 200).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "grep" => obj(vec![
            (
                "pattern",
                input
                    .get("pattern")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "path",
                input
                    .get("path")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "agentgrep" => obj(vec![
            (
                "mode",
                input
                    .get("mode")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "query",
                input
                    .get("query")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "terms",
                input
                    .get("terms")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "memory" => obj(vec![
            (
                "action",
                input
                    .get("action")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "category",
                input
                    .get("category")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "tag",
                input.get("tag").cloned().unwrap_or(serde_json::Value::Null),
            ),
            (
                "query",
                input
                    .get("query")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "content",
                input
                    .get("content")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 240).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        // Swarm rows: keep the action and routing fields so the transcript
        // summary ("spawn '...'", "dm → worker-1", ...) survives compaction.
        "swarm" => obj(vec![
            (
                "action",
                input
                    .get("action")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "to_session",
                input
                    .get("to_session")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "target_session",
                input
                    .get("target_session")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "channel",
                input
                    .get("channel")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "working_dir",
                input
                    .get("working_dir")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "task_id",
                input
                    .get("task_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "prompt",
                input
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 160).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "message",
                input
                    .get("message")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 160).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        // Gmail/browser rows: keep the action plus the small routing fields
        // that get_tool_summary_with_budget renders, so the transcript summary
        // survives storage compaction and session reload.
        "gmail" => obj(vec![
            (
                "action",
                input
                    .get("action")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "query",
                input
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 200).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "message_id",
                input
                    .get("message_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "thread_id",
                input
                    .get("thread_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "draft_id",
                input
                    .get("draft_id")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "to",
                input.get("to").cloned().unwrap_or(serde_json::Value::Null),
            ),
            (
                "subject",
                input
                    .get("subject")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 120).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            // Keep the draft/send body so the Gmail draft card still renders
            // its content after storage compaction (previously dropped, which
            // made every reloaded draft card show "(empty body)").
            (
                "body",
                input
                    .get("body")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 4000).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "attachments",
                input
                    .get("attachments")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "browser" => obj(vec![
            (
                "action",
                input
                    .get("action")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "url",
                input
                    .get("url")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 200).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "selector",
                input
                    .get("selector")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        serde_json::Value::String(crate::util::truncate_str(s, 120).to_string())
                    })
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "format",
                input
                    .get("format")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null),
            ),
            (
                "key",
                input.get("key").cloned().unwrap_or(serde_json::Value::Null),
            ),
        ]),
        "batch" => {
            let tool_calls = input
                .get("tool_calls")
                .and_then(|v| v.as_array())
                .map(|calls| {
                    calls
                        .iter()
                        .map(|call| {
                            let raw_name = call
                                .get("tool")
                                .or_else(|| call.get("name"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("?");
                            let params = crate::tui::ui::tools_ui::batch_subcall_params(call);
                            let intent =
                                crate::tui::ui::tools_ui::batch_subcall_intent(call, &params);
                            let compacted = compact_tool_input_for_display(raw_name, &params);
                            let mut entry = serde_json::Map::new();
                            entry.insert(
                                "tool".to_string(),
                                serde_json::Value::String(raw_name.to_string()),
                            );
                            if let Some(intent) = intent {
                                entry.insert(
                                    "intent".to_string(),
                                    serde_json::Value::String(intent),
                                );
                            }
                            if let Some(compacted_obj) = compacted.as_object() {
                                for (key, value) in compacted_obj {
                                    entry.insert(key.clone(), value.clone());
                                }
                            }
                            serde_json::Value::Object(entry)
                        })
                        .collect::<Vec<_>>()
                })
                .map(serde_json::Value::Array)
                .unwrap_or(serde_json::Value::Null);
            obj(vec![("tool_calls", tool_calls)])
        }
        // Generic fallback: keep the action field (when present) so
        // action-shaped tool rows still render a summary after reload.
        _ => obj(vec![(
            "action",
            input
                .get("action")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )]),
    };
    jcode_tui_tool_display::retain_null_argument_context(name, input, &mut compact);
    compact
}
