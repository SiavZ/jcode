// Purpose: Check when a continuation is delivered, refused, retried or superseded, and how cuts are told apart.
// Invariants: Isolate runtime storage and never ask a model.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_recovery_turns_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_shutdown.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_tests.rs
// ├── crates/jcode-app-core/src/server/reload_recovery_turns.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::super::tests::IsolatedHome;
use super::*;

const OLD: &str = "client_message_accepted";

fn turn(turn_id: u64) -> TurnIdentity {
    TurnIdentity {
        runtime_generation: "recovery-turns".into(),
        turn_id,
    }
}

fn record(id: &str) -> ReloadRecoveryRecord {
    peek_for_session(id).unwrap().unwrap()
}

/// A daemon exit cuts the turn that runs now. Returns the offered text.
fn cut_turn(id: &str) -> String {
    owe(id, &interrupted_text(), shutdown::SHUTDOWN_REASON)
}

fn owe(id: &str, text: &str, reason: &str) -> String {
    let directive = ReloadRecoveryDirective {
        continuation_message: text.into(),
        ..Default::default()
    };
    let role = ReloadRecoveryRole::InterruptedPeer;
    persist_intent("shutdown-1", id, role, directive, reason).unwrap();
    record(id).directive.continuation_message
}

fn accept(id: &str, turn_id: u64, reminder: Option<&str>) {
    accepted(id, &turn(turn_id), false, reminder, OLD);
}

fn run(id: &str, turn_id: u64, reminder: Option<&str>, ok: bool) {
    accept(id, turn_id, reminder);
    input_saved(id, &turn(turn_id));
    ended(id, &turn(turn_id), ok);
}

fn refused(id: &str, reminder: &str) -> Option<(bool, Option<String>)> {
    let replay = replay(id, reminder).unwrap()?;
    Some((replay.superseded, replay.rest))
}

fn retry(text: &str) -> String {
    format!("{}{text}", crate::tool::selfdev::EXECUTION_RETRY_PREFIX)
}

/// A1-1: nothing is lost when the daemon stops between accept and save.
#[test]
fn continuation_stays_owed_until_its_input_is_saved() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let text = cut_turn("saved");
    accept("saved", 1, Some(&text));
    assert!(has_pending_for_session("saved"), "lost by a stop right now");
    input_saved("saved", &turn(9));
    assert!(has_pending_for_session("saved"), "another turn settled it");
    input_saved("saved", &turn(1));
    assert!(!has_pending_for_session("saved"));
    assert_eq!(record("saved").reason, OLD);
    // A prompt is no different: until it is saved the cut turn is still owed.
    cut_turn("prompted");
    accept("prompted", 1, None);
    assert!(has_pending_for_session("prompted"));
    input_saved("prompted", &turn(1));
    assert_eq!(record("prompted").reason, SUPERSEDED);
}

#[test]
fn continuation_that_ran_is_refused_however_a_client_sends_it() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let text = cut_turn("ran");
    run("ran", 1, Some(&text), true);
    assert_eq!(refused("ran", &text), Some((false, None)));
    assert_eq!(refused("ran", &interrupted_text()), Some((false, None)));
    assert_eq!(refused("ran", &retry(&text)), Some((false, None)));
    let joined = retry(&format!("{text}\n\ncloud"));
    assert_eq!(refused("ran", &joined), Some((false, Some("cloud".into()))));
    assert_eq!(refused("ran", "ordinary reminder"), None);
    assert_eq!(refused("ran", &format!("{text} and more")), None);
    assert_eq!(refused("never-cut", &text), None);
    // A later prompt does not reopen it.
    run("ran", 2, None, true);
    assert_eq!(refused("ran", &retry(&text)), Some((false, None)));
}

#[test]
fn failed_continuation_runs_again_only_as_a_retry() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let text = cut_turn("failed");
    run("failed", 1, Some(&text), false);
    assert_eq!(refused("failed", &text), Some((false, None)));
    assert_eq!(refused("failed", &retry(&text)), None);
    run("failed", 2, Some(&retry(&text)), true);
    assert_eq!(refused("failed", &retry(&text)), Some((false, None)));
}

