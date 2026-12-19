//! Purpose: Map daemon text, reasoning, todo and tool events to ACP session updates.
//! Invariants: Tool input buffers remain keyed by call ID and incomplete JSON is never emitted.
//! Outbound module/file tree:
//! src/cli/acp/event_mapper.rs
//! ├── src/cli/acp.rs
//! ├── src/cli/commands.rs
//! └── external: serde_json [runtime]
//! Inbound consuming file tree:
//! src/cli/acp/event_mapper.rs
//! └── src/cli/acp.rs
use super::*;
pub(super) struct EventMapper {
    pub(super) session_id: String,
    profile: AcpProfile,
    pub(super) client: AcpClientCapabilities,
    pub(super) activity: Arc<std::sync::Mutex<SessionActivity>>,
    tool_contents: HashMap<String, Vec<Value>>,
    current_tool_id: Option<String>,
    pub(super) tool_inputs: HashMap<String, String>,
    /// ACP `messageId` of the model response being streamed; see `observe_boundary`.
    message_id: Option<String>,
    /// Whether the current message showed assistant text, not only thoughts.
    message_has_text: bool,
    /// The session's ACP `mcpServers` names, to show an aliased `mcp` call's real server.
    mcp_servers: Vec<String>,
}
impl EventMapper {
    pub(super) fn new(session_id: String, profile: AcpProfile) -> Self {
        Self {
            session_id,
            profile,
            client: AcpClientCapabilities::default(),
            activity: Arc::default(),
            current_tool_id: None,
            tool_inputs: HashMap::new(),
            message_id: None,
            message_has_text: false,
            mcp_servers: Vec::new(),
            tool_contents: HashMap::new(),
        }
    }
    // shortcut: sees only the client's mcpServers, not the user's own MCP config,
    // so a user-defined `t3` server would still show as `t3-code`.
    pub(super) fn with_mcp_servers(mut self, servers: &AcpMcpServers) -> Self {
        self.mcp_servers = servers.keys().cloned().collect();
        self
    }
    /// A model response ends at a tool call, a new provider call, a retry, an
    /// injected steer or the end of a turn. The next text or thought then gets
    /// a new ACP `messageId`, so clients start a new message instead of
    /// running the reply on from the last one. Thought and text of one
    /// response share the id; T3 keeps a segment per kind and id.
    pub(super) fn observe_boundary(&mut self, event: &ServerEvent) {
        if matches!(
            event,
            ServerEvent::ToolStart { .. }
                | ServerEvent::KvCacheRequest { .. }
                | ServerEvent::RetryRollback { .. }
                | ServerEvent::MessageEnd { .. }
                | ServerEvent::SoftInterruptInjected { .. }
                | ServerEvent::Done { .. }
                | ServerEvent::Error { .. }
                | ServerEvent::TurnStopped { .. }
                | ServerEvent::Interrupted
        ) {
            self.message_id = None;
            self.message_has_text = false;
        }
    }
    /// ACP cannot retract streamed chunks. When a retry or an account
    /// failover restarts a reply that already showed text, close the partial
    /// message with a note; the replay arrives as a new message. Thoughts alone
    /// get no note: no partial reply precedes it. Call before `observe_boundary`.
    pub(super) fn retry_note(&mut self, event: &ServerEvent) -> Option<Value> {
        (matches!(event, ServerEvent::RetryRollback { .. }) && self.message_has_text).then(|| {
            self.with_message_id(agent_message_chunk(
                "\n\n(Interrupted; the reply restarts below.)".into(),
            ))
        })
    }
    fn with_message_id(&mut self, mut chunk: Value) -> Value {
        let id = self
            .message_id
            .get_or_insert_with(|| crate::id::new_id("msg"));
        chunk["messageId"] = json!(id);
        chunk
    }
    pub(super) fn map_event(&mut self, event: ServerEvent) -> Vec<Value> {
        let event = super::super::commands::unwrap_turn_event(event);
        let note = self.retry_note(&event);
        self.observe_boundary(&event);
        if let Some(note) = note {
            return vec![note];
        }
        match event {
            ServerEvent::TextDelta { text } | ServerEvent::TextReplace { text } => {
                self.message_has_text |= !text.is_empty();
                vec![self.with_message_id(agent_message_chunk(text))]
            }
            ServerEvent::TextSuffixReplace { new_text, .. } => {
                self.message_has_text = true;
                vec![self.with_message_id(agent_message_chunk(format!("\n{new_text}")))]
            }
            ServerEvent::ReasoningDelta { text } if !text.is_empty() => {
                vec![self.with_message_id(
                    json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":text}}),
                )]
            }
            ServerEvent::Todos {
                session_id,
                payload,
                ..
            } if session_id == self.session_id => match serde_json::from_str::<Value>(&payload) {
                Ok(snapshot) => plan_update(&snapshot).into_iter().collect(),
                Err(error) => {
                    crate::logging::warn(&format!(
                        "ACP todo snapshot for {} was invalid: {error}",
                        self.session_id
                    ));
                    Vec::new()
                }
            },
            ServerEvent::ToolStart { id, name } => {
                self.current_tool_id = Some(id.clone());
                self.tool_inputs.entry(id.clone()).or_default();
                let mut update = tool_update("tool_call", &id, &name);
                update["status"] = "pending".into();
                vec![update]
            }
            ServerEvent::ToolInput { id, delta } => {
                let Some(id) = id.or_else(|| self.current_tool_id.clone()) else {
                    return vec![];
                };
                let buffer = self.tool_inputs.entry(id.clone()).or_default();
                buffer.push_str(&delta);
                let Some(input) = parse_json_object(buffer) else {
                    return vec![];
                };
                vec![json!({"sessionUpdate":"tool_call_update","toolCallId":id,"rawInput":input})]
            }
            ServerEvent::ToolExec { id, name } => {
                self.current_tool_id = Some(id.clone());
                let mut update = tool_update("tool_call_update", &id, &name);
                update["status"] = "in_progress".into();
                let Some(mut input) = self.tool_inputs.get(&id).and_then(|s| parse_json_object(s))
                else {
                    return vec![update];
                };
                let kind = tool_kind(&name);
                if let Some(locations) = tool_locations(kind, &input) {
                    update["locations"] = locations;
                }
                let diffs = edit_diffs(kind, &input);
                if !diffs.is_empty() {
                    update["content"] = diffs.into();
                }
                // Claude Code's TodoWrite carries the whole list; jcode's own todo tool
                // reaches the plan through the daemon's todo snapshot instead.
                let plan = name
                    .eq_ignore_ascii_case("todowrite")
                    .then(|| plan_update(&input))
                    .flatten();
                self.mark_mcp_call(&mut update, &name, &mut input);
                update["rawInput"] = input;
                std::iter::once(update).chain(plan).collect()
            }
            ServerEvent::ToolDone {
                id,
                name,
                output,
                error,
            } => {
                let kind = tool_kind(&name);
                let mut input = self
                    .tool_inputs
                    .remove(&id)
                    .and_then(|s| parse_json_object(&s));
                let mut update = tool_update("tool_call_update", &id, &name);
                update["status"] = if error.is_some() {
                    "failed"
                } else {
                    "completed"
                }
                .into();
                // A completed update replaces the content list, so an edit keeps its diff here.
                let mut content = match (&input, &error) {
                    (Some(input), None) => edit_diffs(kind, input),
                    _ => Vec::new(),
                };
                content.push(json!({"type":"content","content":{"type":"text","text":output}}));
                self.tool_contents.insert(id.clone(), content.clone());
                update["content"] = content.into();
                if let Some(input) = &mut input {
                    self.mark_mcp_call(&mut update, &name, input);
                    if let Some(locations) = tool_locations(kind, input) {
                        update["locations"] = locations;
                    }
                }
                update["rawOutput"] = json!({"output":output,"error":error});
                vec![update]
            }
            ServerEvent::GeneratedImage {
                id,
                path,
                output_format,
                revised_prompt,
                ..
            } => {
                let content = vec![tool_text_content(&format!(
                    "Generated image: {path} ({output_format}){}",
                    revised_prompt
                        .map_or_else(String::new, |prompt| format!("\nRevised prompt: {prompt}"))
                ))];
                self.tool_contents.insert(id.clone(), content.clone());
                vec![json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": id,
                    "status": "completed",
                    "content": content,
                })]
            }
            ServerEvent::SidePaneImages { session_id, images } if session_id == self.session_id => {
                self.map_images(images)
            }
            ServerEvent::Compaction { trigger, .. } if self.profile.is_extended() => {
                vec![agent_message_chunk(format!(
                    "\n[Jcode compacted context: {trigger}]\n"
                ))]
            }
            ServerEvent::SessionRenamed { display_title, .. } => {
                vec![json!({"sessionUpdate":"session_info_update","title":display_title})]
            }
            // A failed turn the client did not start (a background wake) has no
            // prompt to fail; without this its error would vanish.
            ServerEvent::Error { message, .. } => {
                vec![
                    self.with_message_id(agent_message_chunk(format!(
                        "\n[Jcode error: {message}]\n"
                    ))),
                ]
            }
            ServerEvent::McpStatus { servers } if self.profile.is_extended() => {
                vec![agent_message_chunk(format!(
                    "\n[Jcode MCP status: {}]\n",
                    servers.join(", ")
                ))]
            }
            ServerEvent::Notification {
                from_session,
                from_name,
                notification_type,
                message,
            } => self.map_notification(
                &from_session,
                from_name.as_deref(),
                &notification_type,
                &message,
            ),
            _ => vec![],
        }
    }

    /// Forward tool-produced images (for example `read` on a PNG, or a
    /// provider-generated image) as native ACP image content. The daemon only
    /// carries the pixels on `side_pane_images`, so dropping that event leaves
    /// ACP clients with nothing but the tool's text.
    ///
    /// Images anchored to a known tool call extend that call's content. ACP
    /// `tool_call_update.content` replaces the collection, so the earlier text
    /// is resent alongside the image. Unanchored images become message chunks.
    /// Prompt images came from the client and are not echoed back.
    fn map_images(&mut self, images: Vec<crate::session::RenderedImage>) -> Vec<Value> {
        let mut updates = Vec::new();
        let mut touched_tools: Vec<String> = Vec::new();
        for image in images {
            if matches!(image.source, crate::session::RenderedImageSource::UserInput) {
                continue;
            }
            let block = json!({
                "type": "image",
                "data": image.data,
                "mimeType": image.media_type,
            });
            if let Some(crate::session::RenderedImageAnchor::ToolCall { id }) = image.anchor
                && let Some(content) = self.tool_contents.get_mut(&id)
            {
                content.push(json!({ "type": "content", "content": block }));
                if !touched_tools.contains(&id) {
                    touched_tools.push(id);
                }
            } else {
                updates.push(json!({
                    "sessionUpdate": "agent_message_chunk",
                    "content": block,
                }));
            }
        }
        for id in touched_tools {
            if let Some(content) = self.tool_contents.get(&id) {
                updates.push(json!({
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": id,
                    "content": content,
                }));
            }
        }
        updates
    }
}
fn parse_json_object(input: &str) -> Option<Value> {
    let Ok(value) = serde_json::from_str::<Value>(input) else {
        return None;
    };
    value.as_object()?;
    Some(value)
}
/// `mcp__<server>__<tool>`, the name Claude Code and jcode give MCP tools.
fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?
        .split_once("__")
        .filter(|(server, tool)| !server.is_empty() && !tool.is_empty())
}
/// Fields every tool update repeats. ACP has no typed MCP calls, so an MCP tool
/// also names itself in `_meta.toolName`, which T3 reads to show it as one.
fn tool_update(session_update: &str, id: &str, name: &str) -> Value {
    let mut update = json!({"sessionUpdate":session_update,"toolCallId":id,"title":tool_title(name),"kind":tool_kind(name)});
    if mcp_parts(name).is_some() {
        update["_meta"] = json!({"toolName":name});
    }
    update
}
impl EventMapper {
    /// jcode's `mcp` tool (action `call`) names the target in `rawInput.server`/`tool`;
    /// T3 shows it as that MCP tool only when `_meta.is_mcp_tool_call` is true. The
    /// server is renamed as execution renames it, so `t3` shows as T3's `t3-code`.
    fn mark_mcp_call(&self, update: &mut Value, name: &str, input: &mut Value) {
        let call = match name {
            "mcp" => input.get("action").and_then(Value::as_str) == Some("call"),
            "mcp_call" => true,
            _ => false,
        };
        let Some(server) = input.get("server").and_then(Value::as_str).filter(|_| call) else {
            return;
        };
        if !input.get("tool").is_some_and(Value::is_string) {
            return;
        }
        if let Some(alias) = crate::tool::mcp::server_alias(server, |name| {
            self.mcp_servers.iter().any(|server| server == name)
        }) {
            input["server"] = alias.into();
        }
        update["_meta"] = json!({"is_mcp_tool_call": true});
    }
}
fn tool_title(name: &str) -> String {
    if let Some((server, tool)) = mcp_parts(name) {
        return format!("{server}: {tool}");
    }
    match name.to_ascii_lowercase().as_str() {
        "bash" => "Running shell command".into(),
        "read" => "Reading file".into(),
        "write" | "edit" | "multiedit" | "notebookedit" | "patch" | "apply_patch" | "replace" => {
            "Editing files".into()
        }
        "agentgrep" | "grep" | "glob" | "ls" => "Searching workspace".into(),
        "webfetch" | "websearch" => "Fetching web content".into(),
        "todo" | "todowrite" => "Updating plan".into(),
        "task" | "agent" | "subagent" => "Running subagent".into(),
        "toolsearch" => "Loading tools".into(),
        "bg" => "Managing background tasks".into(),
        "skill_manage" => "Loading skill".into(),
        "swarm" => "Coordinating agents".into(),
        "codemode" => "Running script".into(),
        _ => name.replace('_', " "),
    }
}
/// ACP tool kind. Matching ignores case: Claude Code names its tools `Bash`, `Read`, ...
pub(crate) fn tool_kind(name: &str) -> &'static str {
    match name.to_ascii_lowercase().as_str() {
        "read" => "read",
        "write" | "edit" | "multiedit" | "notebookedit" | "patch" | "apply_patch" | "replace" => {
            "edit"
        }
        "bash" | "bg" | "selfdev" | "codemode" => "execute",
        "agentgrep" | "grep" | "glob" | "ls" | "session_search" | "conversation_search" => "search",
        "webfetch" | "websearch" | "codesearch" | "browser" => "fetch",
        "skill_manage" => "read",
        "todo" | "todowrite" => "think",
        _ => "other",
    }
}
/// The file a read or edit tool touches, as ACP `locations`.
fn tool_locations(kind: &str, input: &Value) -> Option<Value> {
    if !matches!(kind, "read" | "edit") {
        return None;
    }
    let path = ["file_path", "notebook_path", "path"]
        .iter()
        .find_map(|key| input.get(*key)?.as_str())?;
    let mut location = json!({"path":path});
    // jcode's read takes `start_line`, Claude Code's Read an `offset` line.
    if let Some(line) = ["start_line", "offset"]
        .iter()
        .find_map(|key| input.get(*key)?.as_u64())
    {
        location["line"] = line.into();
    }
    Some(json!([location]))
}
/// ACP `diff` content for edit tools whose input holds the text: `edits` arrays
/// (jcode `edit`, Claude Code `MultiEdit`), a single `old_string`/`new_string`
/// (Claude Code `Edit`), or a whole-file `content` (`write`/`Write`). Patches and
/// notebook edits carry no old/new text pair and get none.
fn edit_diffs(kind: &str, input: &Value) -> Vec<Value> {
    let Some(path) = input
        .get("file_path")
        .and_then(Value::as_str)
        .filter(|_| kind == "edit")
    else {
        return Vec::new();
    };
    if let Some(content) = input.get("content").and_then(Value::as_str) {
        // shortcut: the overwritten text is unknown, so a rewrite shows as a new file.
        return vec![json!({"type":"diff","path":path,"newText":content})];
    }
    let edits = match input.get("edits").and_then(Value::as_array) {
        Some(edits) => edits.iter().collect(),
        None => vec![input],
    };
    edits
        .into_iter()
        .filter_map(|edit| {
            let old = edit.get("old_string")?.as_str()?;
            let new = edit.get("new_string")?.as_str()?;
            Some(json!({"type":"diff","path":path,"oldText":old,"newText":new}))
        })
        .collect()
}
/// ACP `plan` from a `todos` list: jcode's todo snapshot or Claude Code's TodoWrite input.
fn plan_update(value: &Value) -> Option<Value> {
    let entries: Vec<Value> = value
        .get("todos")?
        .as_array()?
        .iter()
        .filter_map(|todo| {
            let content = todo.get("content")?.as_str()?;
            // ACP has three states; a cancelled todo is no longer pending work.
            let status = match todo.get("status").and_then(Value::as_str) {
                Some("in_progress") => "in_progress",
                Some("completed" | "cancelled") => "completed",
                _ => "pending",
            };
            let priority = todo
                .get("priority")
                .and_then(Value::as_str)
                .filter(|priority| matches!(*priority, "high" | "low"))
                .unwrap_or("medium");
            Some(json!({"content":content,"priority":priority,"status":status}))
        })
        .collect();
    Some(json!({"sessionUpdate":"plan","entries":entries}))
}

fn tool_text_content(text: &str) -> Value {
    json!({
        "type": "content",
        "content": {
            "type": "text",
            "text": text,
        }
    })
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod image_tests;
