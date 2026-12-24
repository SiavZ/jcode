// Purpose: Check progress totals, phase and lane order, focus and row text.
// Invariants: A windowed plan shows the same progress as the full plan.
// Outbound module/file tree:
// crates/jcode-gpui-components/src/pinned_todo/tests.rs
// └── crates/jcode-gpui-components/src/pinned_todo.rs
use super::*;

#[test]
fn projected_window_and_full_sdk_plan_share_the_same_progress() {
    let mut tasks = vec![Task::default(); 5027];
    for task in &mut tasks[..5005] {
        task.status = "completed";
    }
    let (full, windowed) = Progress::count(tasks.iter()).with_totals(None);
    assert!(!windowed);
    assert_eq!(full.label(), "5005/5027");
    let visible = || Progress::count(tasks[5005..].iter());
    let (projected, windowed) = visible().with_totals(Some((5005, 5027)));
    assert!(windowed);
    assert_eq!(projected, full);
    for totals in [(0, 22), (20, 19), (5006, 5027)] {
        assert_eq!(visible().with_totals(Some(totals)), (visible(), false));
    }
}

#[test]
fn clarity_is_a_muted_tint_not_a_standalone_label() {
    for dark in [false, true] {
        let mut card = PinnedTodo {
            title: None,
            intention: None,
            understanding: None,
            tasks: &[],
            expanded: false,
            dark,
            font_size: px,
        };
        let neutral = card.intent_color();
        for state in ["clear", "partial", "uncertain"] {
            card.understanding = Some(state);
            assert!(card.intent(&()).is_none());
            let color = card.intent_color();
            assert_ne!(color, neutral);
            assert!(color.s < 0.25 && color.a == 1.);
            assert!(if dark { color.l > 0.65 } else { color.l < 0.4 });
        }
        card.understanding = Some("unknown");
        assert_eq!(card.intent_color(), neutral);
    }
}

#[test]
fn intention_precedes_title_and_only_finished_single_lane_lists_fall_back_to_lane() {
    let task = Task {
        status: "completed",
        lane: Some("Design"),
        ..Task::default()
    };
    let mut card = PinnedTodo {
        title: Some("Title"),
        intention: Some(" Actual intent "),
        understanding: None,
        tasks: &[task],
        expanded: false,
        dark: true,
        font_size: px,
    };
    assert_eq!(card.intention_text(), Some("Actual intent"));
    card.intention = Some("  ");
    assert_eq!(card.intention_text(), Some("Title"));
    card.title = None;
    assert_eq!(card.intention_text(), Some("Design"));
    let mixed = [
        task,
        Task {
            lane: Some("Review"),
            ..task
        },
    ];
    card.tasks = &mixed;
    assert_eq!(card.intention_text(), None);
    let open = [Task {
        status: "pending",
        ..task
    }];
    card.tasks = &open;
    assert_eq!(card.intention_text(), None);
}

#[test]
fn only_live_waits_override_prerequisites() {
    let dependencies = ["check".to_owned()];
    let mut task = Task {
        status: "pending",
        waiting: true,
        waiting_reason: Some("Building"),
        blocked_by: &dependencies,
        ..Task::default()
    };
    assert_eq!(task.note().as_deref(), Some("Building"));
    task.waiting = false;
    assert_eq!(task.note().as_deref(), Some("after check"));
    task.status = "cancelled";
    assert_eq!(task.note(), None);
}

#[test]
fn lanes_stay_with_their_first_seen_phase_and_every_task_appears_once() {
    let task = |phase, lane| Task {
        phase,
        lane,
        ..Task::default()
    };
    let board = phases(&[
        task(Some(3), Some("review")),
        task(Some(1), Some("review")),
        task(Some(3), Some("build")),
        task(Some(3), Some(" review ")),
        task(None, None),
        task(None, Some(" ")),
    ]);
    assert_eq!(
        board.iter().map(|p| p.number).collect::<Vec<_>>(),
        [Some(3), Some(1), None]
    );
    assert_eq!(board[0].lanes.len(), 2);
    assert_eq!(
        board.iter().flat_map(Phase::indices).collect::<Vec<_>>(),
        [0, 3, 2, 1, 4, 5]
    );
}

#[test]
fn focus_skips_blocked_work_and_finished_items_drop_stale_notes() {
    let mut tasks = [
        Task {
            status: "in_progress",
            auth: Some("Login"),
            ..Task::default()
        },
        Task {
            status: "cancelled",
            ..Task::default()
        },
        Task {
            status: "in_progress",
            owner: Some("@self"),
            ..Task::default()
        },
    ];
    assert_eq!(focus(&tasks), Some(2));
    assert_eq!(tasks[0].note().as_deref(), Some("Login"));
    tasks[2].status = "completed";
    assert_eq!(Progress::count(tasks.iter()).label(), "1/2");
    assert_eq!(focus(&tasks), Some(0));
    tasks[0].status = "completed";
    assert_eq!(tasks[0].note(), None);
    assert_eq!(focus(&tasks), None);
    assert_eq!(Progress::count(tasks.iter()).label(), "✓ done");
    assert_eq!(Progress::count(tasks[1..2].iter()).label(), "cancelled");
}
