// Purpose: Verify interrupt round trips, targeted removal and recovery after unreadable or corrupt input.
// Invariants: Preserve client IDs and image payloads through failed reads and skip the directory denial case when running as root.
// Outbound module/file tree:
// crates/jcode-base/src/soft_interrupt_store_tests.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/soft_interrupt_store.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: libc [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn append_take_and_clear_round_trip() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp dir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());

    let session_id = "ses_soft_interrupt_store";
    append(
        session_id,
        SoftInterruptMessage {
            content: "hello".to_string(),
            images: Vec::new(),
            urgent: true,
            source: SoftInterruptSource::System,
            client_id: None,
        },
    )
    .expect("append first interrupt");
    append(
        session_id,
        SoftInterruptMessage {
            content: "world".to_string(),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::FileActivity,
            client_id: None,
        },
    )
    .expect("append second interrupt");

    let loaded = load(session_id).expect("load interrupts");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].content, "hello");
    assert!(loaded[0].urgent);
    assert_eq!(loaded[1].content, "world");
    assert_eq!(loaded[1].source, SoftInterruptSource::FileActivity);

    append(
        session_id,
        SoftInterruptMessage {
            content: "peer delivery".into(),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::PeerMessage,
            client_id: None,
        },
    )
    .expect("append peer message");

    let taken = restore(session_id, false, |_, _| false, |_| false).expect("take interrupts");
    assert_eq!(taken.len(), 3);
    assert_eq!(taken[2].source, SoftInterruptSource::PeerMessage);
    let ids: Vec<_> = taken.into_iter().filter_map(|m| m.client_id).collect();
    assert_eq!(remove_by_client_ids(session_id, &ids).unwrap().len(), 3);
    assert!(load(session_id).expect("reload after take").is_empty());

    append(
        session_id,
        SoftInterruptMessage {
            content: "later".to_string(),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::User,
            client_id: None,
        },
    )
    .expect("append later interrupt");
    clear(session_id).expect("clear interrupts");
    assert!(load(session_id).expect("load after clear").is_empty());

    for (content, client_id) in [("x", Some("f1")), ("y", None), ("z", Some("f2"))] {
        append(
            session_id,
            SoftInterruptMessage {
                content: content.to_string(),
                images: Vec::new(),
                urgent: false,
                source: SoftInterruptSource::User,
                client_id: client_id.map(str::to_string),
            },
        )
        .expect("append id-bearing interrupt");
    }
    let removed = remove_by_client_ids(session_id, &["f2".to_string(), "nope".to_string()])
        .expect("remove by id");
    assert_eq!(removed, vec!["f2".to_string()]);
    let left = load(session_id).expect("load after remove");
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].client_id.as_deref(), Some("f1"));
    assert!(delivery_id(left[1].client_id.as_deref().unwrap()).is_some());
    clear(session_id).expect("clear interrupts");

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[cfg(unix)]
#[test]
fn unreadable_parent_is_an_error_and_preserves_stored_prompts() {
    use std::os::unix::fs::PermissionsExt;
    if jcode_sys::geteuid() == 0 {
        eprintln!("permission-denial fixture skipped: root bypasses directory permissions");
        return;
    }
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "unreadable-parent";
    append(
        session,
        SoftInterruptMessage {
            content: "pending".into(),
            images: vec![("image/png".into(), "ZmFrZQ==".into())],
            urgent: false,
            source: SoftInterruptSource::User,
            client_id: Some("held-image".into()),
        },
    )
    .unwrap();
    let path = path_for_session(session).unwrap();
    let parent = path.parent().unwrap();
    let permissions = std::fs::metadata(parent).unwrap().permissions();
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o000)).unwrap();
    let loaded = load(session);
    let removed = remove_by_client_ids(session, &["held-image".into()]);
    std::fs::set_permissions(parent, permissions).unwrap();
    assert!(loaded.is_err(), "an unsearchable store must not look empty");
    assert!(
        removed.is_err(),
        "unreadable input must not appear not_queued"
    );
    let left = load(session).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].client_id.as_deref(), Some("held-image"));
    assert_eq!(left[0].images, [("image/png".into(), "ZmFrZQ==".into())]);
}

