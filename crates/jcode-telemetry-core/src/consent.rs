// Purpose: Report effective opt-out status and read or persist the versioned content-sharing marker.
// Invariants: Environment opt-outs take priority, status never creates an identity and content sharing requires positive consent.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/concurrency.rs
// ├── crates/jcode-telemetry-core/src/content.rs
// ├── crates/jcode-telemetry-core/src/desktop.rs
// ├── crates/jcode-telemetry-core/src/events.rs
// ├── crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// ├── crates/jcode-telemetry-core/src/tests/preferences.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryOptOutSource {
    Environment,
    MarkerFile,
}

impl TelemetryOptOutSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::MarkerFile => "marker_file",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryStatus {
    pub enabled: bool,
    pub content_sharing_enabled: bool,
    pub opt_out_source: Option<TelemetryOptOutSource>,
    pub telemetry_id: Option<String>,
}

pub fn opt_out_source() -> Option<TelemetryOptOutSource> {
    if opt_out_forced_by_env() {
        return Some(TelemetryOptOutSource::Environment);
    }
    opt_out_marker_path()
        .is_some_and(|path| path.exists())
        .then_some(TelemetryOptOutSource::MarkerFile)
}

/// Return the current telemetry state without creating a telemetry identity or
/// changing any persisted state.
pub fn status() -> TelemetryStatus {
    let opt_out_source = opt_out_source();
    TelemetryStatus {
        enabled: opt_out_source.is_none(),
        content_sharing_enabled: content_sharing_enabled(),
        opt_out_source,
        telemetry_id: read_existing_id(),
    }
}

pub fn is_enabled() -> bool {
    match opt_out_source() {
        Some(TelemetryOptOutSource::Environment) => {
            logging::debug("telemetry disabled by environment");
            false
        }
        Some(TelemetryOptOutSource::MarkerFile) => {
            logging::debug("telemetry disabled by no_telemetry marker");
            false
        }
        None => true,
    }
}

/// Marker file recording that the user opted out of anonymous usage telemetry.
/// Its presence is equivalent to setting `JCODE_NO_TELEMETRY=1`, but persists
/// across shells so the onboarding "Telemetry settings" screen can honor the
/// choice without asking the user to edit their environment.
pub(super) fn opt_out_marker_path() -> Option<std::path::PathBuf> {
    telemetry_state_path("no_telemetry")
}

/// Whether telemetry is disabled by an environment variable rather than by the
/// persisted marker. Env opt-outs win, so UI should present themselves as
/// read-only in that case.
pub fn opt_out_forced_by_env() -> bool {
    fn is_truthy(name: &str) -> bool {
        jcode_env::var(name).is_ok_and(|value| {
            !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "" | "0" | "false" | "no" | "off"
            )
        })
    }
    is_truthy("JCODE_NO_TELEMETRY") || is_truthy("DO_NOT_TRACK")
}

/// Marker file recording that the user opted in to sharing prompt and
/// transcript content with telemetry. This is a separate, more sensitive
/// consent than the anonymous usage metrics gated by [`is_enabled`], so it is
/// off by default and only enabled when the user explicitly opts in (e.g. via
/// the first-run onboarding flow).
fn share_content_marker_path() -> Option<std::path::PathBuf> {
    // Version the marker so introducing actual uploads cannot silently turn
    // an older, pre-upload UI choice into consent for the new program.
    telemetry_state_path("telemetry_share_transcripts_v1")
}

pub(super) fn write_consent_marker(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, b"1")
}

/// Whether the user has opted in to sharing prompt/transcript content.
/// Always false when base telemetry is disabled.
pub fn content_sharing_enabled() -> bool {
    if !is_enabled() {
        return false;
    }
    if jcode_env::var("JCODE_NO_TELEMETRY").is_ok() || jcode_env::var("DO_NOT_TRACK").is_ok() {
        return false;
    }
    share_content_marker_path()
        .map(|p| p.exists())
        .unwrap_or(false)
}

/// Persist the user's prompt/transcript content-sharing choice. Writing the
/// marker opts in; removing it opts out. Returns whether the write succeeded.
pub fn set_content_sharing_enabled(enabled: bool) -> bool {
    let Some(path) = share_content_marker_path() else {
        return false;
    };
    if enabled {
        match write_consent_marker(&path) {
            Ok(()) => {
                logging::debug("telemetry content sharing opted in");
                true
            }
            Err(err) => {
                logging::debug(&format!("failed to write content-sharing marker: {err}"));
                false
            }
        }
    } else {
        match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
            Err(err) => {
                logging::debug(&format!("failed to remove content-sharing marker: {err}"));
                false
            }
        }
    }
}
