// Purpose: Manage queued input, persisted alerts, shutdown signals and interrupt delivery.
// Invariants: Keep urgent input observable and report frozen snapshot sizes without exposing content.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/interrupts/commit.rs
// ├── crates/jcode-app-core/src/agent/interrupts/delivery.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/agent/turn_ownership.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/cache_tracker.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/idle_hibernation.rs
// ├── crates/jcode-app-core/src/agent/interrupts/delivery.rs
// ├── crates/jcode-app-core/src/agent/session_restore.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/swarm_reminder_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/entry.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_loops_tests.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/checkpoint_input.rs
// ├── crates/jcode-app-core/src/agent_tests/soft_interrupt_images.rs
// ├── crates/jcode-app-core/src/server/comm_control_assigned.rs
// ├── crates/jcode-app-core/src/server/comm_session_inherited_policy_tests.rs
// └── crates/jcode-app-core/src/server/worker_revive.rs
use super::Agent;
use super::turn_ownership::SwarmNudge;
use crate::logging;
use jcode_agent_runtime::{
    InterruptSignal, SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource,
};
use std::sync::Arc;

fn frozen_snapshot_memory_profile(
    locked_tools: Option<&[crate::message::ToolDefinition]>,
    agents_md: Option<&String>,
    skills: &[crate::prompt::SkillInfo],
) -> serde_json::Value {
    // Serialized schemas are an attribution proxy, not an allocation bound or
    // capacity. The prompt strings report capacity without copying their text.
    serde_json::json!({
        "locked_tools_count": locked_tools.map_or(0, <[_]>::len),
        "locked_tools_json_bytes": locked_tools
            .map_or(0, |tools| crate::process_memory::estimate_json_bytes(&tools)),
        "agents_md_snapshot_capacity_bytes": agents_md.map_or(0, String::capacity),
        "prompt_skills_snapshot_count": skills.len(),
        "prompt_skills_snapshot_capacity_bytes": skills.iter()
            .map(|skill| skill.name.capacity().saturating_add(skill.description.capacity()))
            .fold(0usize, usize::saturating_add),
    })
}

mod commit;
mod delivery;
pub(super) use commit::DeliveryState;
#[derive(Debug, Clone)]
pub(super) struct InjectedSoftInterrupt {
    pub(super) content: String,
    pub(super) source: SoftInterruptSource,
    /// Caller ids of the queued messages combined into this injection, in
    /// queue order. Messages queued without an id contribute nothing.
    pub(super) client_ids: Vec<String>,
}

pub(super) enum NoToolCallOutcome {
    Break,
    ContinueWithoutEvent,
    ContinueWithSoftInterrupt {
        injected: Vec<InjectedSoftInterrupt>,
        point: &'static str,
    },
}

pub(super) enum PostToolInterruptOutcome {
    NoInterrupt,
    SoftInterrupt {
        injected: Vec<InjectedSoftInterrupt>,
        point: &'static str,
    },
}

impl Agent {
    /// Put what waits on disk into this runtime's new queue.
    pub fn restore_persisted_soft_interrupts(&self) -> usize {
        self.take_persisted_soft_interrupts(false)
    }

    /// Put what reached the disk since the restore into the queue as well.
    pub(crate) fn adopt_late_soft_interrupts(&self) -> usize {
        self.take_persisted_soft_interrupts(true)
    }

