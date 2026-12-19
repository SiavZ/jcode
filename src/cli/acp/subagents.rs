//! Purpose: Client capability negotiation and the session-scoped state that outlives a
//! single prompt: the ACP `subagent_update` roster derived from swarm status and
//! from the provider's own in-process subagents.

use super::*;
use crate::protocol::SwarmMemberStatus;
use std::collections::HashSet;

/// Optional ACP v1 client capabilities that gate agent-sent session updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AcpClientCapabilities {
    /// `clientCapabilities.subagents: {}`. ACP v1 agents MUST NOT send
    /// `subagent_update` unless the client advertised it.
    pub(super) subagents: bool,
    /// `clientCapabilities.session.notices: {}`. Without it, notifications
    /// fall back to plain agent message chunks.
    pub(super) notices: bool,
}

impl AcpClientCapabilities {
    pub(super) fn from_initialize_params(params: &Value) -> Self {
        let capabilities = params.get("clientCapabilities");
        Self {
            subagents: capability_enabled(capabilities.and_then(|caps| caps.get("subagents"))),
            notices: capability_enabled(
                capabilities
                    .and_then(|caps| caps.get("session"))
                    .and_then(|session| session.get("notices")),
            ),
        }
    }
}

/// ACP capability objects are opt-in: omitted or `null` means unsupported and
/// an object (usually `{}`) means supported.
fn capability_enabled(value: Option<&Value>) -> bool {
    value.is_some_and(Value::is_object)
}

/// State that must survive across prompts for one ACP session.
#[derive(Debug, Default)]
pub(super) struct SessionActivity {
    subagents: HashMap<String, AnnouncedSubagent>,
    /// Native agents Claude Code launched in the background: `agentId` -> child id.
    /// They finish as a background task carrying the same id.
    native_background: HashMap<String, String>,
    /// Last daemon notification mapped, to drop identical repeats.
    pub(super) last_notification: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct AnnouncedSubagent {
    /// The session the child was announced under. ACP forbids reparenting.
    parent: String,
    title: Option<String>,
    description: Option<String>,
    state: Value,
}

/// A mapped session update. `session_id` is `None` for the mapper's own
/// session and names an announced child for nested subagent updates.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RoutedUpdate {
    pub(super) session_id: Option<String>,
    pub(super) update: Value,
}

impl RoutedUpdate {
    pub(super) fn root(update: Value) -> Self {
        Self {
            session_id: None,
            update,
        }
    }
}

impl EventMapper {
    pub(super) fn with_client_capabilities(mut self, client: AcpClientCapabilities) -> Self {
        self.client = client;
        self
    }

    pub(super) fn with_activity(
        mut self,
        activity: Arc<std::sync::Mutex<SessionActivity>>,
    ) -> Self {
        self.activity = activity;
        self
    }

    /// Map a daemon event, including updates addressed to subagent sessions.
    pub(super) fn map_event_routed(&mut self, event: ServerEvent) -> Vec<RoutedUpdate> {
        match super::super::commands::unwrap_turn_event(event) {
            ServerEvent::SwarmStatus { members } => {
                if !self.client.subagents {
                    return Vec::new();
                }
                self.activity
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .subagent_updates(&self.session_id, &members)
            }
            event => {
                // Before `map_event`: a finished tool call drops its buffered input.
                let native = self
                    .client
                    .subagents
                    .then(|| self.native_subagent(&event))
                    .flatten();
                self.map_event(event)
                    .into_iter()
                    .map(RoutedUpdate::root)
                    .chain(native)
                    .collect()
            }
        }
    }

    /// Announce or patch the native subagent a tool event belongs to. The
    /// daemon tracks these as `ProviderTask`s, which never cross the ACP
    /// socket, so their lifecycle is read from the tool call that launched
    /// them: the same events `_jcode/subagent` already observes.
    fn native_subagent(&self, event: &ServerEvent) -> Option<RoutedUpdate> {
        let mut activity = self
            .activity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let root = self.session_id.as_str();
        match event {
            ServerEvent::ToolExec { id, name } if jcode_ext::is_subagent_tool(name) => {
                let input = self
                    .tool_inputs
                    .get(id)
                    .and_then(|input| serde_json::from_str::<Value>(input).ok())
                    .unwrap_or(Value::Null);
                let (title, description) = native_labels(&input);
                activity.observe_child(
                    root,
                    root,
                    &native_child_id(id),
                    title,
                    description,
                    subagent_state("running"),
                )
            }
            ServerEvent::ToolDone {
                id,
                name,
                output,
                error,
            } if jcode_ext::is_subagent_tool(name) => {
                // A background launch only acknowledges the start; the agent keeps running.
                if error.is_none()
                    && let Some(agent) = jcode_ext::async_agent_id(output)
                {
                    activity
                        .native_background
                        .insert(agent.to_owned(), native_child_id(id));
                    return None;
                }
                let status = if error.is_some() {
                    "failed"
                } else {
                    "completed"
                };
                activity.patch_native(root, &native_child_id(id), status)
            }
            ServerEvent::Notification { message, .. } if !activity.native_background.is_empty() => {
                let task = jcode_ext::background_task(root, message)?;
                let status = task["status"].as_str()?;
                if !matches!(status, "completed" | "failed") {
                    return None;
                }
                let child = activity
                    .native_background
                    .remove(task["taskId"].as_str()?)?;
                activity.patch_native(root, &child, status)
            }
            _ => None,
        }
    }
}

/// A native subagent's child id. The prefix keeps it out of the swarm's id
/// space, where every child id is a real jcode session id.
fn native_child_id(call: &str) -> String {
    format!("native:{call}")
}

