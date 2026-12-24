// Purpose: Check session ids, log tails, owner locks and detached turns.
// Invariants: Prompts are passed on literally.
// Outbound module/file tree:
// src/cli/cloud_session_ops/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── src/cli/cloud_session_ops.rs
use super::*;

#[test]
fn validates_detached_start_receipt() {
    assert!(
        validate_started_receipt(br#"{"session_id":"s","state":"running","pid":42}"#, "s").is_ok()
    );
    for bytes in [
        b"not json".as_slice(),
        br#"{}"#,
        br#"{"session_id":"other","state":"running","pid":42}"#,
        br#"{"session_id":"s","state":"idle","pid":42}"#,
        br#"{"session_id":"s","state":"running","pid":0}"#,
    ] {
        assert!(validate_started_receipt(bytes, "s").is_err());
    }
}

#[test]
fn rejects_path_and_shell_ids() {
    for id in [
        "",
        ".",
        "..",
        "../escape",
        "a/b",
        "a b",
        "a;echo",
        "$(id)",
        "a\n",
    ] {
        assert!(checked_id(id).is_err(), "{id:?}");
    }
    assert!(checked_id("session-fox_123.json").is_ok());
}

#[test]
fn log_tail_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("run.log");
    assert_eq!(tail(&log, 2).unwrap(), "");
    std::fs::write(&log, "one\ntwo\nthree\n").unwrap();
    assert_eq!(tail(&log, 2).unwrap(), "two\nthree\n");
    assert_eq!(tail(&log, 0).unwrap(), "");
    std::fs::write(&log, "one\ntwo").unwrap();
    assert_eq!(tail(&log, 1).unwrap(), "two");
}

#[test]
fn owner_lock_excludes_second_descriptor_and_releases() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owner.lock");
    let first = lock_file(&path).unwrap();
    first.try_lock().unwrap();
    let second = lock_file(&path).unwrap();
    assert!(matches!(
        second.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(first);
    second.try_lock().unwrap();
}

#[cfg(unix)]
#[test]
fn supervisor_preserves_literal_prompt_and_failed_exit() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join("fake jcode");
    std::fs::write(&executable, "#!/bin/sh\nprintf '%s' \"$8\"\nexit 7\n").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let exit = dir.path().join("exit status");
    let prompt = "$(touch should-not-exist); 'quoted'\nnext line";
    let out = jcode_env::command("/bin/sh")
        .arg("-c")
        .arg(SUPERVISOR)
        .arg("fixture")
        .arg(&executable)
        .arg("session-fixture")
        .arg(&exit)
        .arg(prompt)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(std::fs::read_to_string(exit).unwrap(), "7\n");
    assert_eq!(String::from_utf8(out.stdout).unwrap(), prompt);
}

#[test]
fn timeout_is_downcastable() {
    let error: anyhow::Error = WaitTimeout.into();
    assert!(error.downcast_ref::<WaitTimeout>().is_some());
}