    fn take_persisted_soft_interrupts(&self, late: bool) -> usize {
        let mut queue = match self.soft_interrupt_queue.lock() {
            Ok(queue) => queue,
            Err(_) => {
                logging::warn(&format!(
                    "Failed to restore persisted soft interrupts for {} because queue lock was poisoned",
                    self.session_id()
                ));
                return 0;
            }
        };
        // A daemon killed after it saved a delivery, and before it dropped the
        // queued copy, must not run the message again.
        // Entries without a delivery id compare text, files and time instead.
        let mut delivered: Vec<_> = self
            .session
            .messages
            .iter()
            .filter(|message| message.role == crate::message::Role::User)
            .filter_map(|message| Some((message, message.timestamp?.timestamp_millis())))
            .collect();
        let restored = match crate::soft_interrupt_store::restore(
            self.session_id(),
            late,
            |queued, queued_at| {
                if let Some(id) = queued.client_id.as_deref() {
                    if self.on_claude_code() {
                        return self.has_steer_receipt(id);
                    }
                    let delivery = crate::soft_interrupt_store::delivery_id(id);
                    let named = delivery.unwrap_or(id);
                    let delivers = |m| crate::soft_interrupt_store::delivers(m, named);
                    let found = self.session.messages.iter().any(delivers);
                    if found || delivery.is_some() {
                        return found;
                    }
                }
                let found = delivered.iter().position(|(message, at)| {
                    queued_at > 0 && *at >= queued_at && delivery::is_input(message, queued)
                });
                found.map(|index| delivered.remove(index)).is_some()
            },
            |message| self.is_spent_wake(message),
        ) {
            Ok(items) => items,
            Err(err) => {
                logging::warn(&format!(
                    "Failed to restore persisted soft interrupts for {}: {}",
                    self.session_id(),
                    err
                ));
                return 0;
            }
        };
        let restored_count = restored.len();
        if restored_count == 0 {
            return 0;
        }
        queue.extend(restored);

        logging::info(&format!(
            "Restored {} persisted soft interrupt(s) for session {}",
            restored_count,
            self.session_id()
        ));
        restored_count
    }

    pub fn persist_soft_interrupt_snapshot(&self) {
        let mut pending = match self.soft_interrupt_queue.lock() {
            Ok(queue) => queue,
            Err(_) => {
                logging::warn(&format!(
                    "Failed to snapshot soft interrupts for {} because queue lock was poisoned",
                    self.session_id()
                ));
                return;
            }
        };

        if let Err(err) = crate::soft_interrupt_store::snapshot(self.session_id(), &mut pending) {
            logging::warn(&format!(
                "Failed to persist {} soft interrupt(s) for {}: {}",
                pending.len(),
                self.session_id(),
                err
            ));
        }
    }

    /// A wake whose output a turn already showed, or one this provider cannot
    /// adopt, would only be read as a prompt.
    pub(crate) fn is_spent_wake(&self, message: &SoftInterruptMessage) -> bool {
        matches!(message.source, SoftInterruptSource::BackgroundTask)
            && self.provider.is_stale_wake(&message.content)
    }

    /// Add a swarm alert to be injected into the next turn
    pub fn push_alert(&mut self, alert: String) {
        self.pending_alerts.push(alert);
    }

