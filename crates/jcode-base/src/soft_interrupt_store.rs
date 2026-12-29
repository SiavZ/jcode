// Purpose: Persist queued soft interrupts with their sources, images, urgency and client IDs across reloads.
// Invariants: Treat absence as empty, propagate other read failures, retain backup recovery for malformed JSON and give each entry the daemon holds a delivery id and keep it until its delivery is in the transcript.
// Outbound module/file tree:
// crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/soft_interrupt_store/steer.rs
// ├── crates/jcode-base/src/soft_interrupt_store_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-app-core/src/agent/interrupts.rs
// ├── crates/jcode-app-core/src/agent_tests/memory_history.rs
// ├── crates/jcode-app-core/src/agent_tests/soft_interrupt_images.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_tests/interrupt_failures.rs
// ├── crates/jcode-app-core/src/server/queue_tests.rs
// ├── crates/jcode-app-core/src/server/runtime_upgrade_tests.rs
// ├── crates/jcode-app-core/src/server/state/control.rs
// ├── crates/jcode-app-core/src/server/state/interrupts.rs
// ├── crates/jcode-app-core/src/server/swarm_owner_tests.rs
// ├── crates/jcode-app-core/src/server/t3_delivery_tests.rs
// ├── crates/jcode-base/src/lib.rs
// └── crates/jcode-base/src/soft_interrupt_store_tests.rs
use crate::background::process_instance_token;
pub mod steer;
use anyhow::Result;
use jcode_agent_runtime::{SoftInterruptMessage, SoftInterruptSource};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedSoftInterrupt {
    content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    images: Vec<(String, String)>,
    urgent: bool,
    source: PersistedSoftInterruptSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client_id: Option<String>,
    /// Milliseconds since the epoch; 0 in files of older versions.
    #[serde(default)]
    queued_at: i64,
    /// The process whose live queue also holds this entry. An entry without
    /// one, or of a dead process, waits for a restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<String>,
    /// The daemon alone holds it: no client keeps it to send it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    held: bool,
    /// The transcript entry that delivers this message together with another
    /// one: an older gateway joins messages into one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    joined: Option<String>,
    /// An exact live CLI write, retained until delivery or confirmed withdrawal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt: Option<String>,
}

/// What a restore puts before the delivery id of a person's prompt that only
/// the daemon held (phone, relay). No client will send it, so the daemon runs it.
const RESTORED_PROMPT: &str = "restored-prompt";

pub fn new_delivery_id() -> String {
    crate::id::new_id("delivery")
}

/// Names the delivery of a task's completion in the queue and the transcript,
/// so that a second hand-over of it, by this daemon or the next, is dropped.
pub fn completion_delivery(task_id: &str) -> String {
    format!("{COMPLETION}{task_id}")
}

const COMPLETION: &str = "delivery_done_";

/// Whether a transcript entry delivered this message. An older gateway joins
/// messages into one entry, which has the id of only one of them, so a task's
/// completion is also known by its text.
pub fn delivers(entry: &crate::session::StoredMessage, delivery: &str) -> bool {
    entry.id == delivery
        || delivery.strip_prefix(COMPLETION).is_some_and(|task| {
            let notice = format!("**Background task** `{task}` · ");
            let told = |text: &str| text.split("\n\n").any(|part| part.starts_with(&notice));
            entry.role == jcode_message_types::Role::User
                && entry.content.iter().any(|block| {
                    matches!(block, jcode_message_types::ContentBlock::Text { text, .. } if told(text))
                })
        })
}

/// The id a message only the daemon holds keeps from the queue to its entry in
/// the transcript. `None` for the id of a client.
pub fn delivery_id(client_id: &str) -> Option<&str> {
    let id = client_id
        .strip_prefix(RESTORED_PROMPT)
        .and_then(|marked| marked.strip_prefix(':'))
        .unwrap_or(client_id);
    id.starts_with("delivery_").then_some(id)
}