#[test]
fn another_message_supersedes_a_shutdown_intent_but_not_a_reload_intent() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    for reminder in [None, Some("another reminder")] {
        let text = cut_turn("moved-on");
        accept("moved-on", 1, reminder);
        assert_eq!(refused("moved-on", &retry(&text)), Some((true, None)));
        input_saved("moved-on", &turn(1));
        ended("moved-on", &turn(1), true);
        assert_eq!(refused("moved-on", &retry(&text)), Some((true, None)));
        assert!(record("moved-on").accepted_answer().is_none());
    }
    owe("reloaded", "continue", "reload");
    run("reloaded", 1, None, true);
    shutdown::retire_on_replaced_transcript("reloaded");
    assert!(has_pending_for_session("reloaded"));
    // The daemon's own turn is not the client moving on.
    cut_turn("woken");
    accepted("woken", &turn(1), true, None, "wake");
    input_saved("woken", &turn(1));
    ended("woken", &turn(1), true);
    assert!(has_pending_for_session("woken"));
}

/// F-B6-1, F-B6-6, F-B6-8: each cut has its own text, a cut continuation keeps
/// naming the work it continued, and an older cut's text runs nothing.
#[test]
fn each_interrupted_turn_has_its_own_continuation() {
    use crate::tool::selfdev::same_interrupted_turn;
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let first = cut_turn("cuts");
    accept("cuts", 1, Some(&first));
    input_saved("cuts", &turn(1));
    let again = cut_turn("cuts");
    assert_ne!(first, again);
    assert!(same_interrupted_turn(&first, &again));
    // The turn that was cut ends after the exit wrote the new intent.
    ended("cuts", &turn(1), true);
    assert!(has_pending_for_session("cuts"), "the new intent is lost");
    run("cuts", 2, Some(&again), true);

    accept("cuts", 3, None);
    std::thread::sleep(Duration::from_millis(1));
    let other = cut_turn("cuts");
    assert!(!same_interrupted_turn(&first, &other));
    assert_eq!(refused("cuts", &first), Some((true, None)));
    assert_eq!(refused("cuts", &other), None);
}

/// F-B6-8: the next daemon still refuses what a client held from before.
#[test]
fn finished_record_outlives_one_daemon() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let text = cut_turn("restarted");
    run("restarted", 1, None, true);
    assert_eq!(collect_garbage().unwrap().removed, 0);
    assert_eq!(refused("restarted", &text), Some((true, None)));
    assert_eq!(collect_garbage().unwrap().removed, 1);
}

/// R3D-4: the transcript of a closed session still ends in the cut turn, so
/// the close must be known for as long as no other turn ran.
#[test]
fn a_close_is_known_until_another_turn_runs() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    for automatic in [false, true] {
        let text = cut_turn("closed");
        session_closed("closed");
        for _ in 0..3 {
            assert_eq!(collect_garbage().unwrap().removed, 0);
            assert_eq!(refused("closed", &text), Some((true, None)));
            assert!(!record("closed").from_previous_daemon);
        }
        accepted("closed", &turn(1), automatic, None, OLD);
        // A daemon that dies here leaves the transcript as the close found it.
        assert_eq!(collect_garbage().unwrap().removed, 0);
        let kept = record("closed");
        assert!(kept.directive.accepted && !kept.from_previous_daemon);
        input_saved("closed", &turn(1));
        ended("closed", &turn(1), true);
        assert_eq!(collect_garbage().unwrap().removed, 0);
        assert!(record("closed").from_previous_daemon, "{automatic}");
        assert_eq!(collect_garbage().unwrap().removed, 1);
    }
}

/// F-B6-5: a bridge must not take the daemon's own turn for its prompt.
#[test]
fn cut_automatic_turn_is_offered_as_automatic() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    accepted("woken", &turn(1), true, None, "wake");
    let text = cut_turn("woken");
    assert!(record("woken").directive.automatic);
    // Whoever continues it, it stays the daemon's work.
    accept("woken", 2, Some(&text));
    cut_turn("woken");
    assert!(record("woken").directive.automatic);
    accept("woken", 3, None);
    cut_turn("woken");
    assert!(!record("woken").directive.automatic);
}

/// F-B6-2: a recovery file that never answers must not hold the only worker.
#[cfg(unix)]
#[test]
fn stalled_recovery_file_leaves_the_daemon_responsive() {
    let _lock = crate::storage::lock_test_env();
    let _home = IsolatedHome::new();
    let path = path_for_session("stalled").unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let made = jcode_env::command("mkfifo").arg(&path).status().unwrap();
    assert!(made.success());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let read = runtime.spawn(async { peek_for_session("stalled").is_err() });
    std::thread::sleep(Duration::from_millis(200));
    let (answer, answered) = std::sync::mpsc::channel();
    runtime.spawn(async move { answer.send(()) });
    let responsive = answered.recv_timeout(Duration::from_secs(5)).is_ok();
    std::fs::write(&path, b"not json").unwrap();
    assert!(runtime.block_on(read).unwrap());
    assert!(responsive, "the stalled read held the worker");
}
