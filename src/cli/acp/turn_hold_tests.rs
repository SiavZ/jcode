//! Purpose: Verify that a turn is either reported and streamed, or held for a wake and unreported.
//! Invariants: Protocol fixtures use private streams; no daemon, provider or T3 is contacted.
//! Outbound module/file tree:
//! src/cli/acp/turn_hold_tests.rs
//! ├── src/cli/acp/permission.rs
//! └── src/cli/acp/turn_signal_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/turn_hold_tests.rs
//! └── src/cli/acp/turn_signal_tests.rs
use super::*;
use crate::cli::acp::permission::ADOPT_WAIT;

/// The parked turn's error, when it streams.
const LIMIT: &str = "text \n[Jcode error: usage limit]\n";

/// T3 asks for approval 1 in the turn it shows, and the user allows it.
async fn allowed(
    runtime: &AcpRuntime,
    daemon: &mut BufReader<ReadHalf>,
    output: &mut BufReader<DuplexStream>,
) {
    let request = acp_output(output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&allow_once(&request)));
    assert_eq!(approval_answer(daemon, 1).await, (true, false));
}

#[tokio::test]
async fn a_held_turn_is_reported_only_in_the_prompt_that_claims_it() {
    let (runtime, session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(3, text("Woken."))).await;
    emit(&mut write, done(3)).await;
    silent(&mut output, QUIET).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    task.await.unwrap().unwrap();
    expect(
        &mut output,
        &["running 3", "text Woken.", "ended 3", "response end_turn"],
    )
    .await;
}

#[tokio::test]
async fn a_held_turn_no_prompt_takes_is_never_reported_and_keeps_its_output() {
    let (runtime, session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(3, text("Woken."))).await;
    emit(&mut write, done(3)).await;
    silent(&mut output, ADOPT_WAIT + QUIET).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    task.await.unwrap().unwrap();
    expect(&mut output, &["text Woken.", "response end_turn"]).await;
}

/// The daemon resumes a parked turn under the same identity.
#[tokio::test]
async fn a_claimed_turn_that_parks_resumes_in_the_stream() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let first = posted(&mut thread).await;
    let task = prompt(&runtime, &session, &t3_prompt(&first));
    emit(&mut write, scoped(3, text("Half."))).await;
    emit(&mut write, parked(3)).await;
    task.await.unwrap().unwrap();
    expect(
        &mut output,
        &["running 3", "text Half.", "waiting 3", "response error"],
    )
    .await;
    silent(&mut output, QUIET).await;
    emit(&mut write, scoped(3, text("Other half."))).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["running 3", "text Other half.", "ended 3"]).await;
    assert!(thread.try_recv().is_err(), "the resume posted a wake");
    no_daemon_request(&mut daemon).await;
}

/// Its prompt ends at the wait, and the rest streams.
#[tokio::test]
async fn a_turn_that_parks_and_resumes_while_held_posts_one_wake() {
    let (runtime, session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, task_started()).await;
    emit(&mut write, started(3)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(3, text("Half."))).await;
    emit(&mut write, parked(3)).await;
    emit(&mut write, scoped(3, text("Other half."))).await;
    silent(&mut output, QUIET).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    task.await.unwrap().unwrap();
    expect(
        &mut output,
        &["running 3", "text Half.", "waiting 3", "response error"],
    )
    .await;
    expect(&mut output, &["running 3", "text Other half."]).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["ended 3"]).await;
    assert!(thread.try_recv().is_err(), "the resume posted a wake");
}

#[tokio::test]
async fn b3_a_resumed_follow_up_that_started_a_task_streams_into_the_run_t3_kept_open() {
    let (runtime, _session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, scoped(3, text("Started a task."))).await;
    emit(&mut write, task_started()).await;
    emit(&mut write, parked(3)).await;
    expect(
        &mut output,
        &["running 3", "text Started a task.", "waiting 3", LIMIT],
    )
    .await;
    emit(&mut write, scoped(3, text("Resumed."))).await;
    expect(&mut output, &["running 3", "text Resumed."]).await;
    emit(&mut write, scoped(3, write_approval(1))).await;
    allowed(&runtime, &mut daemon, &mut output).await;
    emit(&mut write, done(3)).await;
    expect(&mut output, &["ended 3"]).await;
    assert!(thread.try_recv().is_err(), "the resume posted a wake");
}

