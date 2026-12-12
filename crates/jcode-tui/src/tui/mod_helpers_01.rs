// Purpose: Keep mod helpers in bounded source units.


pub fn transcript_memory_profile(
    session: &crate::session::Session,
    resident_provider_messages: &[crate::message::Message],
    materialized_provider_messages: &[crate::message::Message],
    provider_view_source: &str,
    display_messages: &[DisplayMessage],
    side_panel: &crate::side_panel::SidePanelSnapshot,
) -> serde_json::Value {
    memory_profile::build_transcript_memory_profile(
        session,
        resident_provider_messages,
        materialized_provider_messages,
        provider_view_source,
        display_messages,
        side_panel,
    )
}


pub fn prewarm_focused_side_panel(
    snapshot: &crate::side_panel::SidePanelSnapshot,
    terminal_width: u16,
    terminal_height: u16,
    ratio_percent: u8,
    has_protocol: bool,
    centered: bool,
) -> bool {
    ui::prewarm_focused_side_panel(
        snapshot,
        terminal_width,
        terminal_height,
        ratio_percent,
        has_protocol,
        centered,
    )
}
