// Purpose: Attach schema version, build channel, repository, CI and Cargo origin to events.
// Invariants: Derive envelope fields from the same runtime provenance used by public callers.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// └── external: std [test]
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
    let is_git_checkout = is_git_checkout();
    RuntimeProvenance {
        build_channel: build_channel(is_git_checkout),
        is_git_checkout,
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

#[test]
fn installed_telemetry_ignores_the_build_checkout() -> std::io::Result<()> {
    // Run outside the checkout without changing the other tests' working directory.
    if jcode_env::var_os("JCODE_TEST_INSTALLED_TELEMETRY").is_some() {
        assert!(!runtime_provenance().is_git_checkout);
        return Ok(());
    }
    let status = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "provenance::installed_telemetry_ignores_the_build_checkout",
        ])
        .current_dir(std::env::temp_dir())
        .env_remove("JCODE_REPO_DIR")
        .env("JCODE_TEST_INSTALLED_TELEMETRY", "1")
        .status()?;
    assert!(status.success());
    Ok(())
}
