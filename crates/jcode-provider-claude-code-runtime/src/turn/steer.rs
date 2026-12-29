// Purpose: Hand user messages queued during a turn to the running CLI and withdraw the ones it has not started.
// Invariants: An identified steer cannot run again without positive non-delivery evidence.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/turn/steer.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/turn/steer.rs
// └── crates/jcode-provider-claude-code-runtime/src/turn.rs
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptQueue, SoftInterruptSource};
use jcode_message_types::{ContentBlock, Message, Role, StreamEvent};
use serde_json::{Value, json};
use std::time::Duration;

use crate::process::{ChildHandle, INTERRUPT_GRACE};
use crate::prompt;

/// How often a running turn looks at jcode's queue.
/// shortcut: the queue has no change signal this crate can await, add one if
/// four wakeups a second per running turn ever show up in a profile.
pub(super) const POLL: Duration = Duration::from_millis(250);

/// How long a finished turn waits for the CLI to start a steer it still holds
/// (the real CLI does within milliseconds).
pub(super) const START_WAIT: Duration = Duration::from_secs(5);

#[derive(PartialEq)]
enum State {
    /// Handed over; the CLI has not started it.
    Handed,
    /// The user withdrew it, but the CLI could not drop it any more.
    TooLate,
    /// The CLI started it. The agent takes it off jcode's queue as it records it.
    Started,
    /// The CLI dropped it unread. It stays in jcode's queue for the turn's end.
    Dropped,
}

struct Steer {
    uuid: String,
    message: SoftInterruptMessage,
    state: State,
    queued: bool,
    uncertain: bool,
}

/// The steers of one turn.
pub(super) struct Steers {
    queue: Option<SoftInterruptQueue>,
    handed: Vec<Steer>,
    session: Option<String>,
    /// Whether any was written to the CLI, whatever became of it.
    pub(super) sent: bool,
}

fn same(a: &SoftInterruptMessage, b: &SoftInterruptMessage) -> bool {
    a.client_id == b.client_id
        && a.source == b.source
        && a.content == b.content
        && a.images == b.images
}

fn user_line(message: &SoftInterruptMessage, uuid: &str) -> Value {
    let mut content: Vec<ContentBlock> = message
        .images
        .iter()
        .map(|(media_type, data)| ContentBlock::attachment(media_type.clone(), data.clone()))
        .collect();
    content.push(ContentBlock::Text {
        text: message.content.clone(),
        cache_control: None,
    });
    let message = Message {
        role: Role::User,
        content: content.into(),
        timestamp: None,
        tool_duration_ms: None,
    };
    prompt::user_line(&prompt::turn_input(&[message]), None, uuid)
}

/// Ask the CLI to drop a queued message. False when it may still run.
async fn drop_queued(child: &ChildHandle, uuid: &str) -> bool {
    let request = json!({"subtype": "cancel_async_message", "message_uuid": uuid});
    match child.control(request, INTERRUPT_GRACE).await {
        Ok(response) => response["cancelled"] == true,
        Err(error) => {
            jcode_base::logging::warn(&format!("Claude Code: steer not withdrawn: {error:#}"));
            false
        }
    }
}

impl Steers {
    pub(super) fn new(queue: Option<SoftInterruptQueue>, session: Option<String>) -> Self {
        Self {
            queue,
            session,
            handed: Vec::new(),
            sent: false,
        }
    }

    /// Whether the CLI holds a steer it has not started.
    pub(super) fn pending(&self) -> bool {
        self.handed
            .iter()
            .any(|steer| matches!(steer.state, State::Handed | State::TooLate))
    }

