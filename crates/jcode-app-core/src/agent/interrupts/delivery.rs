// Purpose: Inject queued soft interrupts into the conversation as separate messages, relay remote injections and build client delivery events.
// Invariants: A cancelled turn leaves queued prompts undelivered, and each follow-up keeps its own model message, rewind checkpoint and delivery event.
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

impl Agent {
    /// Inject all pending soft interrupt messages into the conversation.
    /// Returns the combined message content and clears the queue.
    pub(in crate::agent) fn inject_soft_interrupts(&mut self) -> Vec<InjectedSoftInterrupt> {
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
            return Vec::new();
        }
        let messages: Vec<SoftInterruptMessage> = {
            let mut queue = match self.soft_interrupt_queue.lock() {
                Ok(queue) => queue,
                Err(_) => {
                    logging::warn(&format!(
                        "AGENT_SOFT_INTERRUPT_INJECT_LOCK_FAILED session={}",
                        self.session_id()
                    ));
                    return Vec::new();
                }
            };
            if queue.is_empty() {
                return Vec::new();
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
        // A wake whose output a turn already showed, or one this provider
        // cannot adopt, would only be read as a prompt.
        let messages = messages
            .into_iter()
            .filter(|message| {
                !(matches!(message.source, SoftInterruptSource::BackgroundTask)
                    && self.provider.is_stale_wake(&message.content))
            })
            .collect();
        self.inject_messages(messages)
    }

    fn inject_messages(
        &mut self,
        messages: Vec<SoftInterruptMessage>,
    ) -> Vec<InjectedSoftInterrupt> {
        let mut injected = Vec::new();
        let mut current_source: Option<SoftInterruptSource> = None;
        let mut current_parts: Vec<String> = Vec::new();
        let mut current_images: Vec<(String, String)> = Vec::new();
        let mut current_ids: Vec<String> = Vec::new();

        let flush_group = |agent: &mut Self,
                           injected: &mut Vec<InjectedSoftInterrupt>,
                           source: SoftInterruptSource,
                           parts: &mut Vec<String>,
                           images: &mut Vec<(String, String)>,
                           ids: &mut Vec<String>| {
            if parts.is_empty() && images.is_empty() {
                ids.clear();
                return;
            }
            let content = parts.join("\n\n");
            parts.clear();
            let checkpoint = agent.checkpoint_user_input(
                &content,
                !images.is_empty(),
                !matches!(
                    source,
                    SoftInterruptSource::User | SoftInterruptSource::JarvisUser
                ),
            );
            let mut blocks: Vec<ContentBlock> = std::mem::take(images)
                .into_iter()
                .map(|(media_type, data)| ContentBlock::attachment(media_type, data))
                .collect();
            if !content.is_empty() {
                blocks.push(ContentBlock::Text {
                    text: content.clone(),
                    cache_control: None,
                });
            }
            if matches!(
                source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            ) {
                agent.auto_poke_guard = Default::default();
            }
            agent.add_message_with_display_role(
                Role::User,
                blocks,
                soft_interrupt_session_display_role(source),
            );
            if let Err(error) = agent.bind_user_checkpoint(checkpoint) {
                logging::warn(&format!("Steering checkpoint binding failed: {error:#}"));
            }
            injected.push(InjectedSoftInterrupt {
                content,
                source,
                client_ids: std::mem::take(ids),
            });
        };

        for message in messages {
            // Every message gets its own model message: each user follow-up
            // keeps its own rewind checkpoint, and notifications keep their
            // own delivery events and transcript entries.
            match current_source {
                Some(source) => {
                    flush_group(
                        self,
                        &mut injected,
                        source,
                        &mut current_parts,
                        &mut current_images,
                        &mut current_ids,
                    );
                    current_source = Some(message.source);
                }
                None => current_source = Some(message.source),
            }
            current_parts.push(message.content);
            current_images.extend(message.images);
            current_ids.extend(message.client_id);
        }

        if let Some(source) = current_source {
            flush_group(
                self,
                &mut injected,
                source,
                &mut current_parts,
                &mut current_images,
                &mut current_ids,
            );
        }

        self.persist_session_best_effort("soft interrupt injection");
        logging::info(&format!(
            "AGENT_SOFT_INTERRUPT_INJECT_COMMIT session={} groups={} total_content_bytes={}",
            self.session_id(),
            injected.len(),
            injected
                .iter()
                .map(|interrupt| interrupt.content.len())
                .sum::<usize>()
        ));
        injected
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
        let injected = self.inject_soft_interrupts();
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

    /// Take a steer Claude Code's CLI has started off the queue. It stays there
    /// until now so that one the CLI never starts is delivered at point D.
    fn take_started_steer(
        &self,
        content: &str,
        client_ids: &[String],
    ) -> Option<SoftInterruptMessage> {
        let mut queue = self
            .soft_interrupt_queue
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let index = queue.iter().position(|message| {
            matches!(
                message.source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            ) && message.content == content
                && message.client_id.as_ref() == client_ids.first()
        })?;
        Some(queue.remove(index))
    }

    /// Record a message another agent loop (a remote one, or Claude Code's CLI)
    /// injected mid-turn, as if the local loop had injected it, and return the
    /// client notification. `text` is the reply streamed since the last
    /// recorded message.
    pub(in crate::agent) fn record_relayed_soft_interrupt(
        &mut self,
        text: &mut String,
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
        // A gateway takes the message off the queue itself, before it sends it.
        if !self.provider.relays_remote_agent_activity() {
            // The reply so far came before the steer.
            if !text.trim().is_empty() {
                self.add_message(
                    Role::Assistant,
                    vec![ContentBlock::Text {
                        text: std::mem::take(text),
                        cache_control: None,
                    }],
                );
            }
            if let Some(message) = self.take_started_steer(&content, &client_ids) {
                let injected = self.inject_messages(vec![message]);
                let events = Self::build_soft_interrupt_events(injected, "C", None);
                if let Some(event) = events.into_iter().next() {
                    return event;
                }
            }
        }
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
        self.persist_session_best_effort("relayed soft interrupt");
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
    ) -> PostToolInterruptOutcome {
        self.maybe_queue_todo_adoption_nudge();
        self.maybe_queue_swarm_nudge(swarm_nudge, tools);
        let injected = self.inject_soft_interrupts();
        if !injected.is_empty() {
            PostToolInterruptOutcome::SoftInterrupt {
                injected,
                point: "D",
            }
        } else {
            PostToolInterruptOutcome::NoInterrupt
        }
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
