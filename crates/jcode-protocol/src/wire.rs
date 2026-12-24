// Purpose: Assemble the tagged Request enum and expose session tool and account records with server event reexports.
// Invariants: Apply session, settings and agent variants in original order. Preserve defaults and redact session environment and MCP data in Debug.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/wire/agent_requests.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-protocol/src/wire/session_requests.rs
// ├── crates/jcode-protocol/src/wire/settings_requests.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/session_metadata.rs
// ├── crates/jcode-app-core/src/server/comm_report_durability_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/effect_tests.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-protocol/src/planning_mode_tests.rs
// ├── crates/jcode-protocol/src/protocol_tests.rs
// ├── crates/jcode-protocol/src/protocol_tests/agent_control.rs
// ├── crates/jcode-protocol/src/protocol_tests/comm_requests.rs
// ├── crates/jcode-protocol/src/protocol_tests/comm_responses.rs
// ├── crates/jcode-protocol/src/protocol_tests/core_events.rs
// ├── crates/jcode-protocol/src/protocol_tests/history_events.rs
// ├── crates/jcode-protocol/src/protocol_tests/misc_events.rs
// ├── crates/jcode-protocol/src/protocol_tests/model_usage.rs
// ├── crates/jcode-protocol/src/protocol_tests/randomized.rs
// ├── crates/jcode-protocol/src/protocol_tests/rewind_and_stream.rs
// ├── crates/jcode-protocol/src/protocol_tests/session_accounts.rs
// ├── crates/jcode-protocol/src/protocol_tests/subscription.rs
// ├── crates/jcode-protocol/src/protocol_tests/turn_identity.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire/account_usage_tests.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/ssh_sessions_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/turn_identity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_effort_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/client_reload_safety.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/reload.rs
// ├── crates/jcode-tui/src/tui/app/tasks_dialog_stop/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend.rs
// ├── crates/jcode-tui/src/tui/app/tests/credentials_changed_resend/account_switch_retry.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_sidebar_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage_tests.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── crates/jcode-tui/src/tui/app/window_account/remote.rs
// └── crates/jcode-tui/src/tui/app/window_account/tests.rs
use super::*;

/// Serde default for boolean fields that should default to `true` when absent,
/// so older clients that omit the field keep their previous (unconditional)
/// behavior.
fn default_true() -> bool {
    true
}

pub(super) fn is_false(value: &bool) -> bool {
    !*value
}

/// Account a session uses for one provider family, as reported to clients.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionAccountInfo {
    /// "claude" | "openai"
    pub provider: String,
    /// Label the session currently resolves to (pin or default). `None` when
    /// no stored account exists for this provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// True when this session is pinned to `label`; false when it follows the default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// True when `label` is also the stored default account.
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_default: bool,
    /// The account the session was assigned, while a usage-limit failover has it
    /// on `label` instead. Clients that show or save the choice use this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<Box<SessionAccountInfo>>,
}

/// SDK-owned session tool declaration. Parameters is a JSON schema object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// Replaces the session SDK overlay. None inherits normal selection.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionToolConfig {
    /// Session-only instructions owned by the configuring connection, not persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_append: Option<String>,
    #[serde(default)]
    pub enabled: Option<Vec<String>>,
    #[serde(default)]
    pub disabled: Vec<String>,
    #[serde(default)]
    pub custom: Vec<SessionToolDefinition>,
}

#[macro_use]
mod session_requests;
#[macro_use]
mod settings_requests;
#[macro_use]
mod agent_requests;

// Rust macros must emit a whole enum. Each group appends its variants in wire order.
macro_rules! define_request {
    ($($variants:tt)*) => {
        /// Client request to server
        #[derive(Clone, Serialize, Deserialize)]
        #[serde(tag = "type")]
        pub enum Request {
            $($variants)*
        }
    };
}

session_requests! { settings_requests agent_requests define_request }

mod events;
pub use events::{
    AccountUsageRecovery, AccountUsageSnapshot, AccountUsageWindow, ServerEvent, TurnIdentity,
    UsageRecoveryCursor,
};

impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Self::SetSessionEnv { id, .. } = self {
            return f
                .debug_struct("SetSessionEnv")
                .field("id", id)
                .field("env", &"[REDACTED]")
                .finish();
        }
        match serde_json::to_value(self) {
            Ok(mut value) => {
                if let Some(servers) = value.get_mut("mcp_servers") {
                    *servers = serde_json::Value::String("[REDACTED]".to_string());
                }
                std::fmt::Debug::fmt(&value, f)
            }
            Err(_) => f.write_str("Request([unavailable])"),
        }
    }
}

#[cfg(test)]
mod session_env_tests {
    use super::*;

    #[test]
    fn session_environment_roundtrips_without_debug_secrets() {
        let request = Request::SetSessionEnv {
            id: 42,
            env: [("TOKEN".into(), "private-secret".into())].into(),
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["type"], "set_session_env");
        assert_eq!(json["env"]["TOKEN"], "private-secret");
        let decoded: Request = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.id(), 42);
        assert!(!format!("{decoded:?}").contains("private-secret"));
        assert!(!format!("{decoded:?}").contains("TOKEN"));
    }

    #[test]
    fn subscribe_mcp_servers_roundtrip_without_debug_secrets() {
        let json = serde_json::json!({
            "type": "subscribe",
            "id": 7,
            "mcp_servers": {"t3-code": {"command": "node", "env": {"AUTH": "private-secret"}}},
        });
        let decoded: Request = serde_json::from_value(json).unwrap();
        let Request::Subscribe { mcp_servers, .. } = &decoded else {
            panic!("expected subscribe");
        };
        assert_eq!(mcp_servers["t3-code"]["env"]["AUTH"], "private-secret");
        assert!(!format!("{decoded:?}").contains("private-secret"));
        let reencoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(reencoded["mcp_servers"]["t3-code"]["command"], "node");
    }
}
