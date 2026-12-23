// Purpose: Expose the adaptive scheduler and shared usage records through the existing scheduler namespace.
// Invariants: Preserve the scheduler implementation and the identities of its usage and rate-limit types.
// Outbound module/file tree:
// crates/jcode-app-core/src/ambient_scheduler.rs
// └── crates/jcode-app-core/src/ambient/scheduler.rs
// Inbound consuming file tree:
// crates/jcode-app-core/src/ambient_scheduler.rs
// ├── crates/jcode-app-core/src/ambient/runner.rs
// └── crates/jcode-app-core/src/lib.rs
pub use crate::ambient::scheduler::{
    AdaptiveScheduler, AmbientSchedulerConfig, RateLimitInfo, UsageLog, UsageRecord, UsageSource,
};
