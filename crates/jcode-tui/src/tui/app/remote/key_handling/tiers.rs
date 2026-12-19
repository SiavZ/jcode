// Purpose: Step through supported speed and reasoning choices and send the selected value.
// Invariants: Respect ladder endpoints and preserve the confirmed value until a correlated reply arrives.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-provider-core/src/service_tier.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/key_handling/tiers.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/model_commands.rs
// └── crates/jcode-tui/src/tui/app/remote_effort_tests.rs
use super::*;

/// Step the remote session's speed tier (Standard -> Fast -> Ultrafast).
pub(super) async fn apply_remote_speed_direction(
    app: &mut App,
    remote: &mut RemoteConnection,
    direction: i8,
) -> Result<()> {
    use jcode_provider_core::service_tier::{speed_tier_ladder_with_capabilities, step_speed_tier};
    let (provider_name, provider_model) = app.remote_effort_identity();
    let ladder = speed_tier_ladder_with_capabilities(
        provider_name.as_deref(),
        provider_model.as_deref(),
        app.remote_available_service_tiers.as_deref(),
    );
    let Some((index, next, at_end)) =
        step_speed_tier(&ladder, app.remote_service_tier.as_deref(), direction)
    else {
        app.set_status_notice("Speed tiers not available for this model");
        return Ok(());
    };
    if at_end {
        app.set_status_notice(app_mod::speed_tier_notice(
            next,
            index,
            ladder.len(),
            Some(direction),
        ));
        return Ok(());
    }
    request_remote_service_tier(app, remote, next).await?;
    Ok(())
}

pub(super) async fn request_remote_service_tier(
    app: &mut App,
    remote: &mut RemoteConnection,
    tier: &str,
) -> Result<()> {
    // A transient notice acknowledges input without claiming configuration or
    // provider acceptance. The server acknowledgement replaces it, so fast
    // round trips do not add a second transcript message.
    app.set_status_notice(format!(
        "Speed: {} requested (waiting for server)",
        app_mod::service_tier_display_label(tier)
    ));
    remote.set_service_tier(tier).await
}

pub(in crate::tui::app::remote) async fn apply_remote_effort_direction(
    app: &mut App,
    remote: &mut RemoteConnection,
    direction: i8,
) -> Result<()> {
    // Use the best-known provider/model identity (server-reported when
    // available, header hints during the pre-History bootstrap window) so
    // effort cycling works immediately after spawn instead of claiming the
    // provider does not support it until the History payload settles.
    let efforts = app.remote_available_efforts();
    let current = app.remote_reasoning_effort_hint();
    let current = current.as_deref();
    let Some(next_index) = app_mod::helpers::cycled_effort_index(&efforts, current, direction)
    else {
        app.set_status_notice("Reasoning effort not available for this provider");
        return Ok(());
    };
    let next_effort = efforts[next_index];
    if Some(next_effort) == current {
        let label = app_mod::effort_display_label(next_effort);
        app.set_status_notice(format!(
            "Effort: {} (already at {})",
            label,
            if direction > 0 { "max" } else { "min" }
        ));
    } else {
        crate::tui::app::remote::effort::request_remote_effort(app, remote, next_effort).await?;
    }
    Ok(())
}
