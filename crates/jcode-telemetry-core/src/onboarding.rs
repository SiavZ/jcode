// Purpose: Record installation attribution, upgrades, setup milestones and provider authentication outcomes.
// Invariants: Honor opt-out and CI handling and mark each milestone only after a successful send.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/provenance.rs
// ├── crates/jcode-telemetry-core/src/state_support.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/onboarding.rs
// ├── crates/jcode-telemetry-core/src/activity.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lifecycle.rs
// ├── crates/jcode-telemetry-core/src/tests/preferences.rs
// ├── crates/jcode-telemetry-core/src/tools.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
use super::*;

fn emit_onboarding_step(
    step: &'static str,
    auth_provider: Option<&str>,
    auth_method: Option<&str>,
    auth_failure_reason: Option<&str>,
) {
    if !is_enabled() {
        return;
    }
    let Some(id) = get_or_create_id() else {
        return;
    };
    if !send_onboarding_step_for_id(&id, step, auth_provider, auth_method, auth_failure_reason) {
        logging::debug(&format!("telemetry onboarding step={step} was not queued"));
    }
}

fn send_onboarding_step_for_id(
    id: &str,
    step: &'static str,
    auth_provider: Option<&str>,
    auth_method: Option<&str>,
    auth_failure_reason: Option<&str>,
) -> bool {
    logging::debug(&format!("emitting telemetry onboarding step={step}"));
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = OnboardingStepEvent {
        event_id: new_event_id(),
        id: id.to_string(),
        session_id: current_session_id(),
        event: "onboarding_step",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        step,
        auth_provider: auth_provider.map(sanitize_telemetry_label),
        auth_method: auth_method.map(sanitize_telemetry_label),
        auth_failure_reason: auth_failure_reason.map(sanitize_telemetry_label),
        milestone_elapsed_ms: elapsed_since_install_ms(id),
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    match serde_json::to_value(&event) {
        Ok(payload) => return send_payload(payload, DeliveryMode::Background),
        Err(err) => logging::error(&format!(
            "failed to serialize telemetry onboarding step={step}: {err}"
        )),
    }
    false
}

pub(super) fn emit_onboarding_step_once(
    step: &'static str,
    auth_provider: Option<&str>,
    auth_method: Option<&str>,
) {
    if !is_enabled() {
        return;
    }
    let Some(id) = get_or_create_id() else {
        return;
    };
    let milestone_key = onboarding_step_milestone_key(step, auth_provider, auth_method);
    if milestone_recorded(&id, &milestone_key) {
        return;
    }
    if send_onboarding_step_for_id(&id, step, auth_provider, auth_method, None) {
        mark_milestone_recorded(&id, &milestone_key);
    }
}

pub fn record_setup_step_once(step: &'static str) {
    emit_onboarding_step_once(step, None, None);
}

pub fn record_install_if_first_run() {
    if !is_enabled() {
        clear_install_conversion_id();
        return;
    }
    // Skip install/onboarding emission under CI. Ephemeral runners start with a
    // fresh ~/.jcode (so a new telemetry_id) on every job, which would otherwise
    // look like a brand-new install and user, inflating install/active counts,
    // the onboarding funnel, and depressing retention. Session/turn/lifecycle
    // events are still emitted (tagged is_ci) so CI crash/error signal stays
    // queryable; product dashboards filter is_ci out of the headline metrics.
    if is_ci() {
        logging::debug("skipping telemetry install/onboarding under CI");
        clear_install_conversion_id();
        mark_current_version_recorded();
        return;
    }
    let first_run = is_first_run();
    let id = match get_or_create_id() {
        Some(id) => id,
        None => return,
    };
    let install_conversion_id = read_install_conversion_id();
    // A website-attributed install is a fresh post-install launch even when
    // this telemetry identity previously recorded an install. This also lets
    // the first conversion-aware release consume tokens written by the
    // installer before that release existed.
    if !should_record_install_for_id(&id, install_conversion_id.as_deref()) {
        return;
    }
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = InstallEvent {
        event_id: new_event_id(),
        id: id.clone(),
        event: "install",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
        install_conversion_id,
    };
    if let Ok(payload) = serde_json::to_value(&event)
        && send_payload(payload, DeliveryMode::Blocking(BLOCKING_INSTALL_TIMEOUT))
    {
        mark_install_recorded(&id);
        clear_install_conversion_id();
    }
    if first_run {
        emit_onboarding_step_once("first_run", None, None);
        show_first_run_notice();
    }
    mark_current_version_recorded();
}

pub(super) fn should_record_install_for_id(id: &str, install_conversion_id: Option<&str>) -> bool {
    !install_recorded_for_id(id) || install_conversion_id.is_some()
}

pub fn record_upgrade_if_needed() {
    if !is_enabled() {
        return;
    }
    let current = version();
    let Some(previous) = previously_recorded_version() else {
        mark_current_version_recorded();
        return;
    };
    if previous == current {
        return;
    }
    let Some(id) = get_or_create_id() else {
        return;
    };
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = UpgradeEvent {
        event_id: new_event_id(),
        id,
        event: "upgrade",
        version: current,
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        from_version: previous,
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    send_background_event("upgrade", serde_json::to_value(&event));
    mark_current_version_recorded();
}

pub fn record_provider_selected(provider: &str) {
    emit_onboarding_step_once("provider_selected", Some(provider), None);
}

pub fn record_auth_started(provider: &str, method: &str) {
    jcode_logging::auth_event("auth_started", provider, &[("method", method)]);
    emit_onboarding_step("auth_started", Some(provider), Some(method), None);
}

pub fn record_auth_failed(provider: &str, method: &str) {
    record_auth_failed_reason(provider, method, "unknown");
}

pub fn record_auth_failed_reason(provider: &str, method: &str, reason: &str) {
    jcode_logging::auth_event(
        "auth_failed",
        provider,
        &[("method", method), ("reason", reason)],
    );
    emit_onboarding_step("auth_failed", Some(provider), Some(method), Some(reason));
}

pub fn record_auth_cancelled(provider: &str, method: &str) {
    jcode_logging::auth_event("auth_cancelled", provider, &[("method", method)]);
    emit_onboarding_step("auth_cancelled", Some(provider), Some(method), None);
}

pub fn record_auth_surface_blocked(provider: &str, method: &str) {
    jcode_logging::auth_event("auth_surface_blocked", provider, &[("method", method)]);
    emit_onboarding_step("auth_surface_blocked", Some(provider), Some(method), None);
}

pub fn record_auth_surface_blocked_reason(provider: &str, method: &str, reason: &str) {
    jcode_logging::auth_event(
        "auth_surface_blocked",
        provider,
        &[("method", method), ("reason", reason)],
    );
    emit_onboarding_step(
        "auth_surface_blocked",
        Some(provider),
        Some(method),
        Some(reason),
    );
}

pub fn record_auth_success(provider: &str, method: &str) {
    jcode_logging::auth_event("auth_success", provider, &[("method", method)]);
    if !is_enabled() {
        return;
    }
    let Some(id) = get_or_create_id() else {
        return;
    };
    let (schema_version, build_channel, git_checkout, ci, from_cargo) = telemetry_envelope();
    let event = AuthEvent {
        event_id: new_event_id(),
        id,
        event: "auth_success",
        version: version(),
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        auth_provider: sanitize_telemetry_label(provider),
        auth_method: sanitize_telemetry_label(method),
        schema_version,
        build_channel,
        is_git_checkout: git_checkout,
        is_ci: ci,
        ran_from_cargo: from_cargo,
    };
    send_background_event("auth_success", serde_json::to_value(&event));
    emit_onboarding_step_once("auth_success", Some(provider), Some(method));
}

fn show_first_run_notice() {
    // This can print before any terminal setup enables VT processing. Legacy
    // Windows consoles (conhost without ENABLE_VIRTUAL_TERMINAL_PROCESSING,
    // exactly the double-click-the-exe path) render raw escapes as `←[90m`
    // garbage (issue #498), so only colorize when the console accepts ANSI
    // (the helper also opportunistically enables VT mode on Windows).
    let (dim, reset) = if jcode_core::console::stderr_supports_ansi() {
        ("\x1b[90m", "\x1b[0m")
    } else {
        ("", "")
    };
    eprintln!("{dim}");
    eprintln!("  jcode collects anonymous usage statistics (install count, version, OS,");
    eprintln!("  session activity, tool counts, and crash/exit reasons). No code, filenames,");
    eprintln!("  prompts, or personal data is sent.");
    eprintln!("  To opt out: export JCODE_NO_TELEMETRY=1");
    eprintln!("  Details: https://github.com/1jehuang/jcode/blob/master/TELEMETRY.md");
    eprintln!("{reset}");
}
