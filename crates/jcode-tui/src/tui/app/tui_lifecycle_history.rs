// Purpose: Advertise a matching history prefix and install the startup transcript when needed.
// Invariants: Bound receiver waits and never overwrite history already supplied by the server.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/process_memory/retention.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_history.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/tick.rs
// ├── crates/jcode-tui/src/tui/app/run_shell_remote_execution.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
use super::*;

impl App {
    /// Show the background-rendered local transcript once it is ready, unless
    /// server History already superseded it. Returns true when it changed.
    /// Base to advertise in a Subscribe resuming `session_id`. Waits briefly
    /// for the startup transcript thread, which renders in tens of ms, far
    /// less than a full History transfer during a reconnect storm.
    pub(in crate::tui::app) fn take_history_base_for_subscribe(
        &mut self,
        session_id: &str,
    ) -> Option<crate::protocol::HistoryBase> {
        let rx = self.pending_history_base.take()?;
        let (id, base) = rx
            .recv_timeout(std::time::Duration::from_millis(1500))
            .ok()?;
        if id != session_id {
            return None;
        }
        let (prefix, images) = match self
            .startup_display_snapshot
            .take()
            .filter(|(snapshot_id, display, _)| snapshot_id == &id && display.len() == base.count)
        {
            Some((_, display, images)) => (Some(display), Some(images)),
            None => (None, None),
        };
        self.advertised_history_base = Some(AdvertisedHistoryBase {
            session_id: id,
            base,
            prefix,
            images,
        });
        Some(base)
    }

    /// Display prefix for a delta History of `count` base messages, if this
    /// client advertised exactly that base for `session_id`.
    pub(in crate::tui::app) fn take_history_base_prefix(
        &mut self,
        session_id: &str,
        count: usize,
    ) -> Option<(
        Vec<DisplayMessage>,
        Option<Vec<crate::session::RenderedImage>>,
    )> {
        let advertised = self.advertised_history_base.as_ref()?;
        if advertised.session_id != session_id || advertised.base.count != count {
            self.advertised_history_base = None;
            return None;
        }
        if advertised.prefix.is_none() && self.pending_startup_transcript.is_some() {
            // The transcript thread already sent the base and renders the
            // display list right after; wait for it rather than refetching.
            if let Some(rx) = self.pending_startup_transcript.take()
                && let Ok(item) = rx.recv_timeout(std::time::Duration::from_secs(2))
            {
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = tx.send(item);
                self.pending_startup_transcript = Some(rx);
                self.poll_pending_startup_transcript();
            }
        }
        let advertised = self.advertised_history_base.take()?;
        let prefix = advertised.prefix?;
        (prefix.len() == count).then_some((prefix, advertised.images))
    }

    pub(in crate::tui::app) fn poll_pending_startup_transcript(&mut self) -> bool {
        let Some(rx) = self.pending_startup_transcript.as_ref() else {
            return false;
        };
        match rx.try_recv() {
            Ok((session_id, display, images)) => {
                self.pending_startup_transcript = None;
                if let Some(advertised) = self.advertised_history_base.as_mut() {
                    if advertised.session_id == session_id
                        && advertised.prefix.is_none()
                        && advertised.base.count == display.len()
                    {
                        advertised.prefix = Some(display.clone());
                        advertised.images = Some(images.clone());
                    }
                } else if self.pending_history_base.is_some() {
                    self.startup_display_snapshot =
                        Some((session_id.clone(), display.clone(), images.clone()));
                }
                if self.display_messages().is_empty() {
                    crate::logging::info(&format!(
                        "[TIMING] startup_transcript_applied: session={}, messages={}, since_app_start={}ms",
                        session_id,
                        display.len(),
                        self.app_started.elapsed().as_millis()
                    ));
                    self.replace_display_messages(display);
                    self.remote_side_pane_images = images;
                    self.invalidate_side_pane_images_signature();
                    self.set_side_panel_snapshot(
                        crate::side_panel::snapshot_for_session(&session_id).unwrap_or_default(),
                    );
                    return true;
                }
                crate::logging::info(&format!(
                    "[TIMING] startup_transcript_skipped: session={}, display_already={}, since_app_start={}ms",
                    session_id,
                    self.display_messages().len(),
                    self.app_started.elapsed().as_millis()
                ));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending_startup_transcript = None;
                false
            }
        }
    }

    pub(super) fn restore_remote_startup_history(&mut self, session_id: &str) {
        let load_start = Instant::now();
        let Ok(mut session) = Session::load_for_remote_startup(session_id) else {
            return;
        };
        self.set_remote_prompt_history_session(session_id);

        let render_start = Instant::now();
        // Narrow scope so render intermediates (rendered messages, display
        // message buffers) drop before we strip and retain the session.
        {
            let (rendered_messages, rendered_images) =
                crate::session::render_messages_and_images(&session);
            let display_messages =
                jcode_tui_messages::display_messages_from_rendered_messages(rendered_messages);
            self.replace_display_messages(display_messages);
            self.remote_side_pane_images = rendered_images;
            self.invalidate_side_pane_images_signature();
        }
        let render_ms = render_start.elapsed().as_millis();

        let image_ms = 0;
        let side_panel = match crate::side_panel::snapshot_for_session(session_id) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                crate::logging::debug(&format!("Could not restore startup side panel: {error}"));
                Default::default()
            }
        };
        self.set_side_panel_snapshot(side_panel);
        self.invalidate_rewind_ui();
        if self.remote_session_id.as_deref() != Some(session_id) {
            self.remote_available_service_tiers = None;
        }
        self.remote_session_id = Some(session_id.to_string());
        let totals = session.token_usage_totals();
        self.apply_history_usage(totals.has_history().then_some(totals), None, true, false);
        session.strip_transcript_for_remote_client();
        // Strip clears transcript vectors but keeps capacity; free buffers.
        session.messages.shrink_to_fit();
        session.env_snapshots.shrink_to_fit();
        session.memory_injections.shrink_to_fit();
        session.replay_events.shrink_to_fit();
        self.session = session;
        // The full deserialized transcript (raw file + Session structs) was a
        // large transient; return the freed arena pages to the OS now instead
        // of waiting for the post-connect client_history_loaded release.
        crate::process_memory::release_retained_heap("remote_startup_history_stripped");
        self.autoreview_enabled = self
            .session
            .autoreview_enabled
            .unwrap_or(crate::config::config().autoreview.enabled);
        self.autojudge_enabled = self
            .session
            .autojudge_enabled
            .unwrap_or(crate::config::config().autojudge.enabled);
        if let Some(model) = self.session.model.clone() {
            self.update_context_limit_for_model(&model, None);
        }
        self.follow_chat_bottom();
        crate::logging::info(&format!(
            "Remote startup fast restore: session={}, display_messages={}, images={}, load={}ms, render={}ms, images_render={}ms, total={}ms",
            session_id,
            self.display_messages.len(),
            self.remote_side_pane_images.len(),
            load_start
                .elapsed()
                .as_millis()
                .saturating_sub(render_ms + image_ms),
            render_ms,
            image_ms,
            load_start.elapsed().as_millis()
        ));
    }
}
