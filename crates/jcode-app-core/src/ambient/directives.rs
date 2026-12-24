// Purpose: Persist incoming directives and track consumption of the selected pending entries.
// Invariants: Serialize journal changes under the path lock and preserve entries received after the pending snapshot.
// Outbound module/file tree:
// crates/jcode-app-core/src/ambient/directives.rs
// ├── crates/jcode-app-core/src/ambient/paths.rs
// ├── crates/jcode-app-core/src/ambient/persistence.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: rand [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/ambient/directives.rs
// ├── crates/jcode-app-core/src/ambient.rs
// └── crates/jcode-app-core/src/ambient/prompt.rs
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::paths::ambient_dir;
use crate::storage;

// ---------------------------------------------------------------------------
// User Directives (from email replies)
// ---------------------------------------------------------------------------

/// A user directive received via email reply to an ambient cycle notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserDirective {
    pub id: String,
    pub text: String,
    pub received_at: DateTime<Utc>,
    pub in_reply_to_cycle: String,
    pub consumed: bool,
}

fn directives_path() -> Result<PathBuf> {
    Ok(ambient_dir()?.join("directives.json"))
}

fn read_directives(path: &std::path::Path) -> Result<Vec<UserDirective>> {
    if path.try_exists()? {
        storage::read_json(path)
    } else {
        Ok(Vec::new())
    }
}

pub fn load_directives() -> Vec<UserDirective> {
    directives_path()
        .and_then(|path| read_directives(&path))
        .unwrap_or_default()
}

/// Store a new directive from an email reply.
pub fn add_directive(text: String, in_reply_to: String) -> Result<()> {
    let path = directives_path()?;
    let _lock = super::persistence::journal_lock(&path)?;
    let mut directives = read_directives(&path)?;
    directives.push(UserDirective {
        id: format!("dir_{:08x}", rand::random::<u32>()),
        text,
        received_at: Utc::now(),
        in_reply_to_cycle: in_reply_to,
        consumed: false,
    });
    storage::write_json(&path, &directives)
}

/// Reload under the writer lock so replies arriving during preparation stay pending.
pub(super) fn consume_directives(pending: &[UserDirective]) -> Result<()> {
    if pending.is_empty() {
        return Ok(());
    }
    let path = directives_path()?;
    let _lock = super::persistence::journal_lock(&path)?;
    let mut all = read_directives(&path)?;
    for directive in &mut all {
        if !directive.consumed && pending.contains(directive) {
            directive.consumed = true;
        }
    }
    storage::write_json(&path, &all)
}

pub(super) fn pending_directives() -> Vec<UserDirective> {
    let (read, pending): (Vec<_>, Vec<_>) = load_directives()
        .into_iter()
        .filter(|directive| !directive.consumed)
        .partition(was_read_by_its_cycle);
    if let Err(error) = consume_directives(&read) {
        crate::logging::warn(&format!("Cannot retire read directives: {error:#}"));
    }
    pending
}

/// A message sent into a running cycle names that cycle's session. Once the
/// saved transcript holds it, it must not run again, also after a kill.
fn was_read_by_its_cycle(directive: &UserDirective) -> bool {
    let id = &directive.in_reply_to_cycle;
    id.starts_with("session_")
        && crate::session::Session::load(id).is_ok_and(|session| {
            session
                .messages
                .iter()
                .filter(|message| message.role == crate::message::Role::User)
                .flat_map(|message| &message.content)
                .any(|block| {
                    matches!(block, crate::message::ContentBlock::Text { text, .. }
                        if text.contains(&directive.text))
                })
        })
}

/// Take all unconsumed directives, marking them as consumed.
pub fn take_pending_directives() -> Vec<UserDirective> {
    let pending = pending_directives();
    if let Err(error) = consume_directives(&pending) {
        crate::logging::warn(&format!("Cannot consume ambient directives: {error:#}"));
        return Vec::new();
    }
    pending
}

/// Check if there are any unconsumed directives.
pub fn has_pending_directives() -> bool {
    !pending_directives().is_empty()
}
