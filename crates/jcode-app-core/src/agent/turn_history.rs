// Purpose: Render session history, emit context events and append user input with optional display roles.
// Invariants: Keep compacted context and rendered images aligned with the visible message sequence.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/conversation_reset.rs
// ├── crates/jcode-app-core/src/agent/messages.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/video.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_history.rs
// ├── crates/jcode-app-core/src/agent/prompting_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/server/comm_control/handoff.rs
// └── crates/jcode-app-core/src/server/comm_sync.rs
use super::*;

impl Agent {
    /// Get conversation history for sync
    pub fn get_history(&self) -> Vec<HistoryMessage> {
        crate::session::render_messages(&self.session)
            .into_iter()
            .map(|msg| HistoryMessage {
                response_stats: msg.response_stats,
                role: msg.role,
                content: msg.content,
                tool_calls: if msg.tool_calls.is_empty() {
                    None
                } else {
                    Some(msg.tool_calls)
                },
                tool_data: msg.tool_data,
            })
            .collect()
    }

    /// Borrow the in-memory session so history assembly need not re-read the
    /// (possibly tens of MB) persisted snapshot.
    pub fn session_for_history(&self) -> &crate::session::Session {
        &self.session
    }

    pub fn get_history_and_rendered_images(
        &self,
    ) -> (Vec<HistoryMessage>, Vec<crate::session::RenderedImage>) {
        let (messages, images) = crate::session::render_messages_and_images(&self.session);
        let history = messages
            .into_iter()
            .map(|msg| HistoryMessage {
                response_stats: msg.response_stats,
                role: msg.role,
                content: msg.content,
                tool_calls: if msg.tool_calls.is_empty() {
                    None
                } else {
                    Some(msg.tool_calls)
                },
                tool_data: msg.tool_data,
            })
            .collect();
        (history, images)
    }

    pub fn get_history_and_rendered_images_with_compacted_history(
        &self,
        compacted_history_visible: usize,
    ) -> (
        Vec<HistoryMessage>,
        Vec<crate::session::RenderedImage>,
        Option<crate::session::RenderedCompactedHistoryInfo>,
    ) {
        let (messages, images, compacted_info) =
            crate::session::render_messages_and_images_with_compacted_history(
                &self.session,
                compacted_history_visible,
            );
        let history = messages
            .into_iter()
            .map(|msg| HistoryMessage {
                response_stats: msg.response_stats,
                role: msg.role,
                content: msg.content,
                tool_calls: if msg.tool_calls.is_empty() {
                    None
                } else {
                    Some(msg.tool_calls)
                },
                tool_data: msg.tool_data,
            })
            .collect();
        (history, images, compacted_info)
    }

    pub fn get_tool_call_summaries(&self, limit: usize) -> Vec<crate::protocol::ToolCallSummary> {
        crate::session::summarize_tool_calls(&self.session, limit)
    }
}

impl Agent {
    /// Turn preparation runs before the streaming loop installs its sender.
    /// Publish each newly appended context message explicitly so clients see a
    /// new transcript entry, rather than silently changing only model history.
    pub(super) fn emit_context_messages_since(
        &self,
        start: usize,
        event_tx: &mpsc::UnboundedSender<ServerEvent>,
    ) {
        for message in &self.session.messages[start..] {
            let content = message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            if event_tx
                .send(ServerEvent::SoftInterruptInjected {
                    content,
                    display_role: Some(
                        match message.display_role {
                            Some(crate::session::StoredDisplayRole::JarvisUser) => "jarvis_user",
                            Some(crate::session::StoredDisplayRole::FileActivity) => {
                                "file_activity"
                            }
                            Some(crate::session::StoredDisplayRole::BackgroundTask) => {
                                "background_task"
                            }
                            _ => "system",
                        }
                        .to_string(),
                    ),
                    point: "context".to_string(),
                    tools_skipped: None,
                    client_ids: Vec::new(),
                })
                .is_err()
            {
                logging::debug(&format!(
                    "Context message receiver disconnected for session {}",
                    self.session.id
                ));
                break;
            }
        }
    }