    /// Take all pending alerts (clears the queue)
    pub fn take_alerts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_alerts)
    }

    /// Queue a soft interrupt message to be injected at the next safe point.
    /// This method can be called even while the agent is processing (uses separate lock).
    pub fn queue_soft_interrupt(
        &self,
        content: String,
        images: Vec<(String, String)>,
        urgent: bool,
        source: SoftInterruptSource,
    ) {
        self.queue_soft_interrupt_with_id(content, images, urgent, source, None);
    }

    /// Like [`queue_soft_interrupt`](Self::queue_soft_interrupt), with an
    /// opaque caller id echoed back in `SoftInterruptInjected`.
    pub fn queue_soft_interrupt_with_id(
        &self,
        content: String,
        images: Vec<(String, String)>,
        urgent: bool,
        source: SoftInterruptSource,
        client_id: Option<String>,
    ) {
        let content_bytes = content.len();
        let content_chars = content.chars().count();
        let image_count = images.len();
        if let Ok(mut queue) = self.soft_interrupt_queue.lock() {
            let pending_before = queue.len();
            let mut message = SoftInterruptMessage {
                content,
                images,
                urgent,
                source,
                client_id,
            };
            if crate::soft_interrupt_store::only_queued_here(source) {
                crate::soft_interrupt_store::add(self.session_id(), &mut message);
            }
            queue.push(message);
            logging::info(&format!(
                "AGENT_SOFT_INTERRUPT_QUEUE_PUSH session={} source={:?} urgent={} content_bytes={} content_chars={} image_count={} pending_before={} pending_after={}",
                self.session_id(),
                source,
                urgent,
                content_bytes,
                content_chars,
                image_count,
                pending_before,
                queue.len()
            ));
            drop(queue);
            if matches!(
                source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            ) {
                crate::wait_registry::notify_user_input(self.session_id());
            }
        } else {
            logging::warn(&format!(
                "AGENT_SOFT_INTERRUPT_QUEUE_PUSH_FAILED session={} source={:?} urgent={} content_bytes={} content_chars={} image_count={} reason=queue_lock_poisoned",
                self.session_id(),
                source,
                urgent,
                content_bytes,
                content_chars,
                image_count
            ));
        }
    }

    /// Get a handle to the soft interrupt queue.
    /// The server can use this to queue interrupts without holding the agent lock.
    pub fn soft_interrupt_queue(&self) -> SoftInterruptQueue {
        Arc::clone(&self.soft_interrupt_queue)
    }

    /// Get a handle to the background tool signal.
    /// The server can use this to signal "move tool to background" without holding the agent lock.
    pub fn background_tool_signal(&self) -> InterruptSignal {
        self.background_tool_signal.clone()
    }

    pub fn graceful_shutdown_signal(&self) -> InterruptSignal {
        self.graceful_shutdown.clone()
    }

    pub fn request_graceful_shutdown(&self) {
        self.graceful_shutdown.fire();
    }

    pub(super) fn is_graceful_shutdown(&self) -> bool {
        self.graceful_shutdown.is_set()
    }

    /// Check if there are pending soft interrupts
    pub fn has_soft_interrupts(&self) -> bool {
        self.soft_interrupt_queue
            .lock()
            .map(|q| !q.is_empty())
            .unwrap_or(false)
    }

    /// Check if there's an urgent soft interrupt that should skip remaining tools
    pub fn has_urgent_interrupt(&self) -> bool {
        self.soft_interrupt_queue
            .lock()
            .map(|q| q.iter().any(|m| m.urgent))
            .unwrap_or(false)
    }

    /// Get count of queued soft interrupts
    pub fn soft_interrupt_count(&self) -> usize {
        self.soft_interrupt_queue
            .lock()
            .map(|q| q.len())
            .unwrap_or(0)
    }

    /// Get count of pending alerts
    pub fn pending_alert_count(&self) -> usize {
        self.pending_alerts.len()
    }

    /// Get pending alerts (for debug visibility)
    pub fn pending_alerts_preview(&self) -> Vec<String> {
        self.pending_alerts
            .iter()
            .take(10)
            .map(|s| {
                if s.len() > 100 {
                    format!("{}...", crate::util::truncate_str(s, 100))
                } else {
                    s.clone()
                }
            })
            .collect()
    }

    /// Get comprehensive debug info about agent internal state
    pub fn debug_info(&self) -> serde_json::Value {
        serde_json::json!({
            "provider": self.provider.name(),
            "model": self.provider.model(),
            "provider_session_id": self.provider_session_id,
            "last_upstream_provider": self.last_upstream_provider,
            "last_connection_type": self.last_connection_type,
            "active_skill": self.active_skill,
            "allowed_tools": self.allowed_tools,
            "disabled_tools": self.disabled_tools,
            "session": {
                "id": self.session.id,
                "is_canary": self.session.is_canary,
                "model": self.session.model,
                "working_dir": self.session.working_dir,
                "message_count": self.session.messages.len(),
            },
            "interrupts": {
                "soft_interrupt_count": self.soft_interrupt_count(),
                "has_urgent": self.has_urgent_interrupt(),
                "pending_alert_count": self.pending_alert_count(),
                "soft_interrupts": self.soft_interrupts_preview(),
                "pending_alerts": self.pending_alerts_preview(),
            },
            "cache_tracker": {
                "turn_count": self.cache_tracker.turn_count(),
                "had_violation": self.cache_tracker.had_violation(),
            },
            "features": {
                "memory_enabled": self.memory_enabled,
            },
            "token_usage": self.last_usage.debug_json(),
        })
    }

    pub fn debug_memory_profile(&self) -> serde_json::Value {
        let process = crate::process_memory::snapshot_with_source("agent:memory");
        let soft_interrupt_text_bytes: usize = self
            .soft_interrupt_queue
            .lock()
            .map(|queue| queue.iter().map(|msg| msg.content.len()).sum())
            .unwrap_or(0);
        let pending_alert_text_bytes: usize =
            self.pending_alerts.iter().map(|alert| alert.len()).sum();

        serde_json::json!({
            "process": process,
            "session": self.session.debug_memory_profile(),
            "interrupts": {
                "soft_interrupt_count": self.soft_interrupt_count(),
                "soft_interrupt_text_bytes": soft_interrupt_text_bytes,
                "pending_alert_count": self.pending_alert_count(),
                "pending_alert_text_bytes": pending_alert_text_bytes,
            },
            "agent": {
                "frozen_snapshots": frozen_snapshot_memory_profile(
                    self.locked_tools.as_deref(),
                    self.agents_md_snapshot.0.as_ref(),
                    &self.prompt_skills_snapshot,
                ),
                "memory_enabled": self.memory_enabled,
                "allowed_tools_count": self.allowed_tools.as_ref().map(|tools| tools.len()),
                "disabled_tools_count": self.disabled_tools.len(),
                "tool_call_ids": self.tool_call_ids.len(),
                "tool_result_ids": self.tool_result_ids.len(),
                "last_usage": self.last_usage.debug_json(),
            }
        })
    }

    /// Get soft interrupt previews (for debug visibility)
    pub fn soft_interrupts_preview(&self) -> Vec<(String, bool)> {
        self.soft_interrupt_queue
            .lock()
            .map(|q| {
                q.iter()
                    .take(10)
                    .map(|m| {
                        let preview = if m.content.len() > 100 {
                            format!("{}...", crate::util::truncate_str(&m.content, 100))
                        } else {
                            m.content.clone()
                        };
                        (preview, m.urgent)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod frozen_snapshot_memory_tests {
    use super::frozen_snapshot_memory_profile;

    #[test]
    fn frozen_snapshot_memory_counts_schema_json_without_disclosing_schema() {
        let tools = [crate::message::ToolDefinition::new(
            "private-tool",
            "private-description",
            serde_json::json!({"type": "object", "properties": {"private-key": {"type": "string"}}}),
        )];
        let profile = frozen_snapshot_memory_profile(Some(&tools), None, &[]);
        assert_eq!(profile["locked_tools_count"], 1);
        assert_eq!(
            profile["locked_tools_json_bytes"],
            serde_json::to_vec(&tools).unwrap().len()
        );
        assert!(!profile.to_string().contains("private-"));
    }

    #[test]
    fn frozen_snapshot_memory_empty_and_absent_values() {
        let absent = frozen_snapshot_memory_profile(None, None, &[]);
        assert_eq!(absent["locked_tools_count"], 0);
        assert_eq!(absent["locked_tools_json_bytes"], 0);
        assert_eq!(absent["agents_md_snapshot_capacity_bytes"], 0);
        assert_eq!(absent["prompt_skills_snapshot_count"], 0);
        assert_eq!(absent["prompt_skills_snapshot_capacity_bytes"], 0);
        let empty = frozen_snapshot_memory_profile(Some(&[]), None, &[]);
        assert_eq!(empty["locked_tools_json_bytes"], 2);
    }

    #[test]
    fn frozen_snapshot_memory_counts_capacities_without_disclosing_content() {
        let mut agents_md = String::with_capacity(512);
        agents_md.push_str("private-project-instructions");
        let mut name = String::with_capacity(128);
        name.push_str("private-skill-name");
        let mut description = String::with_capacity(256);
        description.push_str("private-skill-description");
        let expected_capacity = name.capacity() + description.capacity();
        let skills = [crate::prompt::SkillInfo { name, description }];
        let profile = frozen_snapshot_memory_profile(None, Some(&agents_md), &skills);
        assert_eq!(
            profile["agents_md_snapshot_capacity_bytes"],
            agents_md.capacity()
        );
        assert_eq!(
            profile["prompt_skills_snapshot_capacity_bytes"],
            expected_capacity
        );
        assert_eq!(profile["prompt_skills_snapshot_count"], 1);
        assert!(!profile.to_string().contains("private-"));
    }
}
