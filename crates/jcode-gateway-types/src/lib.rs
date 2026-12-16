// Purpose: Represent paired devices and temporary pairing codes for the gateway.
// Invariants: Device records carry a token hash and omit absent APNs tokens. Pairing code creation and expiry are separate timestamps.
// Outbound module/file tree:
// crates/jcode-gateway-types/src/lib.rs
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-gateway-types/src/lib.rs
// └── none
#![deny(unsafe_code)]
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDevice {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apns_token: Option<String>,
    pub paired_at: String,
    pub last_seen: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingCode {
    pub code: String,
    pub created_at: String,
    pub expires_at: String,
}
