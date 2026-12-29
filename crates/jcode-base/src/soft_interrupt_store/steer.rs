// Purpose: Reserve an identified queued input before the Claude Code CLI can act on it.
// Invariants: Only the live sender may release a matching attempt. Unknown starts stay inert.
use super::*;

/// Preserve the daemon receipt, or bind an opaque SDK steer ID to one row.
/// Session scope comes from the transcript holding that row.
pub fn receipt(id: &str) -> String {
    use sha2::{Digest, Sha256};
    delivery_id(id)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("delivery_client_{:x}", Sha256::digest(id.as_bytes())))
}

/// Called while the live queue is locked. No write for an unkeyed steer.
/// A cancelled or already reserved copy must not create another attempt.
pub fn reserve(session: &str, message: &SoftInterruptMessage, attempt: &str) -> Result<bool> {
    let Some(id) = message.client_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    if crate::session::session_exists(session) {
        let saved = crate::session::Session::load_for_execution(session)?;
        let receipt = receipt(id);
        if saved.messages.iter().any(|row| row.id == receipt) {
            return Ok(false);
        }
    }
    let mut reserved = false;
    update(session, |entries| {
        let index = entries.iter().position(|e| e.is(id)).unwrap_or_else(|| {
            entries.push(PersistedSoftInterrupt::from(message.clone()).owned());
            entries.len() - 1
        });
        let entry = &mut entries[index];
        if entry.attempt.is_some()
            || entry.content != message.content
            || entry.images != message.images
        {
            return false;
        }
        entry.attempt = Some(attempt.to_owned());
        reserved = true;
        true
    })?;
    Ok(reserved)
}

pub fn release(session: &str, attempt: &str) -> Result<()> {
    update(session, |entries| {
        if let Some(entry) = entries
            .iter_mut()
            .find(|e| e.attempt.as_deref() == Some(attempt))
        {
            entry.attempt = None;
            return true;
        }
        false
    })
}

pub fn check_attempt(
    session: &str,
    id: &str,
    content: &str,
    images: &[(String, String)],
) -> Result<bool> {
    let Some(entry) = read(session)?
        .into_iter()
        .find(|e| e.is(id) && e.attempt.is_some())
    else {
        return Ok(false);
    };
    anyhow::ensure!(
        entry.content == content && entry.images == images,
        "This steer ID was used for a different message"
    );
    Ok(true)
}

pub fn reserved(session: &str) -> Result<Vec<String>> {
    Ok(read(session)?
        .into_iter()
        .filter(|e| e.attempt.is_some())
        .filter_map(|e| e.client_id)
        .collect())
}

pub(crate) fn has_notice(session: &str) -> Result<bool> {
    Ok(read(session)?
        .iter()
        .any(|entry| entry.attempt.as_ref().is_some_and(|id| !id.is_empty())))
}

/// A surviving attempt can no longer be attributed to a live sender. Keep
/// the receipt for a reconnect, and report the uncertainty only once.
pub fn notice(session: &str) -> Result<bool> {
    let mut found = false;
    update(session, |entries| {
        for entry in entries {
            if let Some(attempt) = &mut entry.attempt
                && !attempt.is_empty()
            {
                attempt.clear();
                found = true;
            }
        }
        found
    })?;
    Ok(found)
}

#[cfg(test)]
#[tokio::test]
async fn queue_recovery_obeys_the_specific_steer_attempt() -> Result<()> {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let session = crate::id::new_id("session");
    let mut message = SoftInterruptMessage {
        content: "same".into(),
        images: vec![],
        urgent: false,
        source: SoftInterruptSource::User,
        client_id: None,
    };
    assert!(!reserve(&session, &message, "one")?);
    message.client_id = Some("opaque".into());
    assert!(reserve(&session, &message, "one")?);
    assert!(!reserve(&session, &message, "two")?);
    assert!(check_attempt(&session, "opaque", "same", &[])?);
    assert!(check_attempt(&session, "opaque", "changed", &[]).is_err());
    assert!(
        check_attempt(
            &session,
            "opaque",
            "same",
            &[("image/png".into(), "data".into())]
        )
        .is_err()
    );
    release(&session, "two")?;
    assert!(restore(&session, false, |_, _| false, |_| false)?.is_empty());
    assert!(notice(&session)?);
    assert!(!notice(&session)?);
    release(&session, "one")?;
    assert!(restore(&session, false, |_, _| false, |_| false)?.is_empty());
    message.client_id = Some("second".into());
    assert!(reserve(&session, &message, "three")?);
    release(&session, "three")?;
    let queue = restore(&session, false, |_, _| false, |_| false)?;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].client_id, message.client_id);
    Ok(())
}
