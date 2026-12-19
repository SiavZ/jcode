// Purpose: Attach schema version, build channel, repository, CI and Cargo origin to events.
// Invariants: Derive envelope fields from the same runtime provenance used by public callers.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── crates/jcode-telemetry-core/src/state_support.rs
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/onboarding_trace.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// └── crates/jcode-telemetry-core/src/usage.rs
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeProvenance {
    pub build_channel: String,
    pub is_git_checkout: bool,
    pub is_ci: bool,
    pub ran_from_cargo: bool,
}

pub fn runtime_provenance() -> RuntimeProvenance {
    RuntimeProvenance {
        build_channel: build_channel(),
        is_git_checkout: is_git_checkout(),
        is_ci: is_ci(),
        ran_from_cargo: ran_from_cargo(),
    }
}

pub(super) fn telemetry_envelope() -> (u32, String, bool, bool, bool) {
    let provenance = runtime_provenance();
    (
        TELEMETRY_SCHEMA_VERSION,
        provenance.build_channel,
        provenance.is_git_checkout,
        provenance.is_ci,
        provenance.ran_from_cargo,
    )
}
