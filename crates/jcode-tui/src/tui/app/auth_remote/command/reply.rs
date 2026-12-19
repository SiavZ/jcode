// Purpose: Map login operations to CLI flags and parse status and login replies from the remote host.
// Invariants: Accept success only for the matching operation and reject unsafe authorization URLs and invalid provider states.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: serde_json [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/onboarding.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/picker.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/poll.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/private_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/start.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/tests.rs
// └── crates/jcode-tui/src/tui/app/auth_remote/tests/imports.rs
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::tui::app::auth_remote) enum Operation {
    Begin,
    Callback,
    Code,
    Complete,
    Cancel,
    Import,
    Status,
}

impl Operation {
    pub(super) fn flag(self) -> &'static str {
        match self {
            Self::Begin => "--print-auth-url",
            Self::Callback => "--callback-url -",
            Self::Code => "--auth-code -",
            Self::Complete => "--complete",
            Self::Cancel => "--cancel",
            Self::Import => unreachable!("credential import does not use OAuth flags"),
            Self::Status => unreachable!("auth status does not use OAuth flags"),
        }
    }
}

pub(in crate::tui::app::auth_remote) enum Reply {
    Status {
        providers: Vec<ProviderStatus>,
    },
    Pending {
        auth_url: String,
        input_kind: String,
        user_code: Option<String>,
    },
    Authenticated {
        validation_warning: bool,
    },
    Cancelled,
    Imported,
}

/// Only fixed provider IDs, credential states and locally synthesized labels.
/// Remote method details may contain account labels, so never forward them.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui::app::auth_remote) struct ProviderStatus {
    pub(in crate::tui::app::auth_remote) id: String,
    pub(in crate::tui::app::auth_remote) state: crate::auth::AuthState,
    pub(in crate::tui::app::auth_remote) method_detail: String,
}

pub(super) fn parse_status(value: &serde_json::Value) -> Result<Reply, &'static str> {
    let rows = value["providers"]
        .as_array()
        .ok_or("Invalid remote auth status. Update Jcode on the remote host.")?;
    let mut providers = Vec::new();
    for row in rows {
        let Some(descriptor) = row["id"].as_str().and_then(|id| {
            crate::provider_catalog::login_providers()
                .iter()
                .find(|provider| provider.id == id)
        }) else {
            // Newer hosts can know providers this client cannot label. Do not
            // discard configured or ambiguous rows and infer an empty host.
            // Fixed errors must not echo remote IDs or private method details.
            if row["status"].as_str() != Some("not_configured") {
                return Err(
                    "Unrecognized remote auth provider status. Update Jcode on this computer.",
                );
            }
            continue;
        };
        let id = descriptor.id;
        if providers.iter().any(|p: &ProviderStatus| p.id == id) {
            return Err("Duplicate remote auth provider status");
        }
        let (state, method_detail) = match row["status"].as_str() {
            Some("available") => (
                crate::auth::AuthState::Available,
                descriptor.auth_status_method.to_string(),
            ),
            Some("expired") => (
                crate::auth::AuthState::Expired,
                format!("{} (expired)", descriptor.auth_status_method),
            ),
            Some("not_configured") => (
                crate::auth::AuthState::NotConfigured,
                "not configured".to_string(),
            ),
            _ => return Err("Unsupported remote auth provider status"),
        };
        providers.push(ProviderStatus {
            id: id.to_string(),
            state,
            method_detail,
        });
    }
    // Missing providers remain unknown to the caller, never falsely signed out.
    Ok(Reply::Status { providers })
}

pub(super) fn parse_reply(
    bytes: &[u8],
    operation: Operation,
    provider: &str,
) -> Result<Reply, &'static str> {
    // Deliberately do not deserialize/format remote error messages or arbitrary JSON.
    let value: serde_json::Value = serde_json::from_slice(bytes)
        .map_err(|_| "Invalid remote login response. Update Jcode on the remote host.")?;
    if operation == Operation::Status {
        return parse_status(&value);
    }
    if value["provider"].as_str() != Some(provider) {
        return Err("Remote login provider mismatch");
    }
    match (value["status"].as_str(), operation) {
        (Some("imported"), Operation::Import) => Ok(Reply::Imported),
        (Some("authenticated"), Operation::Callback | Operation::Code | Operation::Complete) => {
            Ok(Reply::Authenticated {
                validation_warning: false,
            })
        }
        (Some("cancelled"), Operation::Cancel) => Ok(Reply::Cancelled),
        (Some("pending"), Operation::Begin) => {
            let auth_url = value["auth_url"]
                .as_str()
                .ok_or("Missing remote authorization URL")?;
            let url = url::Url::parse(auth_url).map_err(|_| "Invalid remote authorization URL")?;
            if url.scheme() != "https"
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || auth_url.chars().any(char::is_control)
            {
                return Err("Remote authorization URL must be HTTPS");
            }
            let input_kind = value["input_kind"]
                .as_str()
                .ok_or("Missing remote login input kind")?;
            if !matches!(
                input_kind,
                "auth_code" | "callback_url" | "auth_code_or_callback_url" | "complete"
            ) {
                return Err("Unsupported remote login input kind");
            }
            let user_code = value["user_code"]
                .as_str()
                .filter(|s| {
                    s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                })
                .map(str::to_owned);
            Ok(Reply::Pending {
                auth_url: auth_url.into(),
                input_kind: input_kind.into(),
                user_code,
            })
        }
        _ => Err("Unexpected remote login response. Update Jcode on the remote host."),
    }
}
