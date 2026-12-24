// Purpose: Route channel notifications to the owning session and hold them until the owner is known.
// Invariants: A message is dropped when the project approval or configuration changed or the server did not declare the channel capability.
// Outbound module/file tree:
// crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mcp/project_approval.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/mcp/protocol/load.rs
// ├── external: regex [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mcp/client/channel.rs
// ├── crates/jcode-base/src/mcp/channel_project_tests.rs
// └── crates/jcode-base/src/mcp/client.rs
use super::super::protocol::{CLAUDE_CHANNEL_CAPABILITY, McpServerConfig, ServerCapabilities};
use serde_json::Value;

/// Messages kept while no session owns the server yet.
pub(super) const MAX_PENDING_MESSAGES: usize = 256;

/// Where `notifications/claude/channel` messages go. Messages that arrive
/// before the owning session is known wait in `pending`.
#[derive(Default)]
pub(super) struct ChannelRoute {
    pub(super) owner: Option<String>,
    pub(super) pending: Vec<String>,
    pub(super) project: Option<(std::path::PathBuf, McpServerConfig)>,
}

impl ChannelRoute {
    pub(super) fn project_is_current(&self, server: &str) -> bool {
        self.project.as_ref().is_none_or(|(root, config)| {
            let current = super::super::McpConfig::load_for_dir(Some(root));
            super::super::McpConfig::project_server_state(root, server)
                == super::super::ProjectServerState::Approved
                && current.servers.get(server) == Some(config)
                && current
                    .sources
                    .get(server)
                    .is_some_and(|source| super::super::is_project_mcp_source(source))
        })
    }
}

const CLAUDE_CHANNEL_METHOD: &str = "notifications/claude/channel";

pub(super) fn publish_channel_message(session_id: &str, notification: String) {
    crate::bus::Bus::global().publish(crate::bus::BusEvent::PeerMessageReceived(
        crate::bus::PeerMessageReceived {
            session_id: session_id.to_string(),
            notification,
        },
    ));
}

/// Peer text must not close its own block or open another one, or it could
/// pose as text from the user.
fn neutralize_channel_tags(text: &str) -> std::borrow::Cow<'_, str> {
    static CHANNEL_TAG: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)<(\s*/?\s*channel)").expect("valid channel tag pattern")
    });
    CHANNEL_TAG.replace_all(text, "&lt;$1")
}

/// Render a channel push the way Claude Code shows it to the model, so server
/// instructions that refer to `<channel source=...>` blocks still apply.
fn format_channel_message(server: &str, params: Option<&Value>) -> String {
    let attr = |value: &str| {
        neutralize_channel_tags(&value.replace('&', "&amp;").replace('"', "&quot;")).into_owned()
    };
    let mut tag = format!("<channel source=\"{}\"", attr(server));
    if let Some(meta) = params
        .and_then(|p| p.get("meta"))
        .and_then(Value::as_object)
    {
        for (key, value) in meta {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_string);
            tag.push_str(&format!(" {}=\"{}\"", attr(key), attr(&value)));
        }
    }
    let content = params
        .and_then(|p| p.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let content = neutralize_channel_tags(content);
    format!("{tag}>\n{content}\n</channel>")
}

pub(super) fn handle_server_notification(
    server: &str,
    line: &str,
    capabilities: &std::sync::RwLock<ServerCapabilities>,
    route: &std::sync::Mutex<ChannelRoute>,
) {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if message.get("method").and_then(Value::as_str) != Some(CLAUDE_CHANNEL_METHOD) {
        return;
    }
    if !capabilities
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .is_channel_server()
    {
        crate::logging::warn(&format!(
            "MCP [{server}]: ignoring channel message from a server that did not declare {CLAUDE_CHANNEL_CAPABILITY}"
        ));
        return;
    }
    let notification = format_channel_message(server, message.get("params"));
    let mut route = route
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !route.project_is_current(server) {
        route.pending.clear();
        crate::logging::warn(
            "MCP channel notification rejected after project approval or configuration changed",
        );
        return;
    }
    match route.owner.clone() {
        Some(owner) => publish_channel_message(&owner, notification),
        None => {
            if route.pending.len() >= MAX_PENDING_MESSAGES {
                route.pending.remove(0);
                crate::logging::warn(&format!(
                    "MCP [{server}]: dropped the oldest channel message, {MAX_PENDING_MESSAGES} are waiting for a session"
                ));
            }
            route.pending.push(notification);
        }
    }
}
