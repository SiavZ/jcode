// Purpose: Verify what a save says it left on the disk when folding its journal fails, and that a delivered message is as durable in the snapshot as in the journal.
// Invariants: A folder without write permission takes appends to its files and refuses a new snapshot.
use super::*;
use crate::session::SaveOutcome;
use std::os::unix::fs::PermissionsExt;

fn say(session: &mut Session, text: String) {
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text,
            cache_control: None,
        }],
    );
}

#[test]
fn a_saved_journal_that_cannot_be_folded_is_no_failed_save() -> Result<()> {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let mut session = Session::create(None, None);
    say(&mut session, "one".into());
    session.save()?;
    say(&mut session, "two".into());
    session.save()?;
    let sessions = crate::storage::jcode_dir()?.join("sessions");
    let allow = |mode| std::fs::set_permissions(&sessions, std::fs::Permissions::from_mode(mode));
    say(&mut session, "x".repeat(600 * 1024));
    allow(0o500)?;
    let saved = session.save();
    allow(0o700)?;
    saved?;
    assert!(session_journal_path(&session.id)?.exists());
    assert_eq!(Session::load(&session.id)?.messages.len(), 3);
    say(&mut session, "four".into());
    session.save()?;
    assert!(!session_journal_path(&session.id)?.exists(), "folded now");
    assert_eq!(Session::load(&session.id)?.messages.len(), 4);
    Ok(())
}

#[test]
fn a_snapshot_is_synced_when_its_journal_delivered_a_queued_message() -> Result<()> {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new()?;
    let mut session = Session::create(None, None);
    say(&mut session, "one".into());
    session.save()?;
    say(&mut session, "wake".into());
    session.messages.last_mut().unwrap().id = crate::soft_interrupt_store::new_delivery_id();
    let outcome = session.save_delivery()?;
    assert!(matches!(outcome, SaveOutcome::Written { warning: None }));
    let synced = crate::storage::SYNCED_WRITES.get();
    session.sync_saved()?;
    assert!(crate::storage::SYNCED_WRITES.get() > synced);
    // Also after a restart, which must learn it from the journal.
    let mut session = Session::load(&session.id)?;
    let synced = crate::storage::SYNCED_WRITES.get();
    session.title = Some("new title".into());
    say(&mut session, "x".repeat(600 * 1024));
    session.save()?;
    assert!(!session_journal_path(&session.id)?.exists());
    assert_eq!(crate::storage::SYNCED_WRITES.get() - synced, 1);
    // And every later one: it replaces the synced snapshot, the next its backup.
    for title in ["second", "third"] {
        let synced = crate::storage::SYNCED_WRITES.get();
        session.title = Some(title.into());
        session.save()?;
        assert_eq!(crate::storage::SYNCED_WRITES.get() - synced, 1, "{title}");
    }
    Ok(())
}