/// Roster label and role for a native subagent, from the input of the tool that
/// launched it: the task description titles the child and the agent type
/// describes it. This mirrors `subagent_labels` for swarm members.
fn native_labels(input: &Value) -> (Option<String>, Option<String>) {
    let description = non_empty(input["description"].as_str());
    let kind = non_empty(input["subagent_type"].as_str());
    match (description, kind) {
        (Some(title), kind) => (Some(title), kind),
        (None, Some(kind)) => (Some(kind), None),
        (None, None) => (Some(NATIVE_TITLE.into()), None),
    }
}

/// Title for a native subagent whose launch named neither a task nor a type.
const NATIVE_TITLE: &str = "Subagent";

impl SessionActivity {
    /// Diff a swarm snapshot against the announced roster and produce the
    /// `subagent_update`s that announce new children and patch changed ones.
    ///
    /// Only the subtree this session spawned is exposed (members whose
    /// `report_back_to_session_id` chain reaches `root`), matching the TUI's
    /// inline swarm scoping. Parents are always announced before their
    /// children, and nested children are announced on their parent's session.
    pub(super) fn subagent_updates(
        &mut self,
        root: &str,
        members: &[SwarmMemberStatus],
    ) -> Vec<RoutedUpdate> {
        let mut children_by_parent: HashMap<&str, Vec<&SwarmMemberStatus>> = HashMap::new();
        for member in members {
            if let Some(parent) = member.report_back_to_session_id.as_deref()
                && parent != member.session_id
            {
                children_by_parent.entry(parent).or_default().push(member);
            }
        }

        let mut updates = Vec::new();
        let mut visited: HashSet<&str> = HashSet::from([root]);
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(parent) = queue.pop_front() {
            let Some(children) = children_by_parent.get(parent) else {
                continue;
            };
            for member in children {
                if !visited.insert(member.session_id.as_str()) {
                    continue;
                }
                queue.push_back(member.session_id.as_str());
                if let Some(update) = self.observe_member(root, parent, member) {
                    updates.push(update);
                }
            }
        }
        updates
    }

    fn observe_member(
        &mut self,
        root: &str,
        parent: &str,
        member: &SwarmMemberStatus,
    ) -> Option<RoutedUpdate> {
        let (title, description) = subagent_labels(member);
        self.observe_child(
            root,
            parent,
            &member.session_id,
            title,
            description,
            subagent_state(&member.status),
        )
    }

    /// Patch an announced native child to a terminal `ProviderTask` status,
    /// leaving its labels alone. A child that was never announced (its launch
    /// failed before the agent ran) is announced in that terminal state.
    fn patch_native(&mut self, root: &str, child: &str, status: &str) -> Option<RoutedUpdate> {
        let (title, description) = match self.subagents.get(child) {
            Some(known) => (known.title.clone(), known.description.clone()),
            None => (Some(NATIVE_TITLE.into()), None),
        };
        self.observe_child(
            root,
            root,
            child,
            title,
            description,
            subagent_state(status),
        )
    }

    /// Announce a child once and patch it on change. `parent` is only used for
    /// the first announcement: ACP forbids reparenting, so later updates stay on
    /// the session the child was announced under.
    fn observe_child(
        &mut self,
        root: &str,
        parent: &str,
        child: &str,
        title: Option<String>,
        description: Option<String>,
        state: Value,
    ) -> Option<RoutedUpdate> {
        let mut update = serde_json::Map::new();
        update.insert("sessionUpdate".into(), json!("subagent_update"));
        update.insert("sessionId".into(), json!(child));

        let outer = match self.subagents.get_mut(child) {
            None => {
                if let Some(title) = &title {
                    update.insert("title".into(), json!(title));
                }
                if let Some(description) = &description {
                    update.insert("description".into(), json!(description));
                }
                update.insert("state".into(), state.clone());
                self.subagents.insert(
                    child.to_string(),
                    AnnouncedSubagent {
                        parent: parent.to_string(),
                        title,
                        description,
                        state,
                    },
                );
                parent.to_string()
            }
            Some(known) => {
                // Patch semantics: omitted fields are unchanged, `null` clears.
                if known.title != title {
                    update.insert("title".into(), json!(title));
                    known.title = title;
                }
                if known.description != description {
                    update.insert("description".into(), json!(description));
                    known.description = description;
                }
                if known.state != state {
                    update.insert("state".into(), state.clone());
                    known.state = state;
                }
                if update.len() == 2 {
                    return None;
                }
                known.parent.clone()
            }
        };
        Some(RoutedUpdate {
            session_id: (outer != root).then_some(outer),
            update: Value::Object(update),
        })
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Roster label and role: the friendly name titles the child and the task
/// label describes it. Without a name, the task label becomes the title.
fn subagent_labels(member: &SwarmMemberStatus) -> (Option<String>, Option<String>) {
    let name = non_empty(member.friendly_name.as_deref());
    let task = non_empty(member.task_label.as_deref());
    match (name, task) {
        (Some(name), task) => (Some(name), task),
        (None, Some(task)) => (Some(task), None),
        (None, None) => (Some(member.session_id.chars().take(8).collect()), None),
    }
}

/// Map a jcode swarm lifecycle status onto the ACP v1 subagent work state.
fn subagent_state(status: &str) -> Value {
    match status {
        "spawned" | "running" | "streaming" | "thinking" | "waiting_network" => {
            json!({ "state": "running" })
        }
        "blocked" => json!({ "state": "requires_action" }),
        "ready" => json!({ "state": "idle" }),
        "completed" | "done" => json!({ "state": "idle", "stopReason": "end_turn" }),
        "stopped" => json!({ "state": "idle", "stopReason": "cancelled" }),
        "failed" | "crashed" => json!({ "state": "idle", "stopReason": "error" }),
        _ => json!({ "state": "unknown" }),
    }
}
