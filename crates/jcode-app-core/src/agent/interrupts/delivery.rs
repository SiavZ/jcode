// Purpose: Inject queued soft interrupts into the conversation as separate messages, relay remote injections and build client delivery events.
// Invariants: A cancelled turn or a failed save leaves prompts queued, and each follow-up keeps its own model message, rewind checkpoint and delivery event.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/interrupts/delivery.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use super::Agent;
use super::{
    InjectedSoftInterrupt, NoToolCallOutcome, PostToolInterruptOutcome, SoftInterruptMessage,
    SoftInterruptSource, SwarmNudge,
};
use crate::logging;
use crate::message::{ContentBlock, Role, ToolDefinition};
use crate::protocol::ServerEvent;
use crate::session::StoredDisplayRole;
use anyhow::Result;
fn soft_interrupt_session_display_role(source: SoftInterruptSource) -> Option<StoredDisplayRole> {
    match source {
        SoftInterruptSource::User => None,
        SoftInterruptSource::JarvisUser => Some(StoredDisplayRole::JarvisUser),
        SoftInterruptSource::System | SoftInterruptSource::PeerMessage => {
            Some(StoredDisplayRole::System)
        }
        SoftInterruptSource::FileActivity => Some(StoredDisplayRole::FileActivity),
        SoftInterruptSource::BackgroundTask => Some(StoredDisplayRole::BackgroundTask),
    }
}

fn soft_interrupt_protocol_display_role(role: Option<StoredDisplayRole>) -> Option<String> {
    role.map(|role| {
        match role {
            StoredDisplayRole::JarvisUser => "jarvis_user",
            StoredDisplayRole::System => "system",
            StoredDisplayRole::BackgroundTask => "background_task",
            StoredDisplayRole::FileActivity => "file_activity",
        }
        .to_owned()
    })
}