/// A newer daemon may announce a resumed turn again under the same identity.
#[tokio::test]
async fn a_second_start_of_a_streamed_turn_posts_no_wake() {
    for park in [false, true] {
        let (runtime, _session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
        opt_in(&runtime);
        emit(&mut write, started(3)).await;
        emit(&mut write, task_started()).await;
        expect(&mut output, &["running 3"]).await;
        if park {
            emit(&mut write, parked(3)).await;
            expect(&mut output, &["waiting 3", LIMIT]).await;
        }
        emit(&mut write, started(3)).await;
        emit(&mut write, scoped(3, text("Resumed."))).await;
        if park {
            expect(&mut output, &["running 3"]).await;
        }
        expect(&mut output, &["text Resumed."]).await;
        assert!(thread.try_recv().is_err(), "the second start posted a wake");
    }
}

/// The approval the wake carries is asked in the prompt that claims it, which
/// T3 can start because nothing told it to hold a run for turn 4.
#[tokio::test]
async fn b_an_approval_in_a_turn_whose_wake_waits_behind_the_run_it_holds_is_rejected() {
    let (runtime, session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, scoped(3, text("Started both."))).await;
    emit(&mut write, task_started()).await;
    emit(&mut write, done(3)).await;
    // Turn 4 starts inside the three seconds T3 waits before it closes the run.
    emit(&mut write, started(4)).await;
    let message = posted(&mut thread).await;
    emit(&mut write, scoped(4, text("Hidden."))).await;
    emit(&mut write, scoped(4, write_approval(1))).await;
    expect(&mut output, &["running 3", "text Started both.", "ended 3"]).await;
    silent(&mut output, QUIET).await;
    let task = prompt(&runtime, &session, &t3_prompt(&message));
    expect(&mut output, &["running 4", "text Hidden."]).await;
    allowed(&runtime, &mut daemon, &mut output).await;
    emit(&mut write, done(4)).await;
    task.await.unwrap().unwrap();
    expect(&mut output, &["ended 4", "response end_turn"]).await;
}

/// An older daemon ends a replaced turn with nothing: its successor does, held or not.
#[tokio::test]
async fn a_held_turn_still_ends_the_streamed_turn_it_replaced() {
    let (runtime, _session, _daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    emit(&mut write, task_started()).await;
    emit(&mut write, started(4)).await;
    posted(&mut thread).await;
    expect(&mut output, &["running 3", "ended 3"]).await;
    silent(&mut output, QUIET).await;
}

/// A turn already reported can still be held: T3 answers that it has no run to
/// ask in. Its end then goes out without the wake prompt.
#[tokio::test]
async fn a_reported_turn_held_for_an_approval_still_ends() {
    let (runtime, _session, mut daemon, mut write, mut output, mut thread) = hosted(true).await;
    opt_in(&runtime);
    emit(&mut write, started(3)).await;
    expect(&mut output, &["running 3"]).await;
    emit(&mut write, scoped(3, write_approval(1))).await;
    let request = acp_output(&mut output, |v| v["method"] == "session/request_permission").await;
    assert!(runtime.route_client_response(&t3_no_run(&request)));
    posted(&mut thread).await;
    assert_eq!(approval_answer(&mut daemon, 1).await, (false, false));
    emit(&mut write, done(3)).await;
    expect(&mut output, &["ended 3"]).await;
}

/// Without turn reports T3 closed the run at the wait: only a wake shows the rest.
#[tokio::test]
async fn a_client_without_turn_reports_still_gets_a_wake_for_the_resume() {
    let (runtime, _session, _daemon, mut write, _output, mut thread) = hosted(true).await;
    let extensions = vec!["background_tasks".into()];
    runtime.jcode_ext.set(extensions).unwrap();
    emit(&mut write, started(3)).await;
    emit(&mut write, task_started()).await;
    emit(&mut write, parked(3)).await;
    emit(&mut write, scoped(3, text("Resumed."))).await;
    posted(&mut thread).await;
}
