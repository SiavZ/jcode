// Purpose: Verify niri window move plans across workspaces, monitors and scrolling columns, and process ancestry lookup.
// Invariants: Windows already here are only focused, shared columns are expelled before moving, and ambiguous or missing windows are never moved.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_window/tests.rs
// ├── crates/jcode-app-core/src/session_window.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use serde_json::json;

fn workspaces() -> serde_json::Value {
    json!([
        {"id": 1, "idx": 1, "output": "eDP-1", "is_focused": false},
        {"id": 4, "idx": 2, "output": "eDP-1", "is_focused": true},
        {"id": 9, "idx": 1, "output": "DP-2", "is_focused": false},
    ])
}

#[test]
fn moves_window_from_another_workspace_on_the_same_monitor() {
    let windows = json!([
        {"id": 20, "pid": 500, "workspace_id": 1},
        {"id": 21, "pid": 600, "workspace_id": 4},
    ]);
    // Client 777 runs under shell 700 inside terminal 500.
    let plan = plan_niri_move(&windows, &workspaces(), &[vec![777, 700, 500, 2]]);
    assert_eq!(
        plan,
        Some(NiriMove {
            window_id: 20,
            output: None,
            workspace_idx: Some(2),
            column: None,
        })
    );
}

#[test]
fn window_on_another_monitor_changes_output_first() {
    let windows = json!([{"id": 30, "pid": 500, "workspace_id": 9}]);
    let plan = plan_niri_move(&windows, &workspaces(), &[vec![777, 500]]).unwrap();
    assert_eq!(plan.output.as_deref(), Some("eDP-1"));
    assert_eq!(plan.workspace_idx, Some(2));
}

#[test]
fn window_already_here_is_only_focused() {
    let windows = json!([{"id": 21, "pid": 600, "workspace_id": 4}]);
    let plan = plan_niri_move(&windows, &workspaces(), &[vec![601, 600]]).unwrap();
    assert_eq!(plan.workspace_idx, None);
    assert_eq!(plan.output, None);
    assert_eq!(plan.column, None);
}

fn tiled(id: u64, pid: u64, column: u64, focused: bool) -> serde_json::Value {
    json!({
        "id": id, "pid": pid, "workspace_id": 4, "is_focused": focused,
        "layout": {"pos_in_scrolling_layout": [column, 1]},
    })
}

fn column_plan(windows: serde_json::Value) -> Option<NiriColumnMove> {
    plan_niri_move(&windows, &workspaces(), &[vec![601, 600]])
        .unwrap()
        .column
}

#[test]
fn far_column_on_the_same_workspace_is_brought_beside_the_focused_one() {
    // Session to the right of the picker: lands right after it.
    let right = json!([tiled(1, 900, 3, true), tiled(2, 600, 9, false)]);
    assert_eq!(
        column_plan(right),
        Some(NiriColumnMove {
            expel: false,
            index: Some(4)
        })
    );
    // Session to the left: removing it shifts the picker down to 6, so
    // index 7 is again right after the picker.
    let left = json!([tiled(1, 900, 7, true), tiled(2, 600, 2, false)]);
    assert_eq!(
        column_plan(left),
        Some(NiriColumnMove {
            expel: false,
            index: Some(7)
        })
    );
}

#[test]
fn adjacent_or_floating_windows_are_only_focused() {
    let adjacent = json!([tiled(1, 900, 3, true), tiled(2, 600, 4, false)]);
    assert_eq!(column_plan(adjacent), None);
    let floating = json!([
        tiled(1, 900, 3, true),
        {"id": 2, "pid": 600, "workspace_id": 4, "is_focused": false,
         "layout": {"pos_in_scrolling_layout": null}},
    ]);
    assert_eq!(column_plan(floating), None);
}

#[test]
fn window_sharing_a_column_is_expelled_before_moving() {
    // Shares column 2 with window 3, picker at 7. Expelled to column 3,
    // the picker shifts to 8 and back to 7 once it leaves, so index 8.
    let left = json!([
        tiled(1, 900, 7, true),
        tiled(2, 600, 2, false),
        tiled(3, 901, 2, false),
    ]);
    assert_eq!(
        column_plan(left),
        Some(NiriColumnMove {
            expel: true,
            index: Some(8)
        })
    );
    // Stacked with the picker itself: the expel alone puts it beside it.
    let stacked = json!([tiled(1, 900, 5, true), tiled(2, 600, 5, false)]);
    assert_eq!(
        column_plan(stacked),
        Some(NiriColumnMove {
            expel: true,
            index: None
        })
    );
}

#[test]
fn ambiguous_or_missing_windows_are_not_moved() {
    // One terminal process hosting two windows: cannot tell which one.
    let shared = json!([
        {"id": 1, "pid": 500, "workspace_id": 1},
        {"id": 2, "pid": 500, "workspace_id": 1},
    ]);
    assert_eq!(
        plan_niri_move(&shared, &workspaces(), &[vec![777, 500]]),
        None
    );
    let unrelated = json!([{"id": 1, "pid": 900, "workspace_id": 1}]);
    assert_eq!(
        plan_niri_move(&unrelated, &workspaces(), &[vec![777, 500]]),
        None
    );
}

#[test]
fn ancestry_starts_at_the_process_and_reaches_its_parent() {
    let chain = process_ancestry(std::process::id());
    assert_eq!(chain.first(), Some(&std::process::id()));
    if cfg!(target_os = "linux") {
        assert!(chain.len() > 1);
    }
}
