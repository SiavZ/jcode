// Purpose: Derive subagent and background task notifications from daemon events.
// Invariants: Only changed subagent records are sent. Task state survives a reconnect.
// Outbound module/file tree:
// src/cli/acp/jcode_ext/observer.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── src/cli/acp/jcode_ext.rs
use super::*;
use crate::protocol::SwarmMemberStatus;

#[derive(Default)]
pub(super) struct Observer {
    /// Subagent tool calls in flight: call id -> (tool name, streamed input).
    tools: HashMap<String, (String, String)>,
    /// Last subagent record sent per swarm member, to send only changes.
    members: HashMap<String, Value>,
    /// Claude Code agents launched in the background: agentId -> (call id, tool name).
    /// They finish as a background task with the same id.
    background_agents: HashMap<String, (String, String)>,
    /// Background tasks reported running and not yet ended: T3's running roster.
    running_tasks: std::collections::HashSet<String>,
}

impl SessionExt {
    /// Task ids belong to the ACP session. Request ids belong to the socket.
    pub(in crate::cli::acp) fn reattached(&self) -> Self {
        Self {
            observer: Arc::clone(&self.observer),
            ..Self::default()
        }
    }

    /// Whether this session reported `child` as one of its swarm workers.
    pub(in crate::cli::acp) fn reports_worker(&self, child: &str) -> bool {
        self.observer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .members
            .contains_key(child)
    }

    /// Whether a background task this session reported running has not ended.
    pub(in crate::cli::acp) fn reports_running_task(&self) -> bool {
        !self
            .observer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .running_tasks
            .is_empty()
    }

    /// Derive subagent and background-task notifications from one daemon event.
    pub(in crate::cli::acp) fn observe(&self, session_id: &str, event: &ServerEvent) -> Vec<Note> {
        let mut observer = self.observer.lock().unwrap_or_else(|e| e.into_inner());
        match event {
            ServerEvent::ToolStart { id, name } if is_subagent_tool(name) => {
                observer
                    .tools
                    .insert(id.clone(), (name.clone(), String::new()));
                vec![]
            }
            ServerEvent::ToolInput {
                id: Some(id),
                delta,
            } => {
                if let Some((_, input)) = observer.tools.get_mut(id) {
                    input.push_str(delta);
                }
                vec![]
            }
            ServerEvent::ToolExec { id, .. } => {
                let Some((name, input)) = observer.tools.get(id) else {
                    return vec![];
                };
                let input: Value = serde_json::from_str(input).unwrap_or(Value::Null);
                let title = ["description", "subagent_type"]
                    .iter()
                    .find_map(|key| input[key].as_str())
                    .unwrap_or("Subagent");
                let mut params = json!({"sessionId":session_id,"subagentId":id,"source":"tool",
                    "toolName":name,"parentToolCallId":id,"title":title,"status":"running"});
                copy_str(&input, "prompt", &mut params, "prompt");
                copy_str(&input, "subagent_type", &mut params, "agentType");
                copy_str(&input, "model", &mut params, "model");
                vec![(SUBAGENTS, "_jcode/subagent", params)]
            }
            ServerEvent::ToolDone {
                id, output, error, ..
            } => {
                let Some((name, _)) = observer.tools.remove(id) else {
                    return vec![];
                };
                // A background launch only acknowledges the start; the agent keeps running.
                if error.is_none()
                    && let Some(agent) = async_agent_id(output)
                {
                    observer
                        .background_agents
                        .insert(agent.to_owned(), (id.clone(), name));
                    return vec![];
                }
                let status = if error.is_some() {
                    "failed"
                } else {
                    "completed"
                };
                let mut params = json!({"sessionId":session_id,"subagentId":id,"source":"tool",
                    "toolName":name,"parentToolCallId":id,"status":status,
                    "result":subagent_report(output)});
                if let Some(error) = error {
                    params["error"] = json!(error);
                }
                vec![(SUBAGENTS, "_jcode/subagent", params)]
            }
            ServerEvent::SwarmStatus { members } => {
                let mut notes: Vec<Note> = members
                    .iter()
                    .filter(|m| {
                        m.session_id != session_id
                            && m.report_back_to_session_id.as_deref() == Some(session_id)
                    })
                    .filter_map(|member| {
                        let params = swarm_subagent(session_id, member);
                        let last = observer.members.get(&member.session_id);
                        (last != Some(&params)).then(|| {
                            observer
                                .members
                                .insert(member.session_id.clone(), params.clone());
                            (SUBAGENTS, "_jcode/subagent", params)
                        })
                    })
                    .collect();
                // A stopped worker leaves the swarm without a last status. Only a
                // snapshot of this session's own swarm (it lists this session)
                // shows who left: an idle worker finished, a busy one was cancelled.
                if members.iter().any(|m| m.session_id == session_id) {
                    let gone: Vec<String> = observer
                        .members
                        .keys()
                        .filter(|id| !members.iter().any(|m| &m.session_id == *id))
                        .cloned()
                        .collect();
                    for id in gone {
                        let Some(mut params) = observer.members.remove(&id) else {
                            continue;
                        };
                        let status = if params["status"] == "idle" {
                            "completed"
                        } else {
                            "cancelled"
                        };
                        params["status"] = json!(status);
                        params["rawStatus"] = json!("removed");
                        if let Some(detail) =
                            params.as_object_mut().and_then(|p| p.remove("progress"))
                        {
                            params["result"] = detail;
                        }
                        notes.push((SUBAGENTS, "_jcode/subagent", params));
                    }
                }
                notes
            }
            ServerEvent::Notification { message, .. } => {
                let Some(task) = background_task(session_id, message) else {
                    return vec![];
                };
                let mut notes = Vec::new();
                let status = task["status"].as_str().unwrap_or("");
                if let Some(id) = task["taskId"].as_str() {
                    if status == "running" {
                        observer.running_tasks.insert(id.to_owned());
                    } else {
                        observer.running_tasks.remove(id);
                    }
                }
                if matches!(status, "completed" | "failed")
                    && let Some((call, name)) = task["taskId"]
                        .as_str()
                        .and_then(|agent| observer.background_agents.remove(agent))
                {
                    let mut params = json!({"sessionId":session_id,"subagentId":call,
                        "source":"tool","toolName":name,"parentToolCallId":call,"status":status});
                    if let Some(preview) = task["outputPreview"].as_str() {
                        params["result"] = json!(subagent_report(preview));
                    }
                    if let Some(failure) = task["failureSummary"].as_str() {
                        params["error"] = json!(failure);
                    }
                    notes.push((SUBAGENTS, "_jcode/subagent", params));
                }
                notes.push((BACKGROUND_TASKS, "_jcode/background_task", task));
                notes
            }
            _ => vec![],
        }
    }
}