    /// Persist a model-visible `<system-reminder>` message at the tail
    /// of the transcript so it does not disturb the cached prompt prefix.
    pub(in crate::agent) fn append_turn_system_reminder(&mut self, reminder: &str) -> Result<()> {
        let reminder = reminder.trim();
        if reminder.is_empty() {
            return Ok(());
        }
        self.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text: format!("<system-reminder>\n{reminder}\n</system-reminder>"),
                cache_control: None,
            }],
            Some(crate::session::StoredDisplayRole::System),
        );
        self.session.save()
    }

    /// Append and persist a user message without starting a model turn.
    pub(crate) fn append_user_context_message(
        &mut self,
        user_message: &str,
        images: Vec<(String, String)>,
    ) -> Result<()> {
        let checkpoint = self.checkpoint_user_input(user_message, !images.is_empty(), false);
        self.append_user_context_message_with_display_role(
            user_message,
            images,
            None,
            false,
            false,
        )?;
        self.bind_user_checkpoint(checkpoint)
    }

    pub(super) fn append_user_context_message_with_display_role(
        &mut self,
        user_message: &str,
        images: Vec<(String, String)>,
        display_role: Option<crate::session::StoredDisplayRole>,
        // A synthetic continuation (reload recovery) resumes the previous
        // turn, so it must not start a new model-usage turn.
        continues_turn: bool,
        admit: bool,
    ) -> Result<()> {
        for (mime, data) in &images {
            if mime.starts_with("video/") {
                crate::message::video::validate(mime, data)?;
            }
        }
        let mut blocks: Vec<ContentBlock> = images
            .into_iter()
            .map(|(media_type, data)| ContentBlock::attachment(media_type, data))
            .collect();
        let text = if continues_turn {
            user_message.to_string()
        } else {
            crate::prompt::with_swarm_user_message_reminder(
                user_message,
                self.provider.reasoning_effort().as_deref(),
            )
        };
        blocks.push(ContentBlock::Text {
            text,
            cache_control: None,
        });

        if blocks.len() > 1 {
            crate::logging::info(&format!(
                "Agent received message with {} attachment(s)",
                blocks.len() - 1
            ));
        }

        let start = self.session.messages.len();
        let usage_turn = self.session.model_usage_turn_id.clone();
        let starts_turn = !continues_turn && (blocks.len() > 1 || !user_message.trim().is_empty());
        let mut input_id = self.add_message_with_display_role(Role::User, blocks, display_role);
        let delivery = self.turn_delivery.clone();
        self.name_delivery(delivery.as_deref());
        if let Some(message) = self.session.messages.last() {
            input_id.clone_from(&message.id);
        }
        if starts_turn {
            self.begin_model_usage_turn(&input_id);
        }
        if admit && self.on_claude_code() {
            self.claude_transient.clear();
            if continues_turn || jcode_message_types::is_provider_wake(user_message) {
                self.claude_transient.push(input_id.clone());
            } else if let Err(error) = self.prepare_claude_group(start) {
                self.take_back_input(start);
                self.session.model_usage_turn_id = usage_turn;
                return Err(error);
            }
        }
        if delivery.is_none() && !self.on_claude_code() {
            return self.commit_deliveries(Vec::new()).map(drop);
        }
        let saved = self.commit_deliveries(delivery.into_iter().collect());
        if matches!(saved, Ok(true)) {
            self.turn_delivery = None;
            return Ok(());
        }
        // `turn_delivery` stays set: the caller queues the message again.
        self.take_back_input(start);
        self.session.model_usage_turn_id = usage_turn;
        saved?;
        anyhow::bail!("Session is not runnable here: it moved to another machine")
    }
}

impl Agent {
    /// Build the immutable admission for exactly the suffix selected by this
    /// request, before appending any memory-only or subscription reminders.
    pub(in crate::agent) fn turn_launch_context(
        &mut self,
        len: usize,
    ) -> Result<jcode_provider_core::SessionLaunchContext> {
        let mut context = crate::session_env::session_launch_context(&self.session.id);
        // Native agent-loop adapters build a single task, not the
        // transcript consumed by the Claude Code runtime.
        if self.on_claude_code()
            && !self.provider.owns_agent_loop()
            && let Some(owner) = self.execution_lock.clone()
        {
            context.admission = Some(
                self.session
                    .claude_selection(owner, len, &self.claude_transient)
                    .map_err(crate::session::SessionSaveError::wrap)?,
            );
        }
        Ok(context)
    }
}
