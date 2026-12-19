// Purpose: Combine local process, Claude, recent closure and remote streaming records for live row predicates.
// Invariants: Ignore the current session for recent closure and replace synthetic cloud markers only for matching cloud rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-base/src/claude_live.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/session/window_closures.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-storage/src/active_pids.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_presence.rs
// ├── crates/jcode-tui/src/tui/session_picker/construct.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/matching.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
use super::*;

impl SessionPicker {
    /// Snapshot the active-pid registry + streaming markers into the picker.
    pub(in crate::tui) fn refresh_live_presence(&mut self) {
        self.live_presence = crate::session::session_presence()
            .into_iter()
            .map(|presence| (presence.session_id.clone(), presence))
            .collect();
        if let Ok(sessions) = crate::claude_live::live_claude_sessions() {
            for session in sessions {
                let session_id = format!("claude:{}", session.session_id);
                self.live_presence.insert(
                    session_id.clone(),
                    crate::session::SessionPresence {
                        session_id,
                        pid: session.pid,
                        streaming: false,
                        streaming_since: None,
                        internal: false,
                    },
                );
            }
        }
        self.recent_window_closures =
            crate::session::recent_window_closures(std::time::Duration::from_secs(
                crate::config::config().display.resume_recent_close_seconds,
            ));
        self.merge_cloud_presence();
        self.live_presence_refreshed_at = Some(std::time::Instant::now());
    }

    /// A recent final-client EOF, not recent messages or a daemon-owned Agent.
    pub(in crate::tui) fn session_recently_closed(&self, session: &SessionInfo) -> bool {
        if self.session_is_current(session) {
            return false;
        }
        let seconds = crate::config::config().display.resume_recent_close_seconds;
        seconds > 0
            && self
                .recent_window_closures
                .get(&session.id)
                .is_some_and(|at| {
                    chrono::Utc::now()
                        .signed_duration_since(*at)
                        .to_std()
                        .is_ok_and(|age| age <= std::time::Duration::from_secs(seconds))
                })
    }

    /// Whether the session has a live process right now.
    pub(in crate::tui) fn session_is_live(&self, session: &SessionInfo) -> bool {
        self.live_presence.contains_key(&session.id)
    }

    /// Whether the session's live process is streaming a model response.
    pub(in crate::tui) fn session_is_streaming(&self, session: &SessionInfo) -> bool {
        self.live_presence
            .get(&session.id)
            .is_some_and(|presence| presence.streaming)
    }

    /// How long the session's current streaming turn has been running.
    #[cfg(test)]
    pub(in crate::tui) fn session_streaming_duration(
        &self,
        session: &SessionInfo,
    ) -> Option<std::time::Duration> {
        self.live_presence
            .get(&session.id)
            .and_then(|presence| presence.streaming_since)
            .and_then(
                |since| match std::time::SystemTime::now().duration_since(since) {
                    Ok(duration) => Some(duration),
                    Err(error) => {
                        // Session-presence timestamps can be in the future after clock drift.
                        crate::logging::debug(&format!(
                            "Cannot display future session streaming timestamp: {error}"
                        ));
                        None
                    }
                },
            )
    }
}

impl SessionPicker {
    pub(super) fn presence_sessions(&self) -> impl Iterator<Item = &SessionInfo> {
        self.all_sessions
            .iter()
            .chain(self.all_orphan_sessions.iter())
            .chain(
                self.all_server_groups
                    .iter()
                    .flat_map(|group| group.sessions.iter()),
            )
    }

    /// Overlay remote running turns onto the local presence snapshot.
    pub(super) fn merge_cloud_presence(&mut self) {
        self.live_presence
            .retain(|_, presence| !(presence.pid == 0 && presence.streaming));
        for (session_id, since) in &self.cloud_presence.streaming {
            let is_cloud = self.presence_sessions().any(|session| {
                session.id == *session_id && session.server_icon.as_deref() == Some("☁")
            });
            if !is_cloud {
                continue;
            }
            self.live_presence.insert(
                session_id.clone(),
                crate::session::SessionPresence {
                    session_id: session_id.clone(),
                    pid: 0,
                    streaming: true,
                    streaming_since: *since,
                    internal: false,
                },
            );
        }
    }
    pub(super) fn selected_live_claude_target(&self) -> Option<ResumeTarget> {
        let session = self.selected_session()?;
        if session.source != SessionSource::ClaudeCode || !self.session_is_live(session) {
            return None;
        }
        Some(session.resume_target.clone())
    }

    /// Whether the current picker view contains a running session whose status
    /// glyph needs animated redraws.
    pub(crate) fn has_visible_running_sessions(&self) -> bool {
        self.visible_session_iter()
            .any(|session| self.session_is_streaming(session))
    }
}
