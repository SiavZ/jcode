// Purpose: Preserve only verified transcript admissions across Claude Code launch failures.
// Invariants: A pending group needs every original row, in order, on its original branch. Only a matching live attempt may rearm a claim.
use super::{Session, SessionSaveError};
use crate::storage;
use anyhow::{Result, ensure};
use jcode_provider_core::InputAdmission;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct Group {
    owner: String,
    start: usize,
    ids: Vec<String>,
    branch: String,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    positions: Vec<usize>,
    digest: u64,
    version: u8,
    session: String,
    revision: String,
    groups: Vec<Group>,
    notice: bool,
    claimed: bool,
}

impl Pending {
    fn checksum(&self) -> Result<u64> {
        let bytes = serde_json::to_vec(&(
            self.version,
            &self.session,
            &self.revision,
            &self.groups,
            &self.positions,
            self.notice,
            self.claimed,
        ))?;
        Ok(u64::from_le_bytes(Sha256::digest(bytes)[..8].try_into()?))
    }

    fn read(id: &str) -> Result<Option<Self>> {
        let bytes = match std::fs::read(Session::claude_unread_path(id)?) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if let Ok(p) = serde_json::from_slice::<Pending>(&bytes)
            && p.version == 2
            && p.session == id
            && p.checksum()? == p.digest
        {
            return Ok(Some(p));
        }
        // Unversioned files (even singleton), foreign files and malformed
        // evidence establish no obligation. Carry a single visible notice.
        Ok(Some(Self::empty(id, true)))
    }

    fn empty(id: &str, notice: bool) -> Self {
        Self {
            session: id.into(),
            positions: Vec::new(),
            groups: Vec::new(),
            revision: String::new(),
            version: 2,
            digest: 0,
            claimed: false,
            notice,
        }
    }

    fn store(&mut self) -> Result<()> {
        self.revision = uuid::Uuid::new_v4().to_string();
        self.positions = self
            .groups
            .iter()
            .flat_map(|g| g.start..g.start + g.ids.len())
            .collect();
        self.digest = self.checksum()?;
        let path = Session::claude_unread_path(&self.session)?;
        if self.groups.is_empty() && !self.notice {
            if path.try_exists()? {
                std::fs::remove_file(&path)?;
                #[cfg(unix)]
                if let Some(dir) = path.parent() {
                    std::fs::File::open(dir)?.sync_all()?;
                }
            }
        } else {
            storage::write_json_secret(&path, self)?;
            ensure!(path.is_file(), "Claude input receipt missing after write");
            // A previous revision must never become a second source of
            // executable input, including through generic JSON recovery.
            let previous = path.with_extension("bak");
            if previous.try_exists()? {
                std::fs::remove_file(previous)?;
            }
            storage::sync_written(&[&path])?;
            #[cfg(unix)]
            std::fs::File::open(storage::jcode_dir()?)?.sync_all()?;
        }
        Ok(())
    }

    fn verified(session: &Session) -> Result<Self> {
        let Some(mut pending) = Self::read(&session.id)? else {
            return Ok(Self::empty(&session.id, false));
        };
        if pending.claimed {
            return Ok(Self::empty(&session.id, true));
        }
        let mut end = 0;
        for group in std::mem::take(&mut pending.groups) {
            let limit = group
                .start
                .checked_add(group.ids.len())
                .ok_or_else(|| anyhow::anyhow!("invalid input positions"))?;
            if !group.ids.is_empty()
                && group.start >= end
                && limit <= session.messages.len()
                && session.messages[group.start..limit]
                    .iter()
                    .map(|m| &m.id)
                    .eq(group.ids.iter())
                && branch(session, group.start, limit)? == group.branch
            {
                end = limit;
                pending.groups.push(group);
            } else {
                pending.notice = true;
            }
        }
        Ok(pending)
    }
}

fn branch(session: &Session, start: usize, end: usize) -> Result<String> {
    let mut hash = Sha256::new();
    let stamps = crate::config::config().features.message_timestamps;
    hash.update(serde_json::to_vec(&(
        &session.id,
        stamps,
        &session.retained_through,
    ))?);
    for row in &session.messages[..start] {
        hash.update((row.id.len() as u64).to_le_bytes());
        hash.update(row.id.as_bytes());
    }
    for row in &session.messages[start..end] {
        hash.update(serde_json::to_vec(&(&row.id, row.to_message()))?);
    }
    Ok(format!("{:x}", hash.finalize()))
}

impl Session {
    /// An external session may report Written without committing anything
    /// here. Never release a local queue receipt on that outcome.
    pub fn save_claude_delivery(&mut self) -> Result<bool> {
        (|| {
            ensure!(
                !self.externally_stored,
                "No local transcript for Claude input"
            );
            if !matches!(self.save_delivery()?, super::SaveOutcome::Written { .. }) {
                return Ok(false);
            }
            ensure!(
                super::session_path(&self.id)?.is_file(),
                "Missing session snapshot"
            );
            self.sync_saved()?;
            Ok(true)
        })()
        .map_err(SessionSaveError::wrap)
    }

