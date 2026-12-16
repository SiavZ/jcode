// Purpose: Describe account, push, device login and host connection payloads and validate SSH target fields.
// Invariants: Legacy accounts retain defaults. Only a ready host with usable pinned keys can become a CloudTarget.
// Outbound module/file tree:
// crates/jcode-sdk/src/cloud/types.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/cloud/types.rs
// ├── crates/jcode-sdk/src/cloud.rs
// ├── crates/jcode-sdk/src/cloud/tests.rs
// ├── crates/jcode-sdk/src/native_ssh.rs
// └── crates/jcode-sdk/src/native_ssh/tests.rs
use crate::{Error, ErrorKind, Result};
use serde::{Deserialize, Serialize};

/// Production control plane.
pub const DEFAULT_API_BASE: &str = "https://api.jcode.sh/v1";

/// A signed-in Jcode account.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub api_key: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub given_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default = "default_base")]
    pub api_base: String,
}

fn default_base() -> String {
    DEFAULT_API_BASE.into()
}

/// APNs environment a device token belongs to. Development-signed builds get
/// sandbox tokens; TestFlight and App Store builds get production tokens.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PushEnvironment {
    Production,
    Sandbox,
}

/// A device registration for `POST /push/devices`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushDevice {
    /// Lowercase hex APNs device token.
    pub token: String,
    pub environment: PushEnvironment,
    pub bundle_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

/// What a push is about. Drives the title, category, and interruption level.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PushKind {
    TurnDone,
    TurnError,
    NeedsInput,
    Wake,
}

/// A notification for `POST /push/send`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PushNotification {
    pub kind: PushKind,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_title: Option<String>,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
}

/// `POST /push/send` reply. `devices == 0` means nobody is listening.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct PushReceipt {
    #[serde(default)]
    pub sent: u32,
    #[serde(default)]
    pub devices: u32,
}

/// Hex-encode a raw APNs device token.
pub fn push_token_hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// A pending browser/device sign-in. Show `verification_uri_complete`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceLogin {
    pub device_code: String,
    pub verification_uri_complete: String,
    #[serde(default = "default_interval")]
    pub interval: u64,
    #[serde(default)]
    pub expires_in: u64,
}

fn default_interval() -> u64 {
    5
}

/// One `POST /cloud/host/connect` reply.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct ConnectReply {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub host_keys: Vec<String>,
}

/// A validated SSH target. Only IP literals, safe user names and
/// ed25519/ecdsa-p256 host keys are accepted, so nothing the control plane
/// returns can smuggle SSH options or shell syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudTarget {
    pub address: std::net::IpAddr,
    pub port: u16,
    pub user: String,
    /// OpenSSH `type base64` lines. The connection must match one of them.
    pub host_keys: Vec<String>,
}

impl CloudTarget {
    /// Validate a ready reply.
    pub fn from_reply(reply: &ConnectReply) -> Result<Self> {
        let invalid = |m: &str| Error::new(ErrorKind::UnexpectedReply, m);
        let address = reply
            .address
            .as_deref()
            .ok_or_else(|| invalid("Jcode Cloud returned no host address"))?
            .parse()
            .map_err(|_| invalid("Jcode Cloud returned an invalid host address"))?;
        let user = reply
            .user
            .as_deref()
            .filter(|u| {
                !u.is_empty()
                    && u.len() <= 32
                    && !u.starts_with('-')
                    && u.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            })
            .ok_or_else(|| invalid("Jcode Cloud returned an invalid user"))?;
        let host_keys: Vec<String> = reply
            .host_keys
            .iter()
            .filter(|k| {
                let mut p = k.split(' ');
                matches!((p.next(), p.next(), p.next()),
                    (Some("ssh-ed25519" | "ecdsa-sha2-nistp256"), Some(blob), None)
                        if !blob.is_empty() && blob.len() <= 1024
                            && blob.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))
            })
            .cloned()
            .collect();
        if host_keys.is_empty() {
            return Err(invalid("Jcode Cloud did not provide verified host keys"));
        }
        if reply.port == Some(0) {
            return Err(invalid("Jcode Cloud returned an invalid port"));
        }
        Ok(Self {
            address,
            port: reply.port.unwrap_or(22),
            user: user.into(),
            host_keys,
        })
    }

    /// A known_hosts file pinning exactly this address, for system OpenSSH
    /// ([`crate::SshConnectOptions::known_hosts_file`]).
    pub fn known_hosts(&self) -> String {
        let host = match (self.address, self.port) {
            (std::net::IpAddr::V4(a), 22) => a.to_string(),
            (std::net::IpAddr::V6(a), 22) => a.to_string(),
            (a, p) => format!("[{a}]:{p}"),
        };
        self.host_keys
            .iter()
            .map(|k| format!("{host} {k}\n"))
            .collect()
    }
}
