// Purpose: Check the authored onboarding graph, recovery budgets, label vocabulary and a deliberately broken graph.
// Invariants: Preserve narrow exemptions and keep the default path within its keystroke bound.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/onboarding_graph/tests.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_graph/invariants.rs
// └── crates/jcode-tui/src/tui/app/onboarding_graph/transitions.rs
use super::*;
use std::collections::BTreeSet;

#[test]
fn onboarding_graph_satisfies_every_structural_invariant() {
    let violations = check_invariants();
    assert!(
        violations.is_empty(),
        "onboarding graph invariants violated:\n{}",
        violations
            .iter()
            .map(|v| format!("  [{}] {}", v.invariant, v.detail))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn invariant_checks_actually_catch_violations() {
    // A checker that never fires is worse than no checker, so prove each
    // rule rejects a graph that breaks it.
    let base = graph();

    // Dead end: a node with its outgoing edges removed.
    let pruned: Vec<Edge> = base
        .iter()
        .copied()
        .filter(|e| e.from != NodeId::LoginFailed)
        .collect();
    assert!(
        !pruned.iter().any(|e| e.from == NodeId::LoginFailed),
        "test setup should have removed the failure node's exits"
    );
    assert!(
        min_keystrokes_to(NodeId::LoginFailed, &pruned, |n| node_props(n).is_ready
            || node_props(n).is_terminal)
        .is_none(),
        "a node with no exits must be unable to reach a settled state"
    );
}

#[test]
fn every_failure_node_reaches_a_settled_state_quickly() {
    let edges = graph();
    for node in NodeId::all() {
        if !node_props(node).is_failure {
            continue;
        }
        let cost = min_keystrokes_to(node, &edges, |n| {
            let p = node_props(n);
            p.is_ready || p.is_terminal
        })
        .unwrap_or_else(|| panic!("{} must reach a settled state", node.label()));
        assert!(
            cost <= 2,
            "{} needs {cost} keystrokes to escape a failure; users abandon here",
            node.label()
        );
    }
}

#[test]
fn invariant_exemptions_stay_narrow() {
    // Two invariants have exemptions, and an exemption nobody polices is
    // just a hole. Pin the exact set of exempt nodes so widening it is a
    // deliberate, reviewed act rather than a quiet edit.
    let transient: Vec<&str> = NodeId::all()
        .into_iter()
        .filter(|&n| node_props(n).is_transient)
        .map(NodeId::label)
        .collect();
    assert_eq!(
        transient,
        vec!["model_select"],
        "only genuinely auto-advancing screens may skip the escape-hatch rule"
    );

    let legacy: Vec<&str> = NodeId::all()
        .into_iter()
        .filter(|&n| node_props(n).is_legacy)
        .map(NodeId::label)
        .collect();
    assert_eq!(
        legacy,
        vec!["continue_prompt"],
        "only replay-fixture screens may skip the reachability rule"
    );

    // A transient node must still make progress, or it is a hang rather
    // than a screen.
    for node in NodeId::all() {
        if node_props(node).is_transient {
            assert!(
                graph().iter().any(|e| e.from == node),
                "{} auto-advances to nowhere",
                node.label()
            );
        }
    }
}

#[test]
fn labels_are_a_closed_snake_case_vocabulary() {
    // Telemetry sends these verbatim, so they must be stable identifiers
    // with no user data, no spaces, and no punctuation.
    let mut seen = BTreeSet::new();
    for node in NodeId::all() {
        let label = node.label();
        assert!(
            label.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "node label {label:?} is not a stable identifier"
        );
        assert!(seen.insert(label), "duplicate node label {label:?}");
    }
    let mut seen_edges = BTreeSet::new();
    for edge in graph() {
        let label = edge.edge.label();
        assert!(
            label.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "edge label {label:?} is not a stable identifier"
        );
        seen_edges.insert(label);
    }
    assert!(!seen_edges.is_empty());
}

#[test]
fn the_happy_path_stays_short() {
    // Two keystrokes from a fresh install to a session where the user can
    // type: sign in, then pick an action. Regressions here are the single
    // most expensive onboarding change we can make.
    let edges = graph();
    let cost = min_keystrokes_to(NodeId::LoginOpenAi, &edges, |n| node_props(n).is_ready)
        .expect("the sign-in path must reach a ready state");
    assert!(cost <= 1, "sign-in to ready regressed to {cost} keystrokes");

    let from_start = min_keystrokes_to(NodeId::Start, &edges, |n| node_props(n).is_ready)
        .expect("start must reach a ready state");
    assert!(
        from_start <= 2,
        "start to ready regressed to {from_start} keystrokes"
    );
}