/// Whether a stored message has the text and the files of a queued one.
pub(super) fn is_input(
    stored: &crate::session::StoredMessage,
    queued: &SoftInterruptMessage,
) -> bool {
    let (texts, files): (Vec<_>, Vec<_>) = stored
        .content
        .iter()
        .partition(|block| matches!(block, ContentBlock::Text { .. }));
    let texts = texts.into_iter().filter_map(|block| match block {
        ContentBlock::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    let queued_files = queued.images.iter().cloned();
    texts.collect::<String>() == queued.content
        && files
            .into_iter()
            .cloned()
            .eq(queued_files.map(|(media_type, data)| ContentBlock::attachment(media_type, data)))
}

impl Agent {
    /// Drop the disk copies of messages that the saved transcript holds, or that
    /// have nothing to run.
    pub(crate) fn forget_soft_interrupts(&self, client_ids: Vec<String>) {
        if client_ids.is_empty() {
            return;
        }
        if let Err(error) =
            crate::soft_interrupt_store::remove_by_client_ids(self.session_id(), &client_ids)
        {
            logging::warn(&format!(
                "Failed to drop delivered messages of {}: {error:#}",
                self.session_id()
            ));
        }
    }

    /// Name the input just added to the transcript after the queued message it
    /// delivers, so that a restore finds it.
    pub(in crate::agent) fn name_delivery(&mut self, client_id: Option<&str>) {
        if let Some(id) = client_id.and_then(crate::soft_interrupt_store::delivery_id)
            && let Some(message) = self.session.messages.last_mut()
        {
            message.id = id.to_string();
        }
    }

    /// Inject all pending soft interrupt messages into the conversation.
    /// Clears the queue and returns what a client may show. After a failed save
    /// the messages are queued again and the turn must end.
    pub(in crate::agent) fn inject_soft_interrupts(
        &mut self,
    ) -> Result<Vec<InjectedSoftInterrupt>> {
        // A cancelled turn never makes another request. Injecting now would
        // put the user's next prompt into history with no reply, and the
        // client would treat it as delivered. Esc after typing a follow-up
        // must stop this turn and run that prompt, so leave it queued: the
        // client recovers it and sends it as the next turn.
        if self.is_graceful_shutdown() {
            if self.has_soft_interrupts() {
                logging::info(&format!(
                    "AGENT_SOFT_INTERRUPT_INJECT_SKIPPED_CANCELLED session={} pending_count={}",
                    self.session_id(),
                    self.soft_interrupt_count()
                ));
            }
            return Ok(Vec::new());
        }
        let messages: Vec<SoftInterruptMessage> = {
            let mut queue = match self.soft_interrupt_queue.lock() {
                Ok(queue) => queue,
                Err(_) => {
                    logging::warn(&format!(
                        "AGENT_SOFT_INTERRUPT_INJECT_LOCK_FAILED session={}",
                        self.session_id()
                    ));
                    return Ok(Vec::new());
                }
            };
            if queue.is_empty() {
                return Ok(Vec::new());
            }
            logging::info(&format!(
                "AGENT_SOFT_INTERRUPT_INJECT_DRAIN session={} pending_count={} urgent_count={} total_content_bytes={}",
                self.session_id(),
                queue.len(),
                queue.iter().filter(|message| message.urgent).count(),
                queue
                    .iter()
                    .map(|message| message.content.len())
                    .sum::<usize>()
            ));
            queue.drain(..).collect()
        };
        let (spent, messages): (Vec<_>, Vec<_>) = messages
            .into_iter()
            .partition(|message| self.is_spent_wake(message));
        let ids = |messages: &[SoftInterruptMessage]| -> Vec<String> {
            let ids = messages.iter().filter_map(|m| m.client_id.clone());
            ids.collect()
        };
        self.forget_soft_interrupts(ids(&spent));

        let start = self.session.messages.len();
        let mut injected = Vec::new();
        // Every message gets its own model message: each user follow-up
        // keeps its own rewind checkpoint, and notifications keep their
        // own delivery events and transcript entries.
        for message in &messages {
            let (content, source) = (message.content.clone(), message.source);
            let from_person = matches!(
                source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            );
            let checkpoint =
                self.checkpoint_user_input(&content, !message.images.is_empty(), !from_person);
            let files = message.images.iter().cloned();
            let mut blocks: Vec<ContentBlock> = files
                .map(|(media_type, data)| ContentBlock::attachment(media_type, data))
                .collect();
            if !content.is_empty() {
                blocks.push(ContentBlock::Text {
                    text: content.clone(),
                    cache_control: None,
                });
            }
            if from_person {
                self.auto_poke_guard = Default::default();
            }
            self.add_message_with_display_role(
                Role::User,
                blocks,
                soft_interrupt_session_display_role(source),
            );
            self.name_delivery(message.client_id.as_deref());
            if let Err(error) = self.bind_user_checkpoint(checkpoint) {
                logging::warn(&format!("Steering checkpoint binding failed: {error:#}"));
            }
            // A client matches its own input by id. A notice has no sender.
            let shown = |id: &&String| {
                from_person || crate::soft_interrupt_store::delivery_id(id).is_none()
            };
            injected.push(InjectedSoftInterrupt {
                content,
                source,
                client_ids: message.client_id.iter().filter(shown).cloned().collect(),
            });
        }

        if let Err(error) = self.session.save() {
            // Nothing read them yet: they stay queued and on disk.
            self.session.truncate_messages(start);
            self.soft_interrupt_queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .splice(0..0, messages);
            return Err(error.context("Could not save the queued messages"));
        }
        self.forget_soft_interrupts(ids(&messages));
        logging::info(&format!(
            "AGENT_SOFT_INTERRUPT_INJECT_COMMIT session={} groups={} total_content_bytes={}",
            self.session_id(),
            injected.len(),
            injected
                .iter()
                .map(|interrupt| interrupt.content.len())
                .sum::<usize>()
        ));
        Ok(injected)
    }

    pub(in crate::agent) fn handle_streaming_no_tool_calls(
        &mut self,
        stop_reason: Option<&str>,
        incomplete_continuations: &mut u32,
    ) -> Result<NoToolCallOutcome> {
        if self.maybe_continue_incomplete_response(stop_reason, incomplete_continuations)? {
            return Ok(NoToolCallOutcome::ContinueWithoutEvent);
        }
        if self.maybe_continue_stranded_tool_use(stop_reason, incomplete_continuations)? {
            return Ok(NoToolCallOutcome::ContinueWithoutEvent);
        }
        logging::info("Turn complete - no tool calls");
        let injected = self.inject_soft_interrupts()?;
        if !injected.is_empty() {
            return Ok(NoToolCallOutcome::ContinueWithSoftInterrupt {
                injected,
                point: "B",
            });
        }
        Ok(NoToolCallOutcome::Break)
    }

    /// Both delivery confirmation and persistence must agree on provenance.
    /// Only legacy events without a caller id need content-based recovery.
    pub(crate) fn relayed_display_role(
        content: &str,
        display_role: Option<&str>,
        client_ids: &[String],
    ) -> Option<StoredDisplayRole> {
        match display_role {
            Some("user") => None,
            Some("jarvis_user") => Some(StoredDisplayRole::JarvisUser),
            Some("file_activity") => Some(StoredDisplayRole::FileActivity),
            Some("background_task") => Some(StoredDisplayRole::BackgroundTask),
            // Unknown future notice types must not acknowledge user input.
            Some(_) => Some(StoredDisplayRole::System),
            None if client_ids.is_empty() => crate::message::legacy_display_role(content),
            None => None,
        }
    }

    /// Record a message a remote agent loop injected mid-turn, as if the
    /// local loop had injected it, and return the client notification.
    pub(in crate::agent) fn record_relayed_soft_interrupt(
        &mut self,
        content: String,
        display_role: Option<String>,
        client_ids: Vec<String>,
    ) -> ServerEvent {
        logging::info(&format!(
            "AGENT_SOFT_INTERRUPT_RELAYED session={} content_bytes={} client_ids={}",
            self.session_id(),
            content.len(),
            client_ids.len()
        ));
        let role = Self::relayed_display_role(&content, display_role.as_deref(), &client_ids);
        if matches!(role, None | Some(StoredDisplayRole::JarvisUser)) {
            self.auto_poke_guard = Default::default();
        }
        self.add_message_with_display_role(
            Role::User,
            vec![ContentBlock::Text {
                text: content.clone(),
                cache_control: None,
            }],
            role,
        );
        self.name_delivery(client_ids.first().map(String::as_str));
        match self.session.save() {
            Ok(()) => self.forget_soft_interrupts(client_ids.clone()),
            Err(error) => logging::warn(&format!(
                "Failed to persist relayed soft interrupt for {}: {error:#}",
                self.session_id()
            )),
        }
        ServerEvent::SoftInterruptInjected {
            content,
            display_role: soft_interrupt_protocol_display_role(role),
            point: "remote".to_string(),
            tools_skipped: None,
            client_ids,
        }
    }

    /// Queue a one-shot todo adoption nudge when the session keeps calling
    /// tools without ever starting a todo plan.
    fn maybe_queue_todo_adoption_nudge(&self) {
        let mut already_nudged = false;
        let mut names = Vec::new();
        for message in &self.session.messages {
            for block in &message.content {
                match block {
                    ContentBlock::ToolUse { name, .. } => names.push(name.as_str()),
                    ContentBlock::Text { text, .. }
                        if message.role == Role::User
                            && text.contains(crate::todo::TODO_ADOPTION_NUDGE_MESSAGE) =>
                    {
                        already_nudged = true;
                    }
                    _ => {}
                }
            }
        }
        if !crate::todo::todo_adoption_nudge_due(names.iter().copied(), false, already_nudged) {
            return;
        }
        let has_todos = crate::todo::load_todos(self.session_id())
            .map(|todos| !todos.is_empty())
            .unwrap_or(false);
        if has_todos {
            return;
        }
        logging::info(&format!(
            "AGENT_TODO_ADOPTION_NUDGE session={} tool_calls={}",
            self.session_id(),
            names.len()
        ));
        self.queue_soft_interrupt(
            crate::todo::TODO_ADOPTION_NUDGE_MESSAGE.to_string(),
            Vec::new(),
            false,
            SoftInterruptSource::System,
        );
    }

    pub(in crate::agent) fn maybe_queue_swarm_nudge(
        &self,
        swarm_nudge: &SwarmNudge,
        tools: &[ToolDefinition],
    ) {
        if self.session.parent_id.is_none()
            && !self.is_graceful_shutdown()
            && swarm_nudge.take_if_due(self.session_id(), tools)
        {
            self.queue_soft_interrupt(
                crate::todo::SWARM_PARALLELISM_NUDGE_MESSAGE.to_owned(),
                Vec::new(),
                false,
                SoftInterruptSource::System,
            );
        }
    }

    pub(in crate::agent) fn take_post_tool_soft_interrupt(
        &mut self,
        swarm_nudge: &SwarmNudge,
        tools: &[ToolDefinition],
    ) -> Result<PostToolInterruptOutcome> {
        self.maybe_queue_todo_adoption_nudge();
        self.maybe_queue_swarm_nudge(swarm_nudge, tools);
        let injected = self.inject_soft_interrupts()?;
        if injected.is_empty() {
            return Ok(PostToolInterruptOutcome::NoInterrupt);
        }
        Ok(PostToolInterruptOutcome::SoftInterrupt {
            injected,
            point: "D",
        })
    }

    pub(in crate::agent) fn build_soft_interrupt_events(
        injected: Vec<InjectedSoftInterrupt>,
        point: &'static str,
        tools_skipped: Option<usize>,
    ) -> Vec<ServerEvent> {
        logging::info(&format!(
            "AGENT_SOFT_INTERRUPT_EVENTS_BUILD groups={} point={} tools_skipped={:?} total_content_bytes={}",
            injected.len(),
            point,
            tools_skipped,
            injected
                .iter()
                .map(|interrupt| interrupt.content.len())
                .sum::<usize>()
        ));
        injected
            .into_iter()
            .enumerate()
            .map(|(idx, interrupt)| ServerEvent::SoftInterruptInjected {
                content: interrupt.content,
                display_role: soft_interrupt_protocol_display_role(
                    soft_interrupt_session_display_role(interrupt.source),
                ),
                point: point.to_string(),
                tools_skipped: if idx == 0 { tools_skipped } else { None },
                client_ids: interrupt.client_ids,
            })
            .collect()
    }
}
