// Purpose: Persist master and category choices and report an explicit transition to opt-out.
// Invariants: Honor forced opt-outs, clear pending spend when required and disable the master switch when all categories are off.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/categories.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/preferences.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests.rs
// ├── crates/jcode-telemetry-core/src/tests/account_consent.rs
// └── crates/jcode-telemetry-core/src/tests_additional_tests.rs
use super::*;

/// Persist the user's anonymous-usage telemetry choice. `enabled == false`
/// writes the `no_telemetry` marker; `true` removes it. Returns whether the
/// change was persisted (an env-var opt-out still overrides at runtime).
pub fn set_usage_telemetry_enabled(enabled: bool) -> bool {
    let Some(path) = opt_out_marker_path() else {
        return false;
    };
    if enabled {
        #[cfg(not(test))]
        if path.exists() || opt_out_forced_by_env() {
            usage_outbox::clear_pending();
        }
        match std::fs::remove_file(&path) {
            Ok(()) => true,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
            Err(err) => {
                logging::debug(&format!("failed to remove no_telemetry marker: {err}"));
                false
            }
        }
    } else {
        // Record the explicit in-app choice once, while telemetry is still
        // enabled. Failure never prevents or delays the opt-out itself, and
        // environment-forced opt-outs remain completely silent.
        if !path.exists() && !opt_out_forced_by_env() {
            emit_telemetry_opt_out();
        }
        match consent::write_consent_marker(&path) {
            Ok(()) => {
                logging::debug("usage telemetry opted out via marker");
                #[cfg(not(test))]
                usage_outbox::clear_pending();
                true
            }
            Err(err) => {
                logging::debug(&format!("failed to write no_telemetry marker: {err}"));
                false
            }
        }
    }
}

fn emit_telemetry_opt_out() {
    let Some(id) = get_or_create_id() else {
        return;
    };
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let payload = serde_json::json!({
        "event_id": new_event_id(),
        "id": id,
        "event": "telemetry_opt_out",
        "version": version(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "step": "telemetry_settings",
        "schema_version": schema_version,
        "build_channel": build_channel,
        "is_git_checkout": git_checkout,
        "is_ci": ci,
        "ran_from_cargo": from_cargo,
    });
    if !send_payload(
        payload,
        DeliveryMode::Blocking(BLOCKING_FIRST_PROMPT_TIMEOUT),
    ) {
        logging::debug("telemetry opt-out notice was not delivered");
    }
}

/// Persist a full set of category choices (in [`TelemetryCategory::ALL`]
/// order). Everything off writes the master opt-out marker.
pub fn set_category_settings(settings: [bool; 6]) {
    if settings.iter().all(|on| !on) {
        for category in TelemetryCategory::ALL {
            category.persist_raw(false);
        }
        super::set_usage_telemetry_enabled(false);
        return;
    }
    super::set_usage_telemetry_enabled(true);
    for (category, on) in TelemetryCategory::ALL.into_iter().zip(settings) {
        category.persist_raw(on);
    }
}
