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

    let taken = restore(session_id, |_, _| false, |_| false).expect("take interrupts");
    assert_eq!(taken.len(), 3);
    assert_eq!(taken[2].source, SoftInterruptSource::PeerMessage);
    settle(session_id, &[]).expect("settle delivered interrupts");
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
    assert_eq!(left[1].client_id, None);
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

/// Another process's entry, and one no live queue holds, wait for a restore.
#[test]
fn settle_and_snapshot_only_touch_what_this_process_queued() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "owned-entries";
    let message = |content: &str| SoftInterruptMessage {
        content: content.into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    };
    let left = || -> Vec<String> {
        let entries = load(session).unwrap();
        entries.into_iter().map(|entry| entry.content).collect()
    };
    append(session, message("deferred")).unwrap();
    update(session, |entries| {
        let mut dead = PersistedSoftInterrupt::from(message("dead process"));
        dead.owner = Some("gone".into());
        entries.push(dead);
        true
    })
    .unwrap();
    for text in ["same", "same", "task bg-7 done"] {
        add(session, &message(text));
    }
    settle(session, &[message("same"), message("task bg-7 done")]).unwrap();
    assert_eq!(
        left(),
        ["deferred", "dead process", "same", "task bg-7 done"]
    );
    snapshot(session, &[message("new")]).unwrap();
    assert_eq!(left(), ["new", "deferred", "dead process"]);

    // One delivery accounts for one of two equal messages.
    append(session, message("deferred")).unwrap();
    let mut delivered = vec!["deferred"];
    let restored = restore(
        session,
        |text, _| match delivered.iter().position(|seen| *seen == text) {
            Some(index) => delivered.remove(index) == text,
            None => false,
        },
        |_| false,
    )
    .unwrap();
    assert_eq!(restored.len(), 3);
    assert_eq!(left(), ["new", "dead process", "deferred"]);
    settle(session, &[]).unwrap();
    assert!(left().is_empty());

    let queued = [message("task bg-7 done")];
    assert!(holds_completion(&queued, "bg-7") && !holds_completion(&queued, "bg-8"));
}

/// Only a prompt that no client keeps may start a turn after a restore, and a
/// message put back into the queue has exactly one copy.
#[test]
fn restore_marks_prompts_only_the_daemon_held_and_keep_adds_no_second_copy() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "held-prompts";
    let message = |content: &str, urgent, source| SoftInterruptMessage {
        content: content.into(),
        images: Vec::new(),
        urgent,
        source,
        client_id: None,
    };
    let phone = message("phone", false, SoftInterruptSource::User);
    let steer = message("steer without id", false, SoftInterruptSource::User);
    add(session, &phone);
    add(
        session,
        &message("cancel notice", true, SoftInterruptSource::User),
    );
    add(
        session,
        &message("wake", false, SoftInterruptSource::BackgroundTask),
    );
    // A client's steer reaches the disk only when the session closes.
    let mut queue = load(session).unwrap();
    queue.push(steer.clone());
    snapshot(session, &queue).unwrap();
    let marked = |queue: &[SoftInterruptMessage]| -> Vec<String> {
        let marked = queue.iter().filter(|m| m.client_id.is_some());
        marked.map(|m| m.content.clone()).collect()
    };
    let restored = restore(session, |_, _| false, |_| false).unwrap();
    assert_eq!(restored.len(), 4);
    assert_eq!(marked(&restored), ["phone"]);

    keep(session, &restored[0], &restored);
    assert_eq!(load(session).unwrap().len(), 4, "its copy is still there");
    settle(session, &restored[1..]).unwrap();
    keep(session, &restored[0], &restored);
    assert_eq!(marked(&load(session).unwrap()), ["phone"]);
    assert_eq!(load(session).unwrap().len(), 4);
}

#[test]
fn a_queued_message_is_synced_to_the_disk() {
    let _env = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let synced = || crate::storage::SYNCED_WRITES.get();
    let message = SoftInterruptMessage {
        content: "wake".into(),
        images: Vec::new(),
        urgent: false,
        source: SoftInterruptSource::BackgroundTask,
        client_id: None,
    };
    let before = synced();
    add("synced", &message);
    append("synced", message).unwrap();
    assert_eq!(synced() - before, 2);
}
