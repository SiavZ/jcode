// Purpose: Persist queued soft interrupts with their sources, images, urgency and client IDs across reloads.
// Invariants: Treat absence as empty, propagate other read failures, retain backup recovery for malformed JSON and keep an entry until its delivery is in the transcript.
// Outbound module/file tree:
// crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/logging.rs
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
}

/// The caller id a restore gives to a person's prompt that only the daemon
/// held (phone, relay). No client will send it, so the daemon must run it.
pub const RESTORED_PROMPT: &str = "restored-prompt";

impl PersistedSoftInterrupt {
    fn held(message: &SoftInterruptMessage) -> Self {
        Self {
            held: true,
            ..message.clone().into()
        }
    }

    fn is_ours(&self) -> bool {
        self.owner.as_deref() == Some(process_instance_token())
    }

    fn is(&self, message: &SoftInterruptMessage) -> bool {
        self.content == message.content
            && self.images == message.images
            && self.client_id == message.client_id
            && SoftInterruptSource::from(self.source) == message.source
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

/// Keep a message no live queue holds, for the next restore of its session.
pub fn append(session_id: &str, interrupt: SoftInterruptMessage) -> Result<()> {
    update(session_id, |entries| {
        entries.push(PersistedSoftInterrupt::held(&interrupt));
        true
    })
}

/// Keep a copy of a message this process also puts in the live queue. Call it
/// under the queue's lock. A failed write does not stop the live delivery.
pub fn add(session_id: &str, interrupt: &SoftInterruptMessage) {
    let added = update(session_id, |entries| {
        entries.push(PersistedSoftInterrupt::held(interrupt).owned());
        true
    });
    warn_unsaved(session_id, added);
}

/// `message` is back in the live queue, whose content is `pending`: write its
/// copy again if the turn that ran in between dropped it.
pub fn keep(session_id: &str, message: &SoftInterruptMessage, pending: &[SoftInterruptMessage]) {
    let kept = update(session_id, |entries| {
        let copies = entries
            .iter()
            .filter(|entry| entry.is_ours() && entry.is(message));
        let copy = PersistedSoftInterrupt::held(message).owned();
        let missing = copies.count() < pending.iter().filter(|queued| copy.is(queued)).count();
        if missing {
            entries.push(copy);
        }
        missing
    });
    warn_unsaved(session_id, kept);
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

/// Drop this process's copies that left the live queue. Call it under the
/// queue's lock, once what left the queue is in the saved transcript.
pub fn settle(session_id: &str, pending: &[SoftInterruptMessage]) -> Result<()> {
    update(session_id, |entries| {
        let before = entries.len();
        let mut pending: Vec<_> = pending.iter().collect();
        entries.retain(|entry| {
            !entry.is_ours()
                || pending
                    .iter()
                    .position(|message| entry.is(message))
                    .map(|index| pending.swap_remove(index))
                    .is_some()
        });
        entries.len() != before
    })
}

/// Keep the whole live queue, for a process or session that ends. What only
/// the file holds stays.
pub fn snapshot(session_id: &str, pending: &[SoftInterruptMessage]) -> Result<()> {
    update(session_id, |entries| {
        let (mut ours, waiting): (Vec<_>, Vec<_>) =
            entries.drain(..).partition(PersistedSoftInterrupt::is_ours);
        let changed = !ours.is_empty() || !pending.is_empty();
        for message in pending {
            let known = ours.iter().position(|entry| entry.is(message));
            entries.push(match known {
                Some(index) => ours.remove(index),
                None => PersistedSoftInterrupt::from(message.clone()).owned(),
            });
        }
        entries.extend(waiting);
        changed
    })
}

/// Hand every entry to the caller's live queue and keep it here until
/// [`settle`]. `delivered` names an entry the transcript already holds, queued
/// at the given time: it is dropped, so it does not run twice. An `unread`
/// one cannot run any more and waits for [`unread_wakes`].
pub fn restore(
    session_id: &str,
    mut delivered: impl FnMut(&str, i64) -> bool,
    unread: impl Fn(&SoftInterruptMessage) -> bool,
) -> Result<Vec<SoftInterruptMessage>> {
    let mut restored = Vec::new();
    update(session_id, |entries| {
        let found = !entries.is_empty();
        for mut entry in std::mem::take(entries) {
            if delivered(&entry.content, entry.queued_at) {
                continue;
            }
            if entry.held
                && !entry.urgent
                && entry.client_id.is_none()
                && matches!(entry.source, PersistedSoftInterruptSource::User)
            {
                entry.client_id = Some(RESTORED_PROMPT.to_string());
            }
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
pub fn holds_completion(queued: &[SoftInterruptMessage], task_id: &str) -> bool {
    queued.iter().any(|message| {
        message.source == SoftInterruptSource::BackgroundTask && message.content.contains(task_id)
    })
}

pub fn clear(session_id: &str) -> Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|error| error.into_inner());
    write(session_id, &[])
}

/// Drop persisted interrupts whose caller id is in `client_ids`, returning the
/// ids that were removed.
pub fn remove_by_client_ids(session_id: &str, client_ids: &[String]) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    update(session_id, |entries| {
        entries.retain(|entry| match &entry.client_id {
            Some(id) if client_ids.contains(id) => {
                removed.push(id.clone());
                false
            }
            _ => true,
        });
        !removed.is_empty()
    })?;
    Ok(removed)
}

#[cfg(test)]
#[path = "soft_interrupt_store_tests.rs"]
mod soft_interrupt_store_tests;