/// A person's prompt that no client will send again and no task waits for: a
/// drain of the queue runs it.
pub fn mark_prompt(message: &mut SoftInterruptMessage) {
    if let Some(id) = &mut message.client_id
        && message.source == SoftInterruptSource::User
        && !is_restored_id(id)
    {
        *id = format!("{RESTORED_PROMPT}:{id}");
    }
}

/// A person's prompt that a dead process, an unloaded session or a failed save
/// left behind.
pub fn is_restored_prompt(message: &SoftInterruptMessage) -> bool {
    message.client_id.as_deref().is_some_and(is_restored_id)
}

pub fn is_restored_id(id: &str) -> bool {
    id.starts_with(RESTORED_PROMPT)
}

impl PersistedSoftInterrupt {
    fn held(message: &SoftInterruptMessage) -> Self {
        Self {
            held: true,
            ..message.clone().into()
        }
    }

    /// Whether `id` names this entry, with or without the mark of a restore, or
    /// the transcript entry it was joined into.
    fn is(&self, id: &str) -> bool {
        let bare = |id| delivery_id(id).unwrap_or(id);
        let mut names = self.client_id.iter().chain(&self.joined);
        names.any(|name| bare(name.as_str()) == bare(id))
    }

    fn is_ours(&self) -> bool {
        self.owner.as_deref() == Some(process_instance_token())
    }

    fn keeps(&self, message: &SoftInterruptMessage) -> bool {
        message.client_id.as_deref().is_some_and(|id| self.is(id))
    }

    fn owned(mut self) -> Self {
        self.owner = Some(process_instance_token().to_string());
        self
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PersistedSoftInterruptSource {
    JarvisUser,
    User,
    System,
    BackgroundTask,
    PeerMessage,
    FileActivity,
}

impl From<SoftInterruptSource> for PersistedSoftInterruptSource {
    fn from(value: SoftInterruptSource) -> Self {
        match value {
            SoftInterruptSource::User => Self::User,
            SoftInterruptSource::JarvisUser => Self::JarvisUser,
            SoftInterruptSource::System => Self::System,
            SoftInterruptSource::BackgroundTask => Self::BackgroundTask,
            SoftInterruptSource::PeerMessage => Self::PeerMessage,
            SoftInterruptSource::FileActivity => Self::FileActivity,
        }
    }
}

impl From<PersistedSoftInterruptSource> for SoftInterruptSource {
    fn from(value: PersistedSoftInterruptSource) -> Self {
        match value {
            PersistedSoftInterruptSource::User => Self::User,
            PersistedSoftInterruptSource::JarvisUser => Self::JarvisUser,
            PersistedSoftInterruptSource::System => Self::System,
            PersistedSoftInterruptSource::BackgroundTask => Self::BackgroundTask,
            PersistedSoftInterruptSource::PeerMessage => Self::PeerMessage,
            PersistedSoftInterruptSource::FileActivity => Self::FileActivity,
        }
    }
}

impl From<SoftInterruptMessage> for PersistedSoftInterrupt {
    fn from(value: SoftInterruptMessage) -> Self {
        Self {
            content: value.content,
            images: value.images,
            urgent: value.urgent,
            source: value.source.into(),
            client_id: value.client_id,
            queued_at: chrono::Utc::now().timestamp_millis(),
            owner: None,
            held: false,
            joined: None,
            attempt: None,
        }
    }
}

impl From<PersistedSoftInterrupt> for SoftInterruptMessage {
    fn from(value: PersistedSoftInterrupt) -> Self {
        Self {
            content: value.content,
            images: value.images,
            urgent: value.urgent,
            source: value.source.into(),
            client_id: value.client_id,
        }
    }
}

fn dir_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("pending-soft-interrupts"))
}

fn path_for_session(session_id: &str) -> Result<PathBuf> {
    Ok(dir_path()?.join(format!("{}.json", session_id)))
}

pub fn load(session_id: &str) -> Result<Vec<SoftInterruptMessage>> {
    Ok(read(session_id)?
        .into_iter()
        .map(SoftInterruptMessage::from)
        .collect())
}

