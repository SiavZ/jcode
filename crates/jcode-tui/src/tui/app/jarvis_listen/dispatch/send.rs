// Purpose: Submit recognized speech as a new remote turn or a soft interrupt.
// Invariants: Retain voice provenance on both paths and track an interrupt only after delivery.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/send.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/send.rs
// └── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch.rs
pub(in crate::tui::app::jarvis_listen) async fn submit(
    app: &mut super::super::App,
    remote: &mut super::super::RemoteConnection,
    text: &str,
    interleave: bool,
) -> anyhow::Result<u64> {
    if interleave {
        let id = remote
            .soft_interrupt_with_origin(text.to_owned(), vec![], false, true)
            .await?;
        app.track_pending_soft_interrupt(id, text.to_owned());
        Ok(id)
    } else {
        app.push_display_message(super::super::DisplayMessage::jarvis_user(text.to_owned()));
        crate::tui::app::remote::begin_remote_send_with_origin(
            app,
            remote,
            text.to_owned(),
            vec![],
            false,
            None,
            false,
            0,
            true,
        )
        .await
    }
}