    /// Hand new user messages in jcode's queue to the CLI, and withdraw from
    /// the CLI the ones that left the queue. Notices stay for the turn's end:
    /// a wake must never reach Claude Code as a prompt.
    pub(super) async fn sync(&mut self, child: &ChildHandle) {
        let Some(queue) = &self.queue else { return };
        let mut queued = vec![false; self.handed.len()];
        let mut new = Vec::new();
        for message in queue.lock().unwrap_or_else(|p| p.into_inner()).iter() {
            if !matches!(
                message.source,
                SoftInterruptSource::User | SoftInterruptSource::JarvisUser
            ) {
                continue;
            }
            let known = (0..queued.len()).find(|&i| {
                !queued[i]
                    && self.handed[i].state != State::TooLate
                    && same(&self.handed[i].message, message)
            });
            match known {
                Some(i) => queued[i] = true,
                None => new.push(message.clone()),
            }
        }
        for (steer, queued) in self.handed.iter_mut().zip(queued) {
            if queued {
                continue;
            }
            match steer.state {
                State::Handed if !drop_queued(child, &steer.uuid).await => {
                    steer.state = State::TooLate;
                }
                State::TooLate => {}
                // Gone from both queues: an equal message is a new one.
                _ => steer.uuid.clear(),
            }
        }
        self.handed.retain(|steer| !steer.uuid.is_empty());
        for message in new {
            let uuid = uuid::Uuid::new_v4().to_string();
            if let Some(session) = self.session.as_deref() {
                let live = queue.lock().unwrap_or_else(|p| p.into_inner());
                if !live.iter().any(|entry| same(entry, &message)) {
                    continue;
                }
                match jcode_base::soft_interrupt_store::steer::reserve(session, &message, &uuid) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        jcode_base::logging::warn(&format!(
                            "Claude Code: deferring steer: {error:#}"
                        ));
                        continue;
                    }
                }
            }
            self.sent = true;
            if let Err(error) = child.send(&user_line(&message, &uuid)).await {
                jcode_base::logging::warn(&format!("Claude Code: steer not sent: {error:#}"));
                return;
            }
            jcode_base::logging::info(&format!(
                "Claude Code: steer {uuid} handed to the running turn ({} bytes)",
                message.content.len()
            ));
            self.handed.push(Steer {
                uuid,
                message,
                state: State::Handed,
                queued: false,
                uncertain: false,
            });
        }
    }

    /// Follow a `command_lifecycle` line. Returns the injection to report when
    /// the CLI starts a steer.
    pub(super) fn observe(&mut self, line: &Value) -> Option<StreamEvent> {
        // Claude can consume queued input at a tool boundary. After it
        // crosses one, silence at exit is no longer a queue receipt.
        if line["type"] == "user"
            && line["message"]["content"]
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_result"))
        {
            for steer in &mut self.handed {
                steer.uncertain |= steer.queued;
            }
        }
        let uuid = line["command_uuid"].as_str()?;
        let steer = self.handed.iter_mut().find(|steer| {
            steer.uuid == uuid && matches!(steer.state, State::Handed | State::TooLate)
        })?;
        match line["state"].as_str().unwrap_or("") {
            "queued" => {
                steer.queued = true;
                None
            }
            "started" => {
                steer.state = State::Started;
                Some(StreamEvent::SoftInterruptRelayed {
                    content: steer.message.content.clone(),
                    display_role: Some(
                        match steer.message.source {
                            SoftInterruptSource::JarvisUser => "jarvis_user",
                            _ => "user",
                        }
                        .into(),
                    ),
                    client_ids: steer.message.client_id.iter().cloned().collect(),
                })
            }
            "cancelled" | "dropped" | "rejected" => {
                steer.state = State::Dropped;
                None
            }
            _ => {
                steer.uncertain = true;
                None
            }
        }
    }

    pub(super) fn settle(&self, drained: bool) {
        let Some(session) = self.session.as_deref() else {
            return;
        };
        for steer in &self.handed {
            if (steer.state == State::Dropped
                || !steer.uncertain && drained && steer.queued && steer.state == State::Handed)
                && let Err(error) =
                    jcode_base::soft_interrupt_store::steer::release(session, &steer.uuid)
            {
                jcode_base::logging::warn(&format!(
                    "Claude Code: could not release steer: {error:#}"
                ));
            }
        }
    }

    /// The turn is over for jcode: take back every steer the CLI has not
    /// started. False when one may still run, so the child must not live on.
    pub(super) async fn withdraw_all(&mut self, child: &ChildHandle) -> bool {
        for steer in &mut self.handed {
            // The child is restarted after one failure: do not wait for the rest.
            if matches!(steer.state, State::Handed | State::TooLate) {
                if !drop_queued(child, &steer.uuid).await {
                    return false;
                }
                steer.state = State::Dropped;
            }
        }
        true
    }
}