fn read(session_id: &str) -> Result<Vec<PersistedSoftInterrupt>> {
    let path = path_for_session(session_id)?;
    let data = match std::fs::read_to_string(&path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    match serde_json::from_str(&data) {
        Ok(persisted) => Ok(persisted),
        // Keep the existing backup recovery and its diagnostics for corrupt JSON.
        Err(_) => crate::storage::read_json(&path),
    }
}

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// One read, change and write at a time; the file is written when `change` says so.
fn update(
    session_id: &str,
    change: impl FnOnce(&mut Vec<PersistedSoftInterrupt>) -> bool,
) -> Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut entries = read(session_id)?;
    if !change(&mut entries) {
        return Ok(());
    }
    write(session_id, &entries)
}

fn write(session_id: &str, entries: &[PersistedSoftInterrupt]) -> Result<()> {
    let path = path_for_session(session_id)?;
    if entries.is_empty() {
        return match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Synced, so a queued message also survives a power loss. That can take
    // hundreds of milliseconds on a busy disk.
    crate::util::run_blocking_io(|| crate::storage::write_json(&path, entries))
}

/// Keep a message no live queue holds, for the next restore of its session. A
/// second copy of one delivery adds nothing.
pub fn append(session_id: &str, mut interrupt: SoftInterruptMessage) -> Result<()> {
    interrupt.client_id.get_or_insert_with(new_delivery_id);
    update(session_id, |entries| {
        let new = !entries.iter().any(|entry| entry.keeps(&interrupt));
        if new {
            entries.push(PersistedSoftInterrupt::held(&interrupt));
        }
        new
    })
}

/// Keep a copy of a message this process also puts in the live queue. Call it
/// under the queue's lock. A failed write does not stop the live delivery. A
/// message that goes back to the queue has its copy already.
pub fn add(session_id: &str, interrupt: &mut SoftInterruptMessage) {
    interrupt.client_id.get_or_insert_with(new_delivery_id);
    let added = update(session_id, |entries| {
        let new = !entries.iter().any(|entry| entry.keeps(interrupt));
        if new {
            entries.push(PersistedSoftInterrupt::held(interrupt).owned());
        }
        new
    });
    warn_unsaved(session_id, added);
}

fn warn_unsaved(session_id: &str, added: Result<()>) {
    if let Err(error) = added {
        crate::logging::warn(&format!(
            "Queued message for {session_id} would not survive a restart: {error:#}"
        ));
    }
}

/// Whether the daemon alone holds a message of this source. A client keeps its
/// own steer and sends it again; a file notice is only a hint.
pub fn only_queued_here(source: SoftInterruptSource) -> bool {
    matches!(
        source,
        SoftInterruptSource::System
            | SoftInterruptSource::BackgroundTask
            | SoftInterruptSource::PeerMessage
    )
}

/// Keep the whole live queue, for a process or session that ends. What only
/// the file holds stays, also what left the queue and was not saved yet.
pub fn snapshot(session_id: &str, pending: &mut [SoftInterruptMessage]) -> Result<()> {
    update(session_id, |entries| {
        let queued: Vec<_> = pending
            .iter_mut()
            .map(|message| {
                message.client_id.get_or_insert_with(new_delivery_id);
                let known = entries
                    .iter()
                    .position(|entry| entry.is_ours() && entry.keeps(message));
                match known {
                    Some(index) => entries.remove(index),
                    None => PersistedSoftInterrupt::from(message.clone()).owned(),
                }
            })
            .collect();
        let changed = !queued.is_empty();
        entries.splice(0..0, queued);
        changed
    })
}

/// Hand the entries to the caller's live queue and keep them here until
/// [`remove_by_client_ids`]. `late`: that queue is already in use, so leave
/// what this process holds. `delivered` tells whether the transcript already
/// holds a message, queued at the given time: it is dropped, so it does not run
/// twice. An `unread` one cannot run any more and waits for [`unread_wakes`].
pub fn restore(
    session_id: &str,
    late: bool,
    mut delivered: impl FnMut(&SoftInterruptMessage, i64) -> bool,
    unread: impl Fn(&SoftInterruptMessage) -> bool,
) -> Result<Vec<SoftInterruptMessage>> {
    let mut restored = Vec::new();
    update(session_id, |entries| {
        let found = entries.iter().any(|entry| !late || !entry.is_ours());
        for mut entry in std::mem::take(entries) {
            if late && entry.is_ours() {
                entries.push(entry);
                continue;
            }
            let mut queued = SoftInterruptMessage::from(entry.clone());
            if entry.joined.is_some() {
                queued.client_id.clone_from(&entry.joined);
            }
            if delivered(&queued, entry.queued_at) {
                continue;
            }
            if entry.attempt.is_some() {
                entries.push(entry);
                continue;
            }
            entry.joined = None;
            let id = match entry.client_id.take() {
                // The mark of an older version has no id.
                Some(id) if id != RESTORED_PROMPT => id,
                _ => new_delivery_id(),
            };
            let prompt = entry.held
                && !entry.urgent
                && matches!(entry.source, PersistedSoftInterruptSource::User)
                && id.starts_with("delivery_");
            entry.client_id = Some(match prompt {
                true => format!("{RESTORED_PROMPT}:{id}"),
                false => id,
            });
            let message = SoftInterruptMessage::from(entry.clone());
            if unread(&message) {
                entry.owner = None;
                entries.push(entry);
            } else {
                entries.push(entry.owned());
                restored.push(message);
            }
        }
        found
    })?;
    Ok(restored)
}

/// How many provider wakes wait here because no process can run them any more.
/// `forget` drops them, once a person was told.
pub fn unread_wakes(session_id: &str, forget: bool) -> Result<usize> {
    let mut count = 0;
    update(session_id, |entries| {
        entries.retain(|entry| {
            let unread = !entry.is_ours() && jcode_message_types::is_provider_wake(&entry.content);
            count += usize::from(unread);
            !unread
        });
        forget && count > 0
    })?;
    Ok(count)
}

/// Whether `queued` holds the completion message of background task `task_id`.
/// A stall notice or an elapsed review of that task is not one.
pub fn holds_completion(queued: &[SoftInterruptMessage], task_id: &str) -> bool {
    queued.iter().any(|message| {
        message.source == SoftInterruptSource::BackgroundTask
            && crate::message::parse_background_task_notification_markdown(&message.content)
                .is_some_and(|completed| completed.task_id == task_id)
    })
}

pub fn clear(session_id: &str) -> Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    write(session_id, &[])?;
    #[cfg(unix)]
    if dir_path()?.try_exists()? {
        std::fs::File::open(dir_path()?)?.sync_all()?;
    }
    Ok(())
}

