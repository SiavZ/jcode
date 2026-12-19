// Purpose: Exercise session and repository matching, status lifetime and stream failure handling.
// Invariants: Hide unrelated or stale builds and use local fixtures to bound the watcher’s output.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/justrust_status/tests.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── external: serde_json [test]
// ├── external: sh [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn ownership_distinguishes_session_from_repository_for_all_outcomes() {
    for active in [true, false] {
        for ok in [true, false] {
            for owner in ["ours", "other"] {
                let run = serde_json::json!({
                    "cwd": "/repo/app", "agent_session": owner,
                    "wall": 5, "ago": 1, "ok": ok
                });
                let value = if active {
                    serde_json::json!({"active": [run]})
                } else {
                    serde_json::json!({"recent": run})
                };
                let snapshot: Snapshot = serde_json::from_value(value).unwrap();
                let row = snapshot
                    .row(Some("ours"), Some("/repo/app"), Duration::ZERO)
                    .unwrap();
                assert_eq!(row.own_session, owner == "ours");
                assert_eq!(
                    row.tone,
                    if active {
                        Tone::Active
                    } else if ok {
                        Tone::Success
                    } else {
                        Tone::Failure
                    }
                );
            }
        }
    }
}

#[test]
fn old_waybar_api_remains_usable_without_resource_fields() {
    let snapshot: Snapshot = serde_json::from_str(r#"{"active":[{"cwd":"/repo/engine","args":["test","--lib"],"place":"hosted","elapsed":51,"live":{"phase":"testing"}}],"recent":null}"#).unwrap();
    let row = snapshot
        .row(None, Some("/repo/engine"), Duration::ZERO)
        .unwrap();
    assert_eq!(
        row.text,
        "justrust [remote/hosted] test engine · 51s · testing"
    );
    assert_eq!(row.tone, Tone::Active);
}

#[test]
fn session_match_wins_over_repo_and_global_builds() {
    let snapshot: Snapshot = serde_json::from_str(r#"{"active":[{"cwd":"/repo/engine","args":["check"],"place":"local"},{"cwd":"/other/rewrite","args":["test"],"place":"hosted","agent_session":"ours","elapsed":100,"ncpu":96,"cpu_cores":7.8,"live":{"phase":"compiling","done":2,"total":10}},{"cwd":"/other/unrelated","args":["build"],"place":"local"}]}"#).unwrap();
    let row = snapshot
        .row(Some("ours"), Some("/repo/engine"), Duration::ZERO)
        .unwrap();
    assert!(
        row.text
            .contains("test rewrite · 1m40s · 7.8/96 cores · compiling 2/10")
    );
    assert!(row.text.ends_with("+1 other active build"));
}

#[test]
fn additional_active_build_count_is_pluralized() {
    for (count, suffix) in [
        (1, None),
        (2, Some(" · +1 other active build")),
        (3, Some(" · +2 other active builds")),
    ] {
        let snapshot = Snapshot {
            active: (0..count)
                .map(|_| Active {
                    cwd: "/repo/app".into(),
                    ..Active::default()
                })
                .chain(std::iter::once(Active {
                    cwd: "/unrelated".into(),
                    ..Active::default()
                }))
                .collect(),
            recent: None,
        };
        let row = snapshot
            .row(None, Some("/repo/app"), Duration::ZERO)
            .unwrap();
        match suffix {
            Some(suffix) => assert!(row.text.ends_with(suffix), "{}", row.text),
            None => assert!(!row.text.contains("other active"), "{}", row.text),
        }
    }
}

#[test]
fn unrelated_builds_are_hidden_and_not_counted() {
    let snapshot: Snapshot = serde_json::from_str(
        r#"{"active":[{"cwd":"/other","agent_session":"theirs"},{"cwd":"/repo/app2"}]}"#,
    )
    .unwrap();
    assert!(
        snapshot
            .row(Some("ours"), Some("/repo/app"), Duration::ZERO)
            .is_none()
    );
    assert!(snapshot.row(None, None, Duration::ZERO).is_none());
    let scoped: Snapshot = serde_json::from_str(r#"{"active":[{"cwd":"/repo/app/subcrate","args":["check"],"agent_session":"theirs"},{"cwd":"/other"}]}"#).unwrap();
    let row = scoped
        .row(Some("ours"), Some("/repo/app"), Duration::ZERO)
        .unwrap();
    assert!(row.text.contains("check subcrate"));
    assert!(!row.text.contains("builds"));
}

#[test]
fn unrelated_active_build_does_not_hide_scoped_completion() {
    let snapshot: Snapshot = serde_json::from_str(
        r#"{"active":[{"cwd":"/other"}],"recent":{"cwd":"/repo/app","wall":1,"ok":true,"ago":0}}"#,
    )
    .unwrap();
    assert_eq!(
        snapshot
            .row(Some("ours"), Some("/repo/app"), Duration::ZERO)
            .unwrap()
            .tone,
        Tone::Success
    );
    let unknown: Snapshot =
        serde_json::from_str(r#"{"recent":{"wall":1,"ok":true,"ago":0}}"#).unwrap();
    assert!(
        unknown
            .row(Some("ours"), Some("/repo/app"), Duration::ZERO)
            .is_none()
    );
}

#[test]
fn repo_matching_respects_path_components() {
    assert_eq!(relevance(None, "/repo/app2", None, Some("/repo/app")), 0);
    assert_eq!(
        relevance(None, "/repo/app/crate", None, Some("/repo/app")),
        1
    );
}

#[test]
fn stale_and_other_session_completions_are_hidden() {
    let snapshot: Snapshot = serde_json::from_str(r#"{"recent":{"cwd":"/repo/engine","args":["test"],"place":"local","wall":10,"ok":false,"ago":2,"agent_session":"ours"}}"#).unwrap();
    assert!(
        snapshot
            .row(Some("other"), Some("/other"), Duration::ZERO)
            .is_none()
    );
    assert!(
        snapshot
            .row(Some("ours"), None, COMPLETION_RETENTION)
            .is_none()
    );
    let row = snapshot.row(Some("ours"), None, Duration::ZERO).unwrap();
    assert_eq!(row.tone, Tone::Failure);
    assert!(row.text.ends_with("failed in 10s"));
}

#[test]
fn unknown_cores_are_not_presented_as_zero() {
    let snapshot: Snapshot = serde_json::from_str(
        r#"{"active":[{"cwd":"/repo/engine","label":"engine test","place":"local","ncpu":16}]}"#,
    )
    .unwrap();
    assert!(
        snapshot
            .row(None, Some("/repo/engine"), Duration::ZERO)
            .unwrap()
            .text
            .contains("?/16 cores")
    );
    assert_eq!(clean("evil\n\u{1b}[31m"), "evil[31m");
}

fn feed(json: &str) -> tokio::sync::watch::Receiver<Option<Option<Arc<Snapshot>>>> {
    let snapshot = serde_json::from_str::<Snapshot>(json).unwrap();
    let (sender, receiver) = tokio::sync::watch::channel(Some(Some(Arc::new(snapshot))));
    std::mem::forget(sender);
    receiver
}

#[test]
fn matching_completion_survives_unrelated_updates_and_expires() {
    let mut poller = Poller {
        stream: Some(feed(
            r#"{"recent":{"cwd":"/repo/app","args":["test"],"wall":51,"ok":true,"ago":1,"agent_session":"ours"}}"#,
        )),
        ..Default::default()
    };
    poller.stream.as_mut().unwrap().mark_changed();
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    assert!(poller.row().unwrap().text.contains("finished in 51s"));
    let mut next = feed(
        r#"{"active":[{"cwd":"/other"}],"recent":{"cwd":"/other","wall":1,"ok":false,"ago":0}}"#,
    );
    next.mark_changed();
    poller.stream = Some(next);
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    assert!(poller.row().unwrap().text.contains("finished in 51s"));
    poller.snapshot = None;
    poller.last_finished.as_mut().unwrap().1 = Instant::now() - Duration::from_secs(60);
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    assert!(poller.row().is_some());
    poller.refresh(Some("theirs"), Some("/other"), true);
    assert!(poller.row().is_none());
    poller.last_finished.as_mut().unwrap().1 = Instant::now() - COMPLETION_RETENTION;
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    assert!(poller.row().is_none());
}

#[test]
fn idle_snapshot_stays_current_without_new_lines() {
    let mut poller = Poller {
        stream: Some(feed(
            r#"{"active":[],"recent":{"cwd":"/repo/app","args":["test"],"wall":3,"ok":true,"ago":1,"agent_session":"ours"}}"#,
        )),
        ..Default::default()
    };
    poller.stream.as_mut().unwrap().mark_changed();
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    poller.received = Some(Instant::now() - Duration::from_secs(30));
    poller.last_finished = None;
    poller.refresh(Some("ours"), Some("/repo/app"), true);
    assert!(poller.row().unwrap().text.contains("finished in 3s"));
}

#[test]
fn disabled_poller_clears_cached_builds_without_starting_queries() {
    let mut poller = Poller {
        row: Some(StatusRow {
            text: "old".into(),
            tone: Tone::Active,
            own_session: false,
        }),
        ..Default::default()
    };
    assert!(poller.refresh(None, None, false));
    assert!(poller.row().is_none());
    assert!(poller.stream.is_none());
}

async fn first(program: &std::path::Path) -> Option<Option<Arc<Snapshot>>> {
    let mut receiver = spawn_stream(program.as_os_str().to_owned());
    receiver.changed().await.ok()?;
    receiver.borrow().clone()
}

#[tokio::test]
async fn missing_executable_is_optional() {
    assert!(matches!(
        first(std::path::Path::new("/nonexistent/justrust-status-test")).await,
        Some(None) | None
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn status_stream_is_bounded_and_streams_lines() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("status");
    let write = |body: &str| {
        std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    write(
        "test \"$1 $2 $3\" = 'status --json --watch' || exit 9\necho '{\"active\":[],\"recent\":null}'\nsleep 0.2\necho '{\"active\":[{\"cwd\":\"/x\"}]}'\nsleep 10",
    );
    let mut receiver = spawn_stream(program.as_os_str().to_owned());
    receiver.changed().await.unwrap();
    assert!(
        receiver
            .borrow_and_update()
            .clone()
            .unwrap()
            .unwrap()
            .active
            .is_empty()
    );
    receiver.changed().await.unwrap();
    assert_eq!(
        receiver
            .borrow_and_update()
            .clone()
            .unwrap()
            .unwrap()
            .active
            .len(),
        1
    );
    drop(receiver);
    write("echo 'not json'");
    assert!(matches!(first(&program).await, Some(None)));
    write("exec head -c 524289 /dev/zero");
    assert!(matches!(first(&program).await, Some(None)));
    write("exit 1");
    assert!(matches!(first(&program).await, Some(None)));
}
