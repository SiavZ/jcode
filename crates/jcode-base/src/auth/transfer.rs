// Purpose: Expose local and cloud transfers with shared provider names, bounds and static error messages.
// Invariants: Support only the two enumerated provider stores and keep credential content out of errors.
// Outbound module/file tree:
// crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud_identity.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/transfer.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude_source_store_tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/transfer/cloud.rs
// ├── crates/jcode-base/src/auth/transfer/cloud/import.rs
// ├── crates/jcode-base/src/auth/transfer/cloud_identity.rs
// ├── crates/jcode-base/src/auth/transfer/files.rs
// ├── crates/jcode-base/src/auth/transfer/local.rs
// ├── crates/jcode-base/src/auth/transfer/tests.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_handoff.rs
// ├── crates/jcode-base/src/auth/transfer/tests/cloud_merge.rs
// ├── crates/jcode-base/src/auth/transfer/tests/local.rs
// ├── crates/jcode-base/src/auth/transfer_cloud_lineage.rs
// ├── crates/jcode-base/src/usage/claude_refresh_source_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── src/cli/cloud_move.rs
// ├── src/cli/cloud_move/credentials.rs
// ├── src/cli/cloud_move/departure.rs
// ├── src/cli/cloud_move/manifest.rs
// ├── src/cli/cloud_move/transport.rs
// └── src/cli/cloud_move/transport/credentials.rs
//! Explicit, one-time transfer of one Jcode-owned OpenAI or Claude OAuth account.
//!
//! This is not credential discovery or synchronization. Only the selected/active
//! account in `openai-auth.json` or `auth.json` is read. External tools (including
//! previously trusted tools), keychains, environment credentials, API keys, AWS
//! credentials and general configuration are deliberately outside the supported
//! set. Callers must obtain consent before exporting and use a private transport.
//! No provider loaders are used: those may migrate, harden, refresh or discover
//! credentials. Export never writes to its source.
//!
//! Desktop import refuses *every* existing destination store, including an empty,
//! malformed, symlinked or other-provider-only store. Its no-replace publication
//! remains safe even with writers from older binaries that do not share a lock.
//! Cloud imports below use the shared account-store lock for read/merge/rename.
//! Other stores are never opened or modified. This is a copy, not a token move:
//! providers may later invalidate either copy when rotating refresh tokens.
//! OpenAI expiry prefers the stored timestamp, then the token's unverified JWT
//! `exp` claim. This is an offline expiry check, not authentication validation.
//! Opaque tokens without an explicit expiry remain supported.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::str::FromStr;

pub const MAX_TRANSFER_BYTES: usize = 64 * 1024;
const MAX_STORE_BYTES: usize = 1024 * 1024;
const TRANSFER_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferProvider {
    OpenAi,
    Claude,
}

impl TransferProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Claude => "claude",
        }
    }

    fn store_name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai-auth.json",
            Self::Claude => "auth.json",
        }
    }
}

impl FromStr for TransferProvider {
    type Err = TransferError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "openai" => Ok(Self::OpenAi),
            "claude" => Ok(Self::Claude),
            _ => Err(TransferError::UnsupportedProvider),
        }
    }
}

/// Only static diagnostics. Never attach a parser/I/O error or credential value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferError {
    UnsupportedProvider,
    UnsupportedPlatform,
    Unavailable,
    InvalidStore,
    InvalidPayload,
    UnsupportedVersion,
    ProviderMismatch,
    TooLarge,
    Expired,
    ExistingStore,
    UnsafePath,
    Io,
    LabelMismatch,
    AccountConflict,
    ConcurrentUpdate,
}

impl TransferError {
    pub fn message(self) -> &'static str {
        match self {
            Self::UnsupportedProvider => {
                "Local login import supports only OpenAI and Claude OAuth."
            }
            Self::UnsupportedPlatform => {
                "Secure local login import is not supported on this platform."
            }
            Self::Unavailable => {
                "No selected Jcode-owned OAuth login is available for transfer. Use /login instead."
            }
            Self::InvalidStore => "The local OAuth store is malformed. Use /login instead.",
            Self::InvalidPayload => "The credential transfer payload is invalid.",
            Self::UnsupportedVersion => "The credential transfer version is not supported.",
            Self::ProviderMismatch => {
                "The credential transfer does not match the selected provider."
            }
            Self::TooLarge => "The credential transfer or source store exceeds the size limit.",
            Self::Expired => "The selected OAuth login has expired. Use /login instead.",
            Self::ExistingStore => {
                "The selected provider's destination store already exists. It was not changed. Use /login instead."
            }
            Self::UnsafePath => {
                "The credential store path is not a safe regular file or private directory."
            }
            Self::LabelMismatch => {
                "The cloud credential label does not match the requested account."
            }
            Self::AccountConflict => {
                "The account label belongs to a different or unverifiable identity."
            }
            Self::ConcurrentUpdate => "The account changed since export. It was not replaced.",
            Self::Io => "The credential store could not be accessed securely.",
        }
    }
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for TransferError {}
mod cloud;
mod cloud_identity;
mod files;
mod local;
pub use cloud::*;
pub use local::*;

#[cfg(all(test, unix))]
mod tests;
