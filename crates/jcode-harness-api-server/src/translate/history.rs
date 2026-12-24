// Purpose: Separate recovery, model probes, rewinds and transcript replies on the shared history channel.
// Invariants: Recovery consumes one subscription correlation. Only fresh activity snapshots can change observed turn state.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// ├── crates/jcode-harness-api-server/src/translate/control_replies.rs
// ├── crates/jcode-harness-api-server/src/translate/models.rs
// ├── crates/jcode-harness-api-server/src/translate/rewind.rs
// ├── crates/jcode-harness-api-server/src/translate_attachment_frames.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/translate/history.rs
// ├── crates/jcode-harness-api-server/src/translate.rs
// └── crates/jcode-harness-api-server/src/translate/events/admitted_event.rs

use super::*;

impl BridgeState {
    pub(super) fn history_event(
        &mut self,
        event: &Value,
        history_activity: Option<bool>,
    ) -> Vec<ServerFrame> {
        let id = event["id"].as_u64().unwrap_or(0);
        // The daemon volunteers the full session set on `history`,
        // which is the only place it appears: remember it so
        // `list_sessions` can answer with more than this connection.
        self.note_sessions(event);
        if let Some(api_id) = self.take_simple(id, SimpleKind::OkOnHistory) {
            return vec![ServerFrame::reply(api_id, ApiEvent::Ok)];
        }
        if self
            .pending_recovery_history
            .as_ref()
            .is_some_and(|(subscribe_id, target)| {
                *subscribe_id == id
                    && event["session_id"].as_str().is_some_and(|sid| {
                        !sid.is_empty() && target.as_deref().is_none_or(|target| target == sid)
                    })
            })
        {
            self.pending_recovery_history = None;
            let mut frames: Vec<_> = Self::attachment_recovery(event).into_iter().collect();
            frames.extend(Self::side_panel_frame(
                event["session_id"].as_str().unwrap_or(""),
                &event["side_panel"],
            ));
            frames.extend(Self::applet_frame(
                event["session_id"].as_str().unwrap_or(""),
                &event["applets"],
            ));
            return frames;
        }
        // The catalog probe rides the same `history` reply shape but
        // carries no messages: it is model identity, not transcript.
        if self.pending_model_probe == Some(id) {
            self.pending_model_probe = None;
            self.note_models(event);
            return vec![
                ServerFrame::event(self.model_info(self.session(), event)),
                ServerFrame::event(self.runtime_info()),
            ];
        }
        // A `list_models` that arrived before the catalog did: the
        // client asked too early, so answer it now that it is here.
        if let Some(api_id) = self.take_simple(id, SimpleKind::Models) {
            self.note_models(event);
            return vec![ServerFrame::reply(
                api_id,
                ApiEvent::Models {
                    session_id: self.session(),
                    models: self.available_models.clone(),
                    current: self.current_model.clone(),
                },
            )];
        }
        if let Some(api_id) = self.take_simple(id, SimpleKind::RuntimeInfo) {
            self.note_models(event);
            return vec![ServerFrame::reply(api_id, self.runtime_info())];
        }
        let rewind_history = self.rewind_history_pending(id);
        let api_id = self.take_simple(id, SimpleKind::History);
        if api_id.is_none() && !rewind_history {
            return vec![];
        }
        let mut messages: Vec<HistoryMessage> =
            event["messages"]
                .as_array()
                .map_or_else(Vec::new, |messages| {
                    messages
                        .iter()
                        .map(|m| HistoryMessage {
                            response_stats: usage::response_stats(&m["response_stats"]),
                            role: jcode_harness_api::transcript::history_role(
                                m["role"].as_str().unwrap_or(""),
                                m["content"].as_str().unwrap_or(""),
                            )
                            .to_owned(),
                            content: m["content"].as_str().unwrap_or("").to_string(),
                            tool: Self::history_tool(m),
                        })
                        .collect()
                });
        // A stored terminal-looking row can still belong to a running
        // turn (e.g. an automatic continuation). Do not show a footer yet.
        if history_activity == Some(true) {
            let start = messages.iter().rposition(|m| m.role == "user").unwrap_or(0);
            for message in &mut messages[start..] {
                message.response_stats = None;
            }
        }
        let images = Self::images(event);
        let history = ApiEvent::History {
            session_id: self.session(),
            messages,
            images,
        };
        let mut frames = vec![match api_id {
            Some(api_id) => ServerFrame::reply(api_id, history),
            None => ServerFrame::event(history),
        }];
        // A snapshot requested before newer stream/terminal events must
        // not resurrect a completed turn or stop a newly started one.
        let fresh_activity =
            self.pending_activity_snapshots.remove(&id) == Some(self.activity_version);
        if fresh_activity && let Some(active) = history_activity {
            self.observed_turn_active = active;
            frames.push(ServerFrame::event(ApiEvent::SessionStatus {
                session_id: self.session(),
                status: if active { "running" } else { "idle" }.into(),
                pending_soft_interrupts: None,
            }));
        }
        // Correlation establishes ownership, but reject a conflicting
        // explicit session id rather than hydrating the wrong panel.
        if event["session_id"]
            .as_str()
            .is_none_or(|sid| Some(sid) == self.session_id.as_deref())
        {
            frames.extend(Self::side_panel_frame(
                &self.session(),
                &event["side_panel"],
            ));
            frames.extend(Self::applet_frame(&self.session(), &event["applets"]));
        }
        frames
    }

    /// Record the session set the daemon reported, plus any working
    /// directory it mentioned. Kept separate so both the attach probe and an
    /// explicit history request feed the same list.
    fn note_sessions(&mut self, event: &Value) {
        if let Some(all) = event["all_sessions"].as_array() {
            let listed: Vec<String> = all
                .iter()
                .filter_map(|v| v.as_str())
                .map(str::to_string)
                .collect();
            if !listed.is_empty() {
                self.known_sessions = listed;
            }
        }
        if let Some(dir) = event["working_dir"].as_str()
            && let Some(session_id) = event["session_id"].as_str()
        {
            self.session_dirs
                .insert(session_id.to_string(), dir.to_string());
        }
    }
}