    /// Closing a shared attachment cannot withdraw another client's work.
    pub fn retire_claude_owner(id: &str, owner: &str) -> Result<()> {
        let _lock = Self::lock_persistence(id)?;
        if let Some(mut pending) = Pending::read(id)?
            && !owner.is_empty()
            && pending.groups.iter().any(|g| g.owner == owner)
        {
            if pending.claimed {
                // A joint write may already have reached the process.
                pending.groups.clear();
                pending.notice = true;
            } else {
                pending.groups.retain(|g| g.owner != owner);
            }
            pending.store()?;
        }
        Ok(())
    }

    /// Called after final row naming but before the transcript save. The
    /// preparation is valid only for a complete committed group. Use a single
    /// checkpoint for multi-row admissions so a torn journal cannot split one.
    pub fn prepare_claude_input(&mut self, start: usize, owner: &str) -> Result<()> {
        let prepare = || -> Result<()> {
            let _lock = Self::lock_persistence(&self.id)?;
            ensure!(
                !self.relay_storage_changed() && !self.has_pending_rewind(),
                "Session changed before input admission"
            );
            let mut pending = Pending::verified(self)?;
            let end = self.messages.len();
            ensure!(start < end, "Missing admitted row");
            let mut ids = std::collections::HashSet::new();
            ensure!(
                self.messages
                    .iter()
                    .all(|row| !row.id.is_empty() && ids.insert(&row.id)),
                "Missing or duplicate Claude message identity"
            );
            let ids = self.messages[start..]
                .iter()
                .map(|m| m.id.clone())
                .collect();
            let branch = branch(self, start, end)?;
            pending.groups.push(Group {
                owner: owner.to_owned(),
                start,
                ids,
                branch,
            });
            pending.store()
        };
        prepare().map_err(SessionSaveError::wrap)?;
        if self.messages.len() > start + 1 {
            self.mark_messages_full_dirty();
        }
        Ok(())
    }

    /// The compaction manager emits its active suffix, optionally prefixed
    /// by one summary. Ephemeral injections follow the suffix.
    pub fn claude_selection(
        &self,
        owner: Arc<std::fs::File>,
        original_len: usize,
        wakes: &[String],
    ) -> Result<InputAdmission> {
        let _lock = Self::lock_persistence(&self.id)?;
        ensure!(
            !self.relay_storage_changed() && !self.has_pending_rewind(),
            "Session changed before delivery"
        );
        let offset = self
            .compaction
            .as_ref()
            .map_or(0, |c| c.compacted_count)
            .min(self.messages.len());
        let summary = original_len
            .checked_sub(self.messages.len() - offset)
            .filter(|n| *n <= 1)
            .ok_or_else(|| anyhow::anyhow!("Cannot map Claude request to saved transcript"))?;
        let mut selected = Vec::new();
        let mut ephemeral = Vec::new();
        for (i, row) in self.messages.iter().enumerate().skip(offset) {
            if wakes.contains(&row.id) {
                ephemeral.push(i - offset + summary);
            }
        }
        ensure!(
            ephemeral.len() == wakes.len(),
            "Missing or duplicate wake identity"
        );
        let mut pending = if ephemeral.is_empty() {
            Pending::verified(self)?
        } else {
            // A wake can adopt a held turn without claiming (or invalidating)
            // the independent user batch.
            Pending::empty(&self.id, false)
        };
        let count = pending.groups.len();
        pending.groups.retain(|group| group.start >= offset);
        pending.notice |= pending.groups.len() != count;
        for group in &pending.groups {
            selected
                .extend((group.start..group.start + group.ids.len()).map(|i| i - offset + summary));
        }
        let steer_notice =
            ephemeral.is_empty() && crate::soft_interrupt_store::steer::has_notice(&self.id)?;
        pending.notice |= steer_notice;
        if pending.notice {
            // Coalesce both sources before retiring a queue reminder. A
            // cancelled dispatch has not yet told anyone what was lost.
            pending.store()?;
            if steer_notice {
                crate::soft_interrupt_store::steer::notice(&self.id)?;
            }
        }
        Ok(InputAdmission {
            owner,
            session: self.id.clone(),
            revision: (!selected.is_empty() || pending.notice).then_some(pending.revision),
            selected,
            wakes: ephemeral,
            notice: pending.notice,
        })
    }
}

/// Caller holds the persistence lock. No stale dispatch may clear a newer
/// notice or recreate an earlier delivery right.
fn current(input: &InputAdmission) -> Result<Pending> {
    ensure!(
        !Session::pending_rewind_exists(&input.session),
        "Session changed during delivery"
    );
    let pending = Pending::read(&input.session)?
        .ok_or_else(|| anyhow::anyhow!("Input receipt was retired"))?;
    ensure!(
        !pending.revision.is_empty() && Some(&pending.revision) == input.revision.as_ref(),
        "Input claim no longer owns these messages"
    );
    Ok(pending)
}