#[test]
fn corrupt_primary_keeps_existing_backup_recovery() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "backup-recovery";
    append(
        session,
        SoftInterruptMessage {
            content: "recoverable".into(),
            images: Vec::new(),
            urgent: false,
            source: SoftInterruptSource::User,
            client_id: Some("recoverable-id".into()),
        },
    )
    .unwrap();
    let path = path_for_session(session).unwrap();
    std::fs::copy(&path, path.with_extension("bak")).unwrap();
    std::fs::write(&path, "broken JSON").unwrap();
    let recovered = load(session).unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].client_id.as_deref(), Some("recoverable-id"));
}

fn message(content: &str, source: SoftInterruptSource) -> SoftInterruptMessage {
    SoftInterruptMessage {
        content: content.into(),
        images: Vec::new(),
        urgent: false,
        source,
        client_id: None,
    }
}

fn texts(messages: &[SoftInterruptMessage]) -> Vec<&str> {
    messages.iter().map(|m| m.content.as_str()).collect()
}

/// A snapshot keeps what left the queue and was not saved, and a late restore
/// leaves what this process holds.
#[test]
fn a_snapshot_and_a_late_restore_leave_the_entries_of_others() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "owned-entries";
    let wake = |content: &str| message(content, SoftInterruptSource::BackgroundTask);
    append(session, wake("deferred")).unwrap();
    update(session, |entries| {
        let mut dead = PersistedSoftInterrupt::from(wake("dead process"));
        dead.owner = Some("gone".into());
        entries.push(dead);
        true
    })
    .unwrap();
    let mut queue = [wake("same"), wake("same")];
    queue.iter_mut().for_each(|message| add(session, message));
    assert_ne!(queue[0].client_id, queue[1].client_id);
    let mut live = [queue[1].clone(), wake("new")];
    snapshot(session, &mut live).unwrap();
    assert!(live[1].client_id.is_some(), "its delivery can be dropped");
    let left = load(session).unwrap();
    let all = ["same", "new", "deferred", "dead process", "same"];
    assert_eq!(texts(&left), all);

    let late = || restore(session, true, |_, _| false, |_| false).unwrap();
    assert_eq!(texts(&late()), ["deferred", "dead process"]);
    assert!(late().is_empty(), "they are held now");
    let mut again = left[2].clone();
    again
        .client_id
        .clone_from(&load(session).unwrap()[2].client_id);
    append(session, again).unwrap();
    assert_eq!(texts(&load(session).unwrap()), all, "one copy per delivery");
}

/// Only a prompt that no client keeps may start a turn after a restore. It
/// keeps its delivery id, also over a second restore.
#[test]
fn restore_marks_prompts_only_the_daemon_held() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "held-prompts";
    let user = SoftInterruptSource::User;
    let mut phone = message("phone", user);
    add(session, &mut phone);
    let mut cancel = message("cancel notice", user);
    cancel.urgent = true;
    add(session, &mut cancel);
    add(
        session,
        &mut message("wake", SoftInterruptSource::BackgroundTask),
    );
    // A client's steer reaches the disk only when the session closes.
    let mut queue = load(session).unwrap();
    queue.push(message("steer without id", user));
    snapshot(session, &mut queue).unwrap();
    // What an older version marked has no id.
    update(session, |entries| {
        let mut older = PersistedSoftInterrupt::held(&message("older", user));
        older.client_id = Some(RESTORED_PROMPT.into());
        entries.push(older);
        true
    })
    .unwrap();
    for _ in 0..2 {
        let mut restored = restore(session, false, |_, _| false, |_| false).unwrap();
        assert_eq!(restored.len(), 5);
        let id = restored[0].client_id.as_deref().and_then(delivery_id);
        assert_eq!(id, phone.client_id.as_deref());
        restored.retain(is_restored_prompt);
        assert_eq!(texts(&restored), ["phone", "older"]);
    }
}

#[test]
fn a_queued_message_is_synced_to_the_disk() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let synced = || crate::storage::SYNCED_WRITES.get();
    let wake = message("wake", SoftInterruptSource::BackgroundTask);
    let before = synced();
    add("synced", &mut wake.clone());
    append("synced", wake).unwrap();
    assert_eq!(synced() - before, 2);
}
