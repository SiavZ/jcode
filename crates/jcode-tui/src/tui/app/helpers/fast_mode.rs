// Purpose: Format the effort and speed ladder bar, service-tier labels and fast-mode status notices.
// Invariants: Priority, fast and ultrafast count as accelerated tiers, and every explicit disable value is labeled Standard.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/fast_mode.rs
// └── none
pub(in crate::tui::app) fn effort_bar(index: usize, total: usize) -> String {
    let mut bar = String::new();
    for i in 0..total {
        if i == index {
            bar.push('●');
        } else {
            bar.push('○');
        }
    }
    bar
}

/// Status line for the speed-tier hotkey, e.g. "Speed: Fast ○●○".
/// `at_end` carries the attempted direction when the tier could not move.
pub(in crate::tui::app) fn speed_tier_notice(
    tier: &str,
    index: usize,
    total: usize,
    at_end: Option<i8>,
) -> String {
    let label = service_tier_display_label(tier);
    let bar = effort_bar(index, total);
    match at_end {
        Some(direction) => format!(
            "Speed: {} {} (already at {})",
            label,
            bar,
            if direction > 0 { "max" } else { "min" }
        ),
        None => format!("Speed: {} {}", label, bar),
    }
}

/// True when the active tier is any accelerated tier (Fast or Ultrafast).
pub(in crate::tui::app) fn service_tier_is_fast(service_tier: Option<&str>) -> bool {
    matches!(service_tier, Some("priority" | "fast" | "ultrafast"))
}

pub(in crate::tui::app) fn service_tier_display_label(service_tier: &str) -> &str {
    match service_tier {
        "priority" | "fast" => "Fast",
        "ultrafast" => "Ultrafast",
        "flex" => "Flex",
        // Explicit disable values persisted by "/fast default off" (issue
        // #506) and accepted by the OpenAI runtime.
        "off" | "default" | "auto" | "none" => "Standard",
        other => other,
    }
}

pub(in crate::tui::app) fn fast_mode_success_message(
    enabled: bool,
    label: &str,
    applies_next_request: bool,
) -> String {
    let status = if enabled { "on" } else { "off" };
    if applies_next_request {
        format!(
            "✓ Fast mode configured {} ({})\nRequested for the next provider request, including later in this turn. The current in-flight request is unchanged. Provider acceptance is not yet confirmed.",
            status, label
        )
    } else {
        format!(
            "✓ Fast mode configured {} ({})\nRequested for the next provider request. Provider acceptance is not yet confirmed.",
            status, label
        )
    }
}

pub(in crate::tui::app) fn fast_mode_status_notice(
    service_tier: Option<&str>,
    applies_next_request: bool,
) -> String {
    let status = match service_tier {
        Some("ultrafast") => "ultra",
        tier if service_tier_is_fast(tier) => "on",
        _ => "off",
    };
    if applies_next_request {
        format!("Fast: {} (next request)", status)
    } else {
        format!("Fast: {}", status)
    }
}

pub(in crate::tui::app) fn fast_mode_overview_message(
    enabled: bool,
    current_label: &str,
    default_enabled: bool,
    default_label: &str,
) -> String {
    format!(
        "Fast mode is {}.\nCurrent tier: {}\nSaved default: {} ({})\nUse /fast on, /fast off, or /fast default on|off.",
        if enabled { "on" } else { "off" },
        current_label,
        if default_enabled { "on" } else { "off" },
        default_label
    )
}

pub(in crate::tui::app) fn fast_mode_default_message(
    default_enabled: bool,
    default_label: &str,
) -> String {
    format!(
        "Saved default fast mode is {}.\nDefault tier: {}\nUse /fast default on or /fast default off.",
        if default_enabled { "on" } else { "off" },
        default_label
    )
}