/// Drop persisted interrupts whose caller id is in `client_ids`, returning the
/// ids that were removed.
pub fn remove_by_client_ids(session_id: &str, client_ids: &[String]) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    update(session_id, |entries| {
        entries.retain(|entry| {
            let gone = client_ids.iter().any(|id| entry.is(id));
            if gone {
                removed.extend(entry.client_id.clone());
            }
            !gone
        });
        !removed.is_empty()
    })?;
    Ok(removed)
}

/// Whether a copy of one of these messages is still here.
pub fn holds_any(session_id: &str, client_ids: &[String]) -> Result<bool> {
    let entries = read(session_id)?;
    Ok(entries
        .iter()
        .any(|entry| client_ids.iter().any(|id| entry.is(id))))
}

/// The transcript entry `delivery` is about to deliver all of these messages.
/// Say so first: a restore must not run one of them that is not named there.
pub fn join(session_id: &str, client_ids: &[String], delivery: &str) -> Result<()> {
    update(session_id, |entries| {
        let mut joined = false;
        for entry in entries.iter_mut().filter(|entry| !entry.is(delivery)) {
            if client_ids.iter().any(|id| entry.is(id)) {
                entry.joined = Some(delivery.to_string());
                joined = true;
            }
        }
        joined
    })
}

#[cfg(test)]
#[path = "soft_interrupt_store_tests.rs"]
mod soft_interrupt_store_tests;