/// The agentId in Claude Code's acknowledgement of an `Agent` launched in the
/// background ("Async agent launched successfully. ... agentId: <id> ...").
pub(in crate::cli::acp) fn async_agent_id(output: &str) -> Option<&str> {
    if !output.starts_with("Async agent launched successfully.") {
        return None;
    }
    output
        .lines()
        .find_map(|line| line.strip_prefix("agentId: "))
        .and_then(|rest| rest.split_whitespace().next())
}

/// The subagent's own report from a Claude Code `Agent`/`Task` result. Claude
/// Code wraps it for the parent model: a tools-used note, a hand-back frame
/// that indents each report line by two spaces, and agentId and usage
/// trailers. Unwrapped the way T3's Claude adapter does
/// (`claudeSubagentResultText`); anything else is returned as it is. Only the
/// notification changes: the parent model got Claude Code's own copy.
fn subagent_report(output: &str) -> String {
    const NOTE: (&str, &str) = (
        "<tools-used-before-summary>",
        "</tools-used-before-summary>",
    );
    const FRAME: &str = "[Subagent hand-back] The text below is the final report of a subagent ";
    let mut text = output;
    if let Some((note, rest)) = text
        .trim_start()
        .strip_prefix(NOTE.0)
        .and_then(|rest| rest.split_once(NOTE.1))
        && !note.contains('<')
    {
        text = rest.trim_start();
    }
    // `<usage>…</usage>` closes the result, the agentId line comes before it.
    if let Some(start) = text.rfind("<usage>")
        && (start == 0 || text[..start].ends_with('\n'))
        && text[start + 7..]
            .trim_end()
            .strip_suffix("</usage>")
            .is_some_and(|body| !body.contains('<'))
    {
        text = text[..start].strip_suffix('\n').unwrap_or(&text[..start]);
    }
    let trimmed = text.trim_end();
    let (head, last) = trimmed.rsplit_once('\n').unwrap_or(("", trimmed));
    if let Some(agent) = last
        .strip_prefix("agentId: ")
        .and_then(|rest| rest.split_once(' '))
        .map(|(agent, _)| agent)
        && last.contains(&format!("(use SendMessage with to: '{agent}'"))
        && last.ends_with(')')
    {
        text = head;
    }
    let Some(report) = text
        .strip_prefix(FRAME)
        .and_then(|rest| rest.split_once('\n'))
        .filter(|(frame, _)| frame.ends_with(" The report follows:"))
        .map(|(_, report)| report)
    else {
        return text.to_string();
    };
    report
        .split('\n')
        .map(|line| line.strip_prefix("  ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn copy_str(from: &Value, key: &str, to: &mut Value, as_key: &str) {
    if let Some(value) = from[key].as_str().filter(|v| !v.is_empty()) {
        to[as_key] = json!(value);
    }
}

/// Swarm status words collapsed to the lifecycle T3 renders.
fn subagent_status(raw: &str) -> &'static str {
    match raw {
        "completed" | "done" => "completed",
        "failed" | "crashed" => "failed",
        "stopped" | "cancelled" | "closed" | "disconnected" => "cancelled",
        "ready" | "idle" => "idle",
        _ => "running",
    }
}

/// Only fields that change with the member's lifecycle, so the 5-second status
/// refresh does not resend an unchanged member.
fn swarm_subagent(session_id: &str, m: &SwarmMemberStatus) -> Value {
    let title = m
        .task_label
        .as_deref()
        .or(m.friendly_name.as_deref())
        .unwrap_or("Subagent");
    // T3 shows detail as progress while running and as the result once terminal.
    let status = subagent_status(&m.status);
    let mut params = json!({"sessionId":session_id,"subagentId":m.session_id,"source":"swarm",
        "childSessionId":m.session_id,"title":title,"status":status,
        "rawStatus":m.status});
    let detail_key = if matches!(status, "running" | "idle") {
        "progress"
    } else {
        "result"
    };
    let fields = [
        ("name", m.friendly_name.as_deref()),
        (detail_key, m.detail.as_deref()),
        ("role", m.role.as_deref()),
        ("model", m.runtime.model.as_deref()),
        ("provider", m.runtime.provider.as_deref()),
    ];
    for (key, value) in fields {
        if let Some(value) = value {
            params[key] = json!(value);
        }
    }
    if let Some((done, total)) = m.todo_progress {
        params["todoProgress"] = json!({"completed": done, "total": total});
    }
    params
}
