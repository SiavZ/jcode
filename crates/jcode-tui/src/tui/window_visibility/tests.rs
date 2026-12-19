// Purpose: Check tmux and Niri visibility, nested layers and stale samples with synthetic data.
// Invariants: Avoid redundant probes and require fresh evidence before treating an unfocused client as hidden.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/window_visibility/tests.rs
// ├── crates/jcode-tui/src/tui/window_visibility.rs
// └── external: serde_json [test]
use super::*;
use serde_json::json;

#[test]
fn lazy_visibility_combination_matches_all_layers_without_redundant_probes() {
    use std::cell::Cell;
    for first in [Visibility::Unknown, Visibility::Visible, Visibility::Hidden] {
        for second in [Visibility::Unknown, Visibility::Visible, Visibility::Hidden] {
            let calls = Cell::new(0);
            let actual = first.combine_with(|| {
                calls.set(calls.get() + 1);
                second
            });
            assert_eq!(actual, first.combine(second));
            assert_eq!(calls.get(), usize::from(first != Visibility::Hidden));
        }
    }
}

#[test]
fn layers_combine_towards_hidden_and_unknown_stays_unknown() {
    use Visibility::*;
    assert_eq!(Unknown.combine(Unknown), Unknown);
    assert_eq!(Unknown.combine(Visible), Visible);
    assert_eq!(Visible.combine(Hidden), Hidden);
    assert_eq!(Hidden.combine(Unknown), Hidden);
}

#[test]
fn tmux_pane_is_hidden_when_its_window_is_not_current_or_nothing_is_attached() {
    assert_eq!(parse_tmux("1 1\n"), Visibility::Visible);
    assert_eq!(parse_tmux("1 2\n"), Visibility::Visible);
    assert_eq!(parse_tmux("0 1\n"), Visibility::Hidden);
    assert_eq!(parse_tmux("1 0\n"), Visibility::Hidden);
    // Anything unexpected must not hide a window.
    assert_eq!(parse_tmux(""), Visibility::Unknown);
    assert_eq!(parse_tmux("1\n"), Visibility::Unknown);
    assert_eq!(parse_tmux("yes no\n"), Visibility::Unknown);
}

fn workspaces(shown: &[u64]) -> serde_json::Value {
    json!({"Ok": {"Workspaces": [
        {"id": 1, "is_active": shown.contains(&1)},
        {"id": 2, "is_active": shown.contains(&2)},
    ]}})
}

fn windows(entries: &[(u64, u64, bool)]) -> serde_json::Value {
    let windows: Vec<_> = entries
        .iter()
        .map(|(pid, workspace, focused)| {
            json!({"pid": pid, "workspace_id": workspace, "is_focused": focused})
        })
        .collect();
    json!({"Ok": {"Windows": windows}})
}

#[test]
fn niri_window_on_a_workspace_that_is_not_shown_is_hidden() {
    let ancestors = [900, 500, 100];
    let all = windows(&[(500, 2, false), (777, 1, true)]);
    assert_eq!(
        parse_niri(&all, &workspaces(&[1]), &ancestors),
        Visibility::Hidden
    );
    assert_eq!(
        parse_niri(&all, &workspaces(&[1, 2]), &ancestors),
        Visibility::Visible
    );
    // Display off: niri shows no workspace anywhere.
    assert_eq!(
        parse_niri(&windows(&[(500, 1, false)]), &workspaces(&[]), &ancestors),
        Visibility::Hidden
    );
}

#[test]
fn niri_single_instance_terminal_is_hidden_only_if_all_its_windows_are() {
    let ancestors = [900, 500];
    assert_eq!(
        parse_niri(
            &windows(&[(500, 2, false), (500, 1, false)]),
            &workspaces(&[1]),
            &ancestors
        ),
        Visibility::Visible
    );
    assert_eq!(
        parse_niri(
            &windows(&[(500, 2, false), (500, 2, false)]),
            &workspaces(&[1]),
            &ancestors
        ),
        Visibility::Hidden
    );
}

#[test]
fn niri_answers_unknown_rather_than_guess() {
    let shown = workspaces(&[1]);
    // No ancestor owns a window: the client runs over ssh or in a nested
    // session whose terminal lives elsewhere.
    assert_eq!(
        parse_niri(&windows(&[(777, 2, false)]), &shown, &[900, 500]),
        Visibility::Unknown
    );
    // Unknown workspace, error reply, or a changed schema.
    assert_eq!(
        parse_niri(&windows(&[(500, 9, false)]), &shown, &[500]),
        Visibility::Unknown
    );
    assert_eq!(
        parse_niri(&json!({"Err": "nope"}), &shown, &[500]),
        Visibility::Unknown
    );
    assert_eq!(
        parse_niri(&json!({"Ok": {"Windows": [{"pid": 500}]}}), &shown, &[500]),
        Visibility::Unknown
    );
    // The nearest window-owning ancestor decides, not an outer one.
    assert_eq!(
        parse_niri(
            &windows(&[(500, 2, false), (100, 1, false)]),
            &shown,
            &[900, 500, 100]
        ),
        Visibility::Hidden
    );
}

#[test]
fn nothing_is_hidden_without_a_fresh_probe() {
    // Tests never probe, so the process-wide answer stays Unknown.
    poll(false, true);
    assert_eq!(current(), Visibility::Unknown);
    assert!(!hidden(false));
    assert!(!hidden(true));
}