/// Only a successful enqueue of the status event can consume the notice.
pub fn acknowledge_notice(input: &mut InputAdmission) -> Result<()> {
    let _lock = Session::lock_persistence(&input.session)?;
    let mut pending = current(input)?;
    ensure!(pending.notice && !pending.claimed, "Expired input notice");
    pending.notice = false;
    pending.store()?;
    input.revision = (!pending.groups.is_empty()).then_some(pending.revision);
    input.notice = false;
    Ok(())
}

pub fn transition(input: &mut InputAdmission, claim: bool, rearm: bool) -> Result<()> {
    if input.revision.is_none() {
        return Ok(());
    }
    let _lock = Session::lock_persistence(&input.session)?;
    let mut pending = current(input)?;
    ensure!(
        pending.claimed != claim && !pending.notice,
        "Invalid Claude input transition"
    );
    pending.claimed = claim;
    if !claim && !rearm {
        pending.groups.clear();
    }
    pending.store()?;
    input.revision = (claim || rearm).then_some(pending.revision);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn append(session: &mut Session, text: &str) {
        let msg = crate::message::Message::user(text);
        session.add_message(msg.role, msg.content);
    }

    #[tokio::test]
    async fn pending_groups_require_intact_rows_and_matching_attempts() -> Result<()> {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
        let mut s = Session::create(None, None);
        let owner = Session::lock_execution(&s.id)?;
        append(&mut s, "old");
        s.save_prepared()?;
        let path = Session::claude_unread_path(&s.id)?;
        storage::write_json_secret(&path, &serde_json::json!({"positions":[0],"digest":0}))?;
        append(&mut s, "same");
        s.prepare_claude_input(1, "A")?;
        s.save_prepared()?;
        let mut first = s.claude_selection(owner.clone(), 2, &[])?;
        assert_eq!(first.selected, [1]);
        assert!(first.notice);
        // The provider can be cancelled after selection but before it has a
        // receiver for the notice. A later call must still report it.
        let mut retry =
            Session::load_for_execution(&s.id)?.claude_selection(owner.clone(), 2, &[])?;
        assert!(retry.notice, "selection lost a notice before publication");
        assert!(acknowledge_notice(&mut first).is_err());
        acknowledge_notice(&mut retry)?;
        append(&mut s, "context only");
        append(&mut s, "same");
        append(&mut s, "next");
        s.prepare_claude_input(3, "B")?;
        s.save_prepared()?;
        let s = Session::load_for_execution(&s.id)?;
        let together = s.claude_selection(owner.clone(), 5, &[])?;
        assert!(!together.notice);
        assert_eq!(together.selected, [1, 3, 4]);
        assert!(transition(&mut first, true, false).is_err());
        let wake = s.claude_selection(owner.clone(), 5, &[s.messages[2].id.clone()])?;
        assert_eq!(wake.wakes, [2]);
        assert!(wake.selected.is_empty() && wake.revision.is_none());
        Session::retire_claude_owner(&s.id, "B")?;
        let mut only_a = s.claude_selection(owner.clone(), 5, &[])?;
        assert_eq!(only_a.selected, [1]);
        transition(&mut only_a, true, false)?;
        transition(&mut only_a, false, true)?;
        transition(&mut only_a, true, false)?;
        let mut uncertain = s.claude_selection(owner.clone(), 5, &[])?;
        assert!(uncertain.notice && uncertain.selected.is_empty());
        assert!(transition(&mut only_a, false, true).is_err());
        acknowledge_notice(&mut uncertain)?;
        assert!(!s.claude_selection(owner, 5, &[])?.notice);
        Ok(())
    }

    #[tokio::test]
    async fn partial_or_changed_batch_never_promotes_adjacent_context() -> Result<()> {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
        let mut s = Session::create(None, None);
        let owner = Session::lock_execution(&s.id)?;
        append(&mut s, "previous");
        s.prepare_claude_input(0, "A")?;
        s.save_prepared()?;
        append(&mut s, "queued one");
        append(&mut s, "queued two");
        s.prepare_claude_input(1, "B")?;
        let before = Session::load_for_execution(&s.id)?;
        let only_previous = before.claude_selection(owner.clone(), 1, &[])?;
        assert_eq!(only_previous.selected, [0]);
        assert!(only_previous.notice);
        s.prepare_claude_input(1, "B")?;
        s.save_prepared()?;
        s.messages[2].content = crate::message::Message::user("changed").content;
        let changed = s.claude_selection(owner, 3, &[])?;
        assert_eq!(changed.selected, [0]);
        assert!(changed.notice);
        Ok(())
    }
}
