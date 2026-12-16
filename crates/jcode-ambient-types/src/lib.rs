// Purpose: Represent user and ambient token usage alongside provider rate limits.
// Invariants: Token totals widen both counts to u64 before addition. Limit and reset fields can be absent.
// Outbound module/file tree:
// crates/jcode-ambient-types/src/lib.rs
// ├── external: chrono [runtime]
// └── external: serde [runtime]
// Inbound consuming file tree:
// crates/jcode-ambient-types/src/lib.rs
// └── crates/jcode-app-core/src/ambient/scheduler.rs
#![deny(unsafe_code)]
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum UsageSource {
    User,
    Ambient,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageRecord {
    pub timestamp: DateTime<Utc>,
    pub source: UsageSource,
    pub tokens_input: u32,
    pub tokens_output: u32,
    pub provider: String,
}

impl UsageRecord {
    pub fn total_tokens(&self) -> u64 {
        self.tokens_input as u64 + self.tokens_output as u64
    }
}

#[derive(Debug, Clone)]
pub struct RateLimitInfo {
    pub limit_tokens: Option<u64>,
    pub remaining_tokens: Option<u64>,
    pub limit_requests: Option<u64>,
    pub remaining_requests: Option<u64>,
    pub reset_at: Option<DateTime<Utc>>,
}
